use crate::group_push::{GroupUpdate, MAX_UPDATE_BYTES, MAX_UPDATE_ENTRIES};
use crate::group_types::*;
use crate::msg_center::MessageCenter;
use buckyos_api::{AccessDenial, AuthMethod, MailboxAddress, SessionScope, ACCESS_DENIED_ERROR_CODE};
use buckyos_http_server::ServerError;
use bytes::Bytes;
use http::{Method, Request, Response, StatusCode};
use http_body_util::{combinators::BoxBody, BodyExt, Full};
use kRPC::RPCContext;
use name_lib::DID;
use ndn_lib::*;
use serde_json::{json, Value};

type Body = BoxBody<Bytes, ServerError>;
pub(crate) fn group_target(host: &str, path: &str) -> Result<String> {
    let base = normalize_cyfs_dispatch_target(host, "/inbox").map_err(invalid)?;
    if !path.starts_with('/')
        || path.contains('?')
        || path.contains('#')
        || path.contains("//")
        || path.split('/').any(|s| matches!(s, "." | ".." | "@"))
    {
        return Err(invalid("invalid-group-path"));
    }
    let mut url = reqwest::Url::parse(&base).map_err(invalid)?;
    url.set_path(path);
    Ok(url.to_string())
}
fn reply(status: StatusCode, value: Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .header("cache-control", "no-store")
        .body(
            Full::new(Bytes::from(value.to_string()))
                .map_err(|e| match e {})
                .boxed(),
        )
        .unwrap()
}
fn error_details(e: kRPC::RPCErrors) -> (StatusCode, String, bool) {
    if let Some(denial) = AccessDenial::from_rpc_error(&e) {
        return (StatusCode::FORBIDDEN, denial.reason.as_str().to_string(), false);
    }
    match e {
        kRPC::RPCErrors::NoPermission(r) => (
            if r == "not-found" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::FORBIDDEN
            },
            r,
            false,
        ),
        kRPC::RPCErrors::ParseRequestError(r) => (StatusCode::BAD_REQUEST, r, false),
        e => (StatusCode::SERVICE_UNAVAILABLE, e.to_string(), true),
    }
}
fn error(e: kRPC::RPCErrors) -> Response<Body> {
    let denial = AccessDenial::from_rpc_error(&e);
    let (status, reason, retryable) = error_details(e);
    let mut body = json!({"error":reason,"retryable":retryable});
    if let Some(denial) = denial {
        body["code"] = json!(ACCESS_DENIED_ERROR_CODE);
        body["data"] = json!(denial);
    }
    reply(status, body)
}
fn request_error(e: kRPC::RPCErrors, req: &Request<Body>, target: &str) -> Response<Body> {
    if req.method() == Method::PUT && req.uri().path().ends_with("/inbox") {
        let (status, reason, retryable) = error_details(e);
        let id = req
            .headers()
            .get(CYFS_HEADER_OBJ_ID)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| ObjId::new(s).ok());
        crate::cyfs_dispatch::response(
            status,
            &CyfsDispatchResult::rejected(id, target.into(), reason, retryable),
        )
    } else {
        error(e)
    }
}
fn query(req: &Request<Body>) -> std::collections::BTreeMap<String, String> {
    let url = reqwest::Url::parse(&format!("http://local{}", req.uri())).unwrap();
    url.query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}
async fn body(req: &mut Request<Body>, max: usize) -> Result<Vec<u8>> {
    let mut data = vec![];
    while let Some(frame) = req.body_mut().frame().await {
        let frame = frame.map_err(|_| invalid("body-read-failed"))?;
        if let Some(b) = frame.data_ref() {
            if b.len() > max.saturating_sub(data.len()) {
                return Err(invalid("object-too-large"));
            }
            data.extend_from_slice(b);
        }
    }
    Ok(data)
}
fn bearer_context(req: &Request<Body>) -> Result<RPCContext> {
    let raw = req
        .headers()
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or_else(|| denied("unauthenticated"))?;
    Ok(RPCContext {
        token: Some(raw.to_owned()),
        from_ip: Some("127.0.0.1".parse().unwrap()),
        ..Default::default()
    })
}
fn local_group_target(center: &MessageCenter, req: &Request<Body>) -> Result<String> {
    let host = req
        .headers()
        .get("host")
        .and_then(|h| h.to_str().ok())
        .or_else(|| req.uri().host())
        .unwrap_or("");
    let expected = center
        .cyfs_dispatch
        .read()
        .unwrap()
        .target_zone
        .clone()
        .or_else(crate::cyfs_dispatch::local_zone_host);
    let path = req.uri().path();
    let target = group_target(host, path)?;
    if group_target(expected.as_deref().unwrap_or("localhost"), path)? != target {
        return Err(missing());
    }
    Ok(target)
}

async fn joined_update(
    center: &MessageCenter,
    req: &mut Request<Body>,
    group: &DID,
) -> Result<Value> {
    local_group_target(center, req)?;
    let caller = center
        .caller_identity(&bearer_context(req)?)
        .await?
        .filter(|caller| caller.auth_method == Some(AuthMethod::CrossZoneAssertion))
        .ok_or_else(|| denied("host-zone-assertion-required"))?;
    let source = caller
        .user_did
        .filter(|did| matches!(did.method.as_str(), "web" | "bns") && !did.id.contains(':'))
        .ok_or_else(|| denied("host-zone-assertion-required"))?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Envelope {
        entries: Vec<Value>,
    }
    let Envelope { entries } = serde_json::from_slice(&body(req, MAX_UPDATE_BYTES).await?)
        .map_err(|_| invalid("invalid-group-update"))?;
    if entries.is_empty() || entries.len() > MAX_UPDATE_ENTRIES {
        return Err(invalid("invalid-group-update-size"));
    }
    let entries = entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect();
    let ack = center
        .receive_group_update(group, &zone_host_name(&source), GroupUpdate { entries })
        .await?;
    serde_json::to_value(ack).map_err(crate::group_store::db_error)
}

/// Group HTTP routes; opened to restricted sessions, whom the group and
/// Session ACLs then decide on.
pub(crate) async fn serve(
    center: &MessageCenter,
    req: &mut Request<Body>,
) -> Option<Response<Body>> {
    let request = Box::pin(serve_group(center, req));
    crate::owner_session::serve_opened("group_http", SessionScope::MsgGroup, request).await
}
async fn serve_group(center: &MessageCenter, req: &mut Request<Body>) -> Option<Response<Body>> {
    let path = req.uri().path().to_owned();
    let prefixed = path.strip_prefix("/kapi/msg-center/groups/");
    let resource_path = prefixed.unwrap_or_else(|| path.trim_start_matches('/'));
    let parts: Vec<_> = resource_path.split('/').collect();
    let group = DID::from_str(parts.first().copied().unwrap_or("")).ok()?;
    if prefixed.is_some() && matches!(parts.as_slice(), [_, "updates"]) {
        if req.method() != Method::POST {
            return Some(reply(
                StatusCode::METHOD_NOT_ALLOWED,
                json!({"error":"method-not-allowed"}),
            ));
        }
        return Some(match joined_update(center, req, &group).await {
            Ok(ack) => reply(StatusCode::OK, ack),
            Err(e) => error(e),
        });
    }
    let state = match center.groups.load(&group).await {
        Ok(Some(g)) => g,
        Ok(None) if prefixed.is_some() => return Some(reply(
            StatusCode::NOT_FOUND,
            json!({"error":"remote-group-not-found","retryable":false}),
        )),
        Ok(None) => return None,
        Err(e) => return Some(error(e)),
    };
    let config = center.cyfs_dispatch.read().unwrap().clone();
    let target = match local_group_target(center, req) {
        Ok(target) => target,
        Err(e) => return Some(error(e)),
    };
    if parts.len() == 2 && matches!(parts[1], "doc" | "did.json") && req.method() == Method::GET {
        return Some(if state.lifecycle == "deleted" {
            reply(StatusCode::NOT_FOUND, json!({"error":"not-found"}))
        } else {
            match center.group_doc(&state) {
                Ok(doc) => reply(
                    StatusCode::OK,
                    if parts[1] == "did.json" {
                        doc["doc"].clone()
                    } else {
                        doc
                    },
                ),
                Err(e) => error(e),
            }
        });
    }
    let ctx = match bearer_context(req) {
        Ok(ctx) => ctx,
        Err(e) => return Some(request_error(e, req, &target)),
    };
    let actor = match center.federated_group_actor(&ctx).await {
        Ok(a) => a,
        Err(e) => return Some(request_error(e, req, &target)),
    };
    let mut sid = None;
    let operation;
    if parts.get(1) == Some(&"sessions") && parts.len() >= 4 {
        let address = match MailboxAddress::try_from(format!("{}/{}", group.to_string(), parts[2]))
        {
            Ok(a) => a,
            Err(e) => return Some(error(invalid(e))),
        };
        if address.to_string() != format!("{}/{}", group.to_string(), parts[2]) {
            return Some(error(invalid("non-canonical-session-address")));
        }
        sid = address.session_id().map(str::to_owned);
        operation = parts[3..].join("/");
    } else {
        operation = parts[1..].join("/");
    }
    let params = query(req);
    let result: Result<Response<Body>> = async {
        let base = json!({"group_did":group,"session_id":sid});
        if matches!(
            operation.as_str(),
            "inbox"
                | "sessions"
                | "changes"
                | "objects"
                | "read_markers"
                | "members"
                | "invitations/access"
                | "invitations"
                | "participants"
        ) || operation.starts_with("objects/")
        {
            // Readers are identified by the authenticated principal alone;
            // membership, guest records and the deletion tombstone decide.
            let known = state.members.contains_key(&actor.did.to_string())
                || state
                    .participants
                    .values()
                    .any(|p| p.contains_key(&actor.did.to_string()))
                || (operation == "changes"
                    && state.tombstone_readers.contains(&actor.did.to_string()));
            if !known {
                return Err(missing());
            }
        }
        match (req.method(), operation.as_str()) {
            (&Method::GET, "sessions") => Ok(reply(
                StatusCode::OK,
                center.group_sessions(&actor, &group).await?,
            )),
            (&Method::GET, "members") if sid.is_none() => Ok(reply(
                StatusCode::OK,
                center.group_members(&actor, &group).await?,
            )),
            (&Method::GET, "invitations/access") if sid.is_none() => {
                let result = state.require_cap(&actor, "group.invite_member", None);
                Ok(reply(
                    StatusCode::OK,
                    crate::group_service::group_access_result(result),
                ))
            }
            (&Method::PUT, "invitations") if sid.is_none() => {
                state.require_cap(&actor, "group.invite_member", None)?;
                let invite: crate::group_remote::RemoteInvite =
                    serde_json::from_slice(&body(req, config.max_object_bytes).await?)
                        .map_err(invalid)?;
                let mut p = invite.params()?;
                p["group_did"] = json!(group);
                let result = center
                    .group_rpc_authenticated("group.invite_member", p, ctx, actor.clone())
                    .await?;
                Ok(reply(StatusCode::OK, result))
            }
            (&Method::GET, "participants") => Ok(reply(
                StatusCode::OK,
                center
                    .group_session_members(&actor, &group, sid.as_deref())
                    .await?,
            )),
            (&Method::GET, "changes") => Ok(reply(
                StatusCode::OK,
                center
                    .group_changes(
                        &actor,
                        &group,
                        params.get("since").map(String::as_str),
                        params
                            .get("limit")
                            .map(|s| s.parse().map_err(|_| invalid("invalid-limit")))
                            .transpose()?
                            .unwrap_or(100),
                    )
                    .await?,
            )),
            (&Method::GET, "inbox") => {
                if params.contains_key("dispatch-status") {
                    let id = ObjId::new(&params["dispatch-status"])
                        .map_err(|_| invalid("invalid-object-id"))?;
                    let saved = state
                        .operations
                        .get(&format!("message:{}", id.to_string()))
                        .filter(|s| s.request["from"] == json!(actor.did))
                        .ok_or_else(missing)?;
                    let dispatch: buckyos_api::DispatchResult =
                        serde_json::from_value(saved.result.clone()).map_err(invalid)?;
                    let target = target.clone();
                    let result = if dispatch.ok {
                        CyfsDispatchResult::new(Some(id), target, CyfsDispatchStatus::Accepted)
                    } else {
                        CyfsDispatchResult::rejected(
                            Some(id),
                            target,
                            dispatch.reason.unwrap_or_else(|| "rejected".into()),
                            false,
                        )
                    };
                    return Ok(crate::cyfs_dispatch::response(StatusCode::OK, &result));
                }
                Ok(reply(
                    StatusCode::OK,
                    center
                        .group_inbox(
                            &actor,
                            &group,
                            sid.as_deref(),
                            params
                                .get("after_seq")
                                .map(|s| s.parse().map_err(|_| invalid("invalid-after-seq")))
                                .transpose()?
                                .unwrap_or(0),
                            params
                                .get("limit")
                                .map(|s| s.parse().map_err(|_| invalid("invalid-limit")))
                                .transpose()?
                                .unwrap_or(100),
                        )
                        .await?,
                ))
            }
            (&Method::PUT, "inbox") => {
                let encoding = req
                    .headers()
                    .get("content-type")
                    .and_then(|h| h.to_str().ok())
                    .and_then(CyfsNamedObjectEncoding::from_content_type)
                    .ok_or_else(|| invalid("unsupported-content-type"))?;
                if req.headers().contains_key("content-encoding") {
                    return Err(invalid("unsupported-content-encoding"));
                }
                let claimed = req
                    .headers()
                    .get(CYFS_HEADER_OBJ_ID)
                    .and_then(|h| h.to_str().ok())
                    .map(str::to_owned);
                let bytes = body(req, config.max_object_bytes).await?;
                let id = validate_cyfs_dispatch_body(encoding, &bytes, claimed.as_deref())
                    .map_err(invalid)?;
                let (msg, jwt) = match encoding {
                    CyfsNamedObjectEncoding::Json => (
                        MsgObject::from_json_value_checked(
                            serde_json::from_slice(&bytes).map_err(invalid)?,
                        )
                        .map_err(invalid)?
                        .0,
                        None,
                    ),
                    CyfsNamedObjectEncoding::Jwt => {
                        let jwt = String::from_utf8(bytes).map_err(invalid)?;
                        let signed = crate::cyfs_dispatch::verify_signed_message_with(&jwt, center)
                            .await
                            .map_err(|(_, r)| denied(r))?;
                        (signed.msg, Some(jwt))
                    }
                };
                if msg.to_session != sid || msg.to != [group.clone()] || msg.from != actor.did {
                    return Err(denied("sender-or-session-mismatch"));
                }
                // Visitors post no media (SSO-12). A member's own Zone is no visitor: it signed in
                // for the member and already checked what the member may send.
                let caller = center.caller_identity(&ctx).await?;
                let from_members_zone = state.role(&actor.did).is_some()
                    && caller.as_ref().is_some_and(|caller| caller.auth_method == Some(AuthMethod::CrossZoneAssertion));
                if !from_members_zone {
                    MessageCenter::refuse_guest_attachments(caller.as_ref(), &msg)?;
                }
                let dispatch = center.accept_group_message(&actor, msg, jwt).await?;
                let target = target.clone();
                let mut result = if dispatch.ok {
                    CyfsDispatchResult::new(Some(id.clone()), target, CyfsDispatchStatus::Accepted)
                } else {
                    CyfsDispatchResult::rejected(
                        Some(id.clone()),
                        target,
                        dispatch.reason.clone().unwrap_or_else(|| "rejected".into()),
                        false,
                    )
                };
                result.source = Some(CyfsDispatchSource::Upstream);
                let mut response = crate::cyfs_dispatch::response(
                    if dispatch.ok {
                        StatusCode::OK
                    } else {
                        StatusCode::FORBIDDEN
                    },
                    &result,
                );
                if let Some(seq) = center
                    .groups
                    .load(&group)
                    .await?
                    .and_then(|g| g.messages.get(&id.to_string()).map(|m| m.session_seq))
                {
                    response
                        .headers_mut()
                        .insert("cyfs-session-seq", seq.to_string().parse().unwrap());
                }
                Ok(response)
            }
            (&Method::PUT, "join")
            | (&Method::PUT, "guest_requests")
            | (&Method::PUT, "read_markers") => {
                let bytes = body(req, config.max_object_bytes).await?;
                let mut p = base;
                if operation == "read_markers" {
                    let v: Value = serde_json::from_slice(&bytes).map_err(invalid)?;
                    p["session_id"] = if let Some(session) = v.get("session") {
                        let address = MailboxAddress::try_from(
                            session
                                .as_str()
                                .ok_or_else(|| invalid("invalid-session-address"))?
                                .to_owned(),
                        )
                        .map_err(invalid)?;
                        if address.owner() != &group {
                            return Err(missing());
                        }
                        json!(address.session_id())
                    } else {
                        v.get("session_id").cloned().unwrap_or(Value::Null)
                    };
                    p["last_read_seq"] = v["last_read_seq"].clone();
                } else {
                    let v: Value = if bytes.iter().all(u8::is_ascii_whitespace) {
                        json!({})
                    } else {
                        serde_json::from_slice(&bytes).map_err(|_| invalid("invalid-join-body"))?
                    };
                    if !v.is_object() {
                        return Err(invalid("invalid-join-body"));
                    }
                    for key in ["member_did", "idempotency_key", "passphrase"] {
                        if let Some(value) = v.get(key) {
                            p[key] = value.clone();
                        }
                    }
                    if let Some(invite) = params.get("invite") {
                        p["invite"] = json!(invite);
                    }
                    if operation == "guest_requests" {
                        p["request_id"] = v.get("request_id").cloned().unwrap_or(Value::Null);
                    } else if sid.is_none() {
                        // An explicit invitation id accepts that invitation; a
                        // bare join accepts the caller's pending invitation when
                        // one exists and no invite link was given, otherwise it
                        // is a join request.
                        let explicit = v
                            .get("invitation_id")
                            .map(|value| {
                                value
                                    .as_str()
                                    .filter(|id| !id.is_empty())
                                    .ok_or_else(|| invalid("invalid-invitation-id"))
                            })
                            .transpose()?;
                        let pending = state
                            .members
                            .get(&actor.did.to_string())
                            .filter(|m| m.state == MemberStatus::Invited)
                            .and_then(|m| m.invitation_id.as_deref());
                        if let Some(id) = explicit.or(if params.contains_key("invite") {
                            None
                        } else {
                            pending
                        }) {
                            p["invitation_id"] = json!(id);
                        }
                    }
                }
                let method = match operation.as_str() {
                    "read_markers" => "group.update_read_marker",
                    "guest_requests" => "group.submit_guest_request",
                    _ if sid.is_some() => "group.accept_session_invitation",
                    _ if p.get("invitation_id").is_some() => "group.accept_invitation",
                    _ => "group.request_join",
                };
                let mut result = center
                    .group_rpc_authenticated(method, p, ctx, actor.clone())
                    .await?;
                if operation == "join" && sid.is_none() {
                    result["group_did"] = json!(group);
                }
                Ok(reply(StatusCode::OK, result))
            }
            (&Method::GET, op) if op.starts_with("objects/") => {
                let id = ObjId::new(op.trim_start_matches("objects/")).map_err(invalid)?;
                if id.obj_type != OBJ_TYPE_MSG {
                    let context = params.get("context_path").ok_or_else(missing)?;
                    let (mailbox, _) = context.rsplit_once('/').ok_or_else(missing)?;
                    let address = MailboxAddress::try_from(mailbox.to_string()).map_err(invalid)?;
                    if address.owner() != &group {
                        return Err(missing());
                    }
                    center
                        .authorize_group_attachment(&actor, &id, context)
                        .await?;
                    let msg_id = crate::buckets::context_msg_id(context)?;
                    return Ok(crate::object_access::bound_attachment_response(
                        center, &ctx, &msg_id, &id, false, None,
                    )
                    .await);
                }
                center.authorize_group_message(&actor, &id).await?;
                let (object_group, body, jwt) =
                    center.groups.object(&id).await?.ok_or_else(missing)?;
                if object_group != group {
                    return Err(missing());
                }
                let (mime, body) = match jwt {
                    Some(jwt) => (CYFS_CONTENT_TYPE_NAMED_OBJECT_JWT, jwt),
                    None => (
                        CYFS_CONTENT_TYPE_NAMED_OBJECT_JSON,
                        body.ok_or_else(missing)?,
                    ),
                };
                Ok(Response::builder()
                    .status(StatusCode::OK)
                    .header("content-type", mime)
                    .header("cache-control", "no-store")
                    .body(Full::new(Bytes::from(body)).map_err(|e| match e {}).boxed())
                    .unwrap())
            }
            _ => Err(invalid("unsupported-group-operation")),
        }
    }
    .await;
    Some(match result {
        Ok(r) => r,
        Err(e) => request_error(e, req, &target),
    })
}
