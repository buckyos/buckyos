use crate::msg_center::MessageCenter;
use buckyos_api::{
    canonical_zone_of, check_custody, get_buckyos_api_runtime, resolve_signer_key,
    signer_key_before, AccessDenial,
    CrossZoneError, CrossZoneRequest, CustodyError, DeliveryReportResult, DispatchResult,
    Principal, ResolveFailure, SessionScope,
};
use buckyos_http_server::ServerError;
use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::{combinators::BoxBody, BodyExt, Full};
use name_lib::DID;
use ndn_lib::*;
use serde::Deserialize;
use std::collections::HashMap;
use std::time::Duration;

type Body = BoxBody<Bytes, ServerError>;

fn default_max_bytes() -> usize {
    65536
}
fn default_timeout() -> u64 {
    3000
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeDispatchRoute {
    pub target: String,
    pub upstream: String,
    /// Configured routes carry their own Bearer token; automatic routes log in
    /// at the target Zone (`buckyos_api::CrossZoneClient`).
    #[serde(default)]
    pub authorization: Option<String>,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    /// Target Zone of an automatic route; requests go through the cross-Zone client.
    #[serde(skip)]
    pub zone: Option<DID>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CyfsDispatchSettings {
    pub target_zone: Option<String>,
    pub accepted_paths: HashMap<String, DID>,
    pub principal_dids: HashMap<String, DID>,
    pub outgoing: HashMap<String, NativeDispatchRoute>,
    pub max_object_bytes: usize,
    pub joined_groups: Vec<crate::group_sync::JoinedGroupRoute>,
    /// Zone host → gateway origin, for Zones not reachable as `https://<zone>`.
    pub zone_origins: HashMap<String, String>,
}

impl Default for CyfsDispatchSettings {
    fn default() -> Self {
        Self {
            target_zone: None,
            accepted_paths: HashMap::new(),
            principal_dids: HashMap::new(),
            outgoing: HashMap::new(),
            max_object_bytes: default_max_bytes(),
            joined_groups: Vec::new(),
            zone_origins: HashMap::new(),
        }
    }
}

impl CyfsDispatchSettings {
    #[cfg(test)]
    pub(crate) fn message_route(
        &self,
        msg: &MsgObject,
        receiver: &DID,
    ) -> anyhow::Result<Option<NativeDispatchRoute>> {
        if msg.kind == MsgObjKind::GroupMsg {
            let binding = self
                .joined_groups
                .iter()
                .find(|r| r.owner_did == msg.from && &r.group_did == receiver)
                .ok_or_else(|| anyhow::anyhow!("joined-group-route-not-configured"))?;
            return Ok(Some(binding.message_route(msg)?));
        }
        Ok(self.outgoing.get(&receiver.to_string()).cloned())
    }

    pub(crate) fn origin_of_zone(&self, zone: &str) -> String {
        self.zone_origins
            .get(zone)
            .cloned()
            .unwrap_or_else(|| format!("https://{zone}"))
    }

    pub fn parse(settings: &serde_json::Value) -> anyhow::Result<Self> {
        let mut config: Self = settings
            .get("cyfs_dispatch")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        if config.max_object_bytes == 0 || config.max_object_bytes > 1024 * 1024 {
            anyhow::bail!("cyfs_dispatch.max_object_bytes must be in 1..=1048576");
        }
        if !config.accepted_paths.is_empty() && config.target_zone.is_none() {
            anyhow::bail!("CYFS receive paths require target_zone");
        }
        if let Some(zone) = &config.target_zone {
            let mut paths = HashMap::new();
            for (path, did) in &config.accepted_paths {
                let target = normalize_cyfs_dispatch_target(zone, path)?;
                let parsed = reqwest::Url::parse(&target)?;
                if paths
                    .insert(parsed.path().to_string(), did.clone())
                    .is_some()
                {
                    anyhow::bail!("duplicate normalized CYFS receive path");
                }
            }
            config.accepted_paths = paths;
        }
        let mut joined_keys = std::collections::HashSet::new();
        for route in &config.joined_groups {
            route
                .validate()
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
            if !joined_keys.insert((route.owner_did.to_string(), route.group_did.to_string())) {
                anyhow::bail!("duplicate joined group reader binding");
            }
        }
        for origin in config.zone_origins.values() {
            let url = reqwest::Url::parse(origin)?;
            if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() || url.path() != "/" {
                anyhow::bail!("zone origin must be an http(s) origin");
            }
        }
        for (did, route) in &config.outgoing {
            DID::from_str(did).map_err(|e| anyhow::anyhow!("invalid native recipient: {e}"))?;
            let target = reqwest::Url::parse(&route.target)?;
            if target.scheme() != "https"
                || target.query().is_some()
                || target.fragment().is_some()
                || normalize_cyfs_dispatch_target(target.host_str().unwrap_or(""), target.path())?
                    != route.target
            {
                anyhow::bail!("native dispatch target must be a canonical https dispatch target");
            }
            let upstream = reqwest::Url::parse(&route.upstream)?;
            if !matches!(upstream.scheme(), "http" | "https")
                || upstream.host_str().is_none()
                || upstream.path() != "/"
                || upstream.query().is_some()
                || upstream.fragment().is_some()
                || !upstream.username().is_empty()
                || upstream.password().is_some()
                || route.timeout_ms == 0
                || route
                    .authorization
                    .as_ref()
                    .is_none_or(|a| a.is_empty() || http::HeaderValue::from_str(a).is_err())
            {
                anyhow::bail!("native dispatch requires an http(s) origin, authorization and positive timeout");
            }
        }
        Ok(config)
    }
}

pub(crate) fn response(status: StatusCode, result: &CyfsDispatchResult) -> Response<Body> {
    let mut response = Response::new(
        Full::new(Bytes::from(serde_json::to_vec(result).unwrap()))
            .map_err(|e| match e {})
            .boxed(),
    );
    *response.status_mut() = status;
    result.apply_headers(response.headers_mut());
    response
}

fn rejected(code: StatusCode, target: &str, id: Option<ObjId>, reason: &str) -> Response<Body> {
    response(
        code,
        &CyfsDispatchResult::rejected(id, target.into(), reason, code.is_server_error()),
    )
}

fn unknown(code: StatusCode, target: &str, reason: &str) -> Response<Body> {
    let mut response = Response::new(
        Full::new(Bytes::from(
            serde_json::json!({"target":target,"error":reason}).to_string(),
        ))
        .map_err(|e| match e {})
        .boxed(),
    );
    *response.status_mut() = code;
    response
        .headers_mut()
        .insert(CYFS_HEADER_DISPATCH_ERROR, reason.parse().unwrap());
    response
        .headers_mut()
        .insert("cache-control", "no-store".parse().unwrap());
    response
        .headers_mut()
        .insert("content-type", "application/json".parse().unwrap());
    response
}

fn dispatch_result(result: DispatchResult, target: String, receiver: &DID) -> CyfsDispatchResult {
    if result.ok
        && (result.delivered_recipients.contains(receiver)
            || result.delivered_group.as_ref() == Some(receiver))
    {
        CyfsDispatchResult::new(Some(result.msg_id), target, CyfsDispatchStatus::Accepted)
    } else {
        CyfsDispatchResult::rejected(Some(result.msg_id), target, "acl-denied", false)
    }
}

/// Agreed receive path of a Zone user or Agent: reachable through the Zone
/// gateway's `/kapi/msg-center/` route without any configuration.
pub(crate) fn user_inbox_path(did: &DID) -> String {
    format!("{USER_INBOX_PREFIX}{}/inbox", did.to_string())
}

pub(crate) const USER_INBOX_PREFIX: &str = "/kapi/msg-center/";
/// Service id other Zones' msg-centers log in for.
pub(crate) const MSG_CENTER_SERVICE: &str = "msg-center";

fn parse_user_inbox_path(path: &str) -> Option<DID> {
    let did = path.strip_prefix(USER_INBOX_PREFIX)?.strip_suffix("/inbox")?;
    (!did.contains('/')).then(|| DID::from_str(did).ok()).flatten()
}

pub(crate) fn local_zone_host() -> Option<String> {
    get_buckyos_api_runtime()
        .ok()
        .map(|runtime| runtime.zone_id.to_host_name())
        .filter(|host| !host.is_empty())
}

pub(crate) async fn serve(center: &MessageCenter, mut req: Request<Body>) -> Response<Body> {
    let config = center.cyfs_dispatch.read().unwrap().clone();
    let host = req
        .headers()
        .get("host")
        .and_then(|v| v.to_str().ok())
        .or_else(|| req.uri().host())
        .unwrap_or("");
    let target = match normalize_cyfs_dispatch_target(host, req.uri().path()) {
        Ok(target) => target,
        Err(_) => return rejected(StatusCode::BAD_REQUEST, "", None, "invalid-target"),
    };
    let zone = config.target_zone.clone().or_else(local_zone_host);
    let expected = zone
        .as_deref()
        .and_then(|zone| normalize_cyfs_dispatch_target(zone, req.uri().path()).ok());
    if expected.as_deref() != Some(&target) {
        return rejected(StatusCode::NOT_FOUND, &target, None, "no-handler");
    }
    let parsed = reqwest::Url::parse(&target).unwrap();
    let receiver = match config.accepted_paths.get(parsed.path()).cloned().or_else(|| {
        parse_user_inbox_path(parsed.path()).filter(|did| center.is_registered_recipient(did))
    }) {
        Some(receiver) if center.is_local_recipient(&receiver) => receiver,
        _ => return rejected(StatusCode::NOT_FOUND, &target, None, "no-handler"),
    };
    let receiver = &receiver;
    if req.method() != http::Method::PUT && req.method() != http::Method::GET {
        return rejected(
            StatusCode::METHOD_NOT_ALLOWED,
            &target,
            None,
            "method-not-allowed",
        );
    }
    // Only a verify-hub session of this Zone gets in: a sender of another Zone
    // logged in by its Zone's device (跨Zone登录断言契约 §5), or the principal of
    // a configured route. A signed message proves its content, not its sender.
    let Some(token) = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string)
    else {
        return rejected(StatusCode::UNAUTHORIZED, &target, None, "unauthenticated");
    };
    let ctx = kRPC::RPCContext {
        token: Some(token),
        from_ip: Some(std::net::IpAddr::from([127, 0, 0, 1])),
        ..Default::default()
    };
    let caller = crate::owner_session::serve_opened(
        "cyfs_inbox",
        SessionScope::MsgInbox,
        center.caller_identity(&ctx),
    )
    .await;
    let caller = match caller {
        Ok(Some(caller)) => caller,
        Err(error) if AccessDenial::from_rpc_error(&error).is_some() => {
            return rejected(StatusCode::FORBIDDEN, &target, None, "acl-denied")
        }
        _ => return rejected(StatusCode::UNAUTHORIZED, &target, None, "unauthenticated"),
    };
    let principal = match caller
        .user_did
        .clone()
        .or_else(|| config.principal_dids.get(&caller.user_id).cloned())
        .or_else(|| DID::from_str(&caller.user_id).ok())
    {
        Some(principal) => principal,
        None => return rejected(StatusCode::UNAUTHORIZED, &target, None, "invalid-principal"),
    };
    // Another Zone's senders share a budget per sender.
    if caller.external && !center.take_ingress_budget(&principal) {
        return response(
            StatusCode::TOO_MANY_REQUESTS,
            &CyfsDispatchResult::rejected(None, target.clone(), "rate-limited", true),
        );
    }
    if req.method() == http::Method::GET {
        let id = match parse_cyfs_dispatch_status_query(req.uri().query().unwrap_or("")) {
            Ok(id) => id,
            Err(_) => return rejected(StatusCode::BAD_REQUEST, &target, None, "invalid-query"),
        };
        return match center
            .query_cyfs_dispatch(&principal.to_string(), &target, &id)
            .await
        {
            Ok(Some(result)) => {
                let mut result = dispatch_result(result, target, receiver);
                result.source = Some(CyfsDispatchSource::Upstream);
                response(StatusCode::OK, &result)
            }
            Ok(None) => unknown(StatusCode::NOT_FOUND, &target, CYFS_DISPATCH_ERROR_UNKNOWN),
            Err(_) => unknown(
                StatusCode::SERVICE_UNAVAILABLE,
                &target,
                "status-unavailable",
            ),
        };
    }
    if req.uri().query().is_some() {
        return rejected(StatusCode::BAD_REQUEST, &target, None, "invalid-query");
    }
    let encoding = match req
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .and_then(CyfsNamedObjectEncoding::from_content_type)
    {
        Some(encoding) if !req.headers().contains_key("content-encoding") => encoding,
        _ => {
            return rejected(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                &target,
                None,
                "unsupported-content-type",
            )
        }
    };
    let claimed = req
        .headers()
        .get(CYFS_HEADER_OBJ_ID)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if req.headers().get("content-length").is_some_and(|v| {
        v.to_str()
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .is_none_or(|v| v > config.max_object_bytes)
    }) {
        return rejected(
            StatusCode::PAYLOAD_TOO_LARGE,
            &target,
            None,
            "object-too-large",
        );
    }
    let mut body = Vec::new();
    while let Some(frame) = req.body_mut().frame().await {
        match frame {
            Ok(frame) => {
                if let Some(bytes) = frame.data_ref() {
                    if bytes.len() > config.max_object_bytes - body.len() {
                        return rejected(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            &target,
                            None,
                            "object-too-large",
                        );
                    }
                    body.extend_from_slice(bytes);
                }
            }
            Err(_) => return rejected(StatusCode::BAD_REQUEST, &target, None, "body-read-failed"),
        }
    }
    let id = match validate_cyfs_dispatch_body(encoding, &body, claimed.as_deref()) {
        Ok(id) => id,
        Err(_) => return rejected(StatusCode::BAD_REQUEST, &target, None, "invalid-object"),
    };
    let (msg, msg_id, jwt) = match encoding {
        CyfsNamedObjectEncoding::Json => {
            let parsed = serde_json::from_slice(&body)
                .map_err(|error| NdnError::DecodeError(error.to_string()))
                .and_then(MsgObject::from_json_value_checked);
            match parsed {
                Ok((msg, msg_id)) => (msg, msg_id, None),
                Err(_) => {
                    return rejected(
                        StatusCode::BAD_REQUEST,
                        &target,
                        Some(id),
                        "invalid-message",
                    )
                }
            }
        }
        // A signed message must verify; it is never downgraded to the JSON
        // form (CYFS 标准对象 §16.5).
        CyfsNamedObjectEncoding::Jwt => {
            let jwt = String::from_utf8(body).unwrap_or_default();
            match verify_signed_message_with(&jwt, center).await {
                Ok(signed) => (signed.msg, signed.obj_id, Some(jwt)),
                Err((code, reason)) => return rejected(code, &target, Some(id), reason),
            }
        }
    };
    if msg_id != id {
        return rejected(
            StatusCode::BAD_REQUEST,
            &target,
            Some(id),
            "invalid-message-object-id",
        );
    }
    if msg.from != principal || !msg.to.contains(receiver) {
        return rejected(
            StatusCode::FORBIDDEN,
            &target,
            Some(id),
            "sender-or-target-mismatch",
        );
    }
    match center
        .dispatch_to_receiver(msg, jwt, receiver.clone(), target.clone())
        .await
    {
        Ok(result) => {
            let result = dispatch_result(result, target, receiver);
            response(
                if result.status == CyfsDispatchStatus::Accepted {
                    StatusCode::OK
                } else {
                    StatusCode::FORBIDDEN
                },
                &result,
            )
        }
        Err(kRPC::RPCErrors::NoPermission(_)) => {
            rejected(StatusCode::FORBIDDEN, &target, Some(id), "acl-denied")
        }
        Err(error) => {
            log::warn!("CYFS receive transaction failed: {}", error);
            unknown(
                StatusCode::SERVICE_UNAVAILABLE,
                &target,
                CYFS_DISPATCH_ERROR_OUTCOME_UNKNOWN,
            )
        }
    }
}

/// Verify a signed message: the key behind its kid, and that the signer may
/// speak for `from` (the one custody rule, `buckyos_api::check_custody`).
/// The key is the current one; a message it does not verify, signed before the
/// current document was issued, is checked with the key in force when it was
/// signed (`created_at_ms`).
pub(crate) async fn verify_signed_message_with(
    jwt: &str,
    center: &MessageCenter,
) -> std::result::Result<MsgObjectJwt, (StatusCode, &'static str)> {
    let decoded =
        decode_msg_object_jwt(jwt).map_err(|_| (StatusCode::BAD_REQUEST, "invalid-message"))?;
    let resolver = center.custody.get();
    let failed = |code: StatusCode, reason: &'static str, detail: String| {
        log::warn!(
            "signed message {} from {} (kid {}) rejected: {}{}",
            decoded.obj_id.to_string(),
            decoded.msg.from.to_string(),
            decoded.kid,
            reason,
            detail
        );
        (code, reason)
    };
    let custody_error = |error: CustodyError| match error {
        CustodyError::UnknownSigner => failed(StatusCode::FORBIDDEN, "unknown-signing-key", String::new()),
        CustodyError::NotAuthorized => failed(StatusCode::FORBIDDEN, "signer-mismatch", String::new()),
        // An unresolved document proves nothing: the sender retries later.
        CustodyError::Unavailable(failure) => failed(
            StatusCode::SERVICE_UNAVAILABLE,
            "signing-key-unavailable",
            format!(" ({failure})"),
        ),
    };
    let current = resolve_signer_key(resolver.as_ref(), &decoded.kid)
        .await
        .map_err(custody_error)?;
    let local = center
        .is_hosted_identity(&decoded.msg.from)
        .then(|| center.local_zone_did())
        .flatten();
    let signer = match verify_msg_object_jwt(jwt, &current.key) {
        Ok(verified) => {
            check_custody(resolver.as_ref(), &current, &decoded.msg.from, local)
                .await
                .map_err(custody_error)?;
            return Ok(verified);
        }
        Err(_) => signer_key_before(resolver.as_ref(), &current, decoded.msg.created_at_ms / 1000)
            .await
            .map_err(custody_error)?
            .unwrap_or(current),
    };
    // A key that may not speak for `from` is reported before a signature that does not verify.
    check_custody(resolver.as_ref(), &signer, &decoded.msg.from, local)
        .await
        .map_err(custody_error)?;
    verify_msg_object_jwt(jwt, &signer.key)
        .map_err(|_| failed(StatusCode::FORBIDDEN, "invalid-signature", String::new()))
}

/// Where native delivery to `target` goes without configuration: the
/// target's Zone (name service), its agreed receive path, the Zone gateway.
pub(crate) async fn auto_route(
    center: &MessageCenter,
    target: &DID,
) -> std::result::Result<NativeDispatchRoute, DeliveryReportResult> {
    let failure = |code: &str, message: String, retryable: bool| DeliveryReportResult {
        ok: false,
        error_code: Some(code.to_string()),
        error_message: Some(message),
        retryable: Some(retryable),
        retry_after_ms: retryable.then_some(60_000),
        ..Default::default()
    };
    let Some(client) = center.cross_zone.get() else {
        return Err(failure(
            "native-route-unavailable",
            "this node cannot reach other Zones (no device key)".into(),
            false,
        ));
    };
    let zone = match canonical_zone_of(center.custody.get().as_ref(), target, None).await {
        Ok(Some(zone)) => zone,
        Ok(None) | Err(ResolveFailure::NotFound(_)) => {
            return Err(failure(
                "native-route-unresolved",
                format!("{} has no Zone", target.to_string()),
                false,
            ))
        }
        Err(error) => return Err(failure("native-route-unavailable", error.to_string(), true)),
    };
    let host = client.zone_host(&zone).await.map_err(|error| {
        let retryable = error.is_retryable();
        let code = if retryable {
            "native-route-unavailable"
        } else {
            "native-route-unresolved"
        };
        failure(code, error.to_string(), retryable)
    })?;
    let target_url = normalize_cyfs_dispatch_target(&host, &user_inbox_path(target))
        .map_err(|error| failure("native-route-unresolved", error.to_string(), false))?;
    let origin = center.cyfs_dispatch.read().unwrap().origin_of_zone(&host);
    Ok(NativeDispatchRoute {
        target: target_url,
        upstream: origin,
        authorization: None,
        timeout_ms: 15_000,
        zone: Some(zone),
    })
}

pub(crate) fn delivery_report(result: CyfsDispatchResult) -> DeliveryReportResult {
    match result.status {
        CyfsDispatchStatus::Accepted => DeliveryReportResult {
            ok: true,
            external_msg_id: result.obj_id.map(|id| id.to_string()),
            ..Default::default()
        },
        CyfsDispatchStatus::Cached => DeliveryReportResult {
            ok: false,
            error_code: Some("cyfs-cached".into()),
            error_message: Some("Receiver cached the object; acceptance is pending".into()),
            retryable: Some(true),
            retry_after_ms: Some(30_000),
            ..Default::default()
        },
        CyfsDispatchStatus::Rejected => DeliveryReportResult {
            ok: false,
            error_code: Some("cyfs-rejected".into()),
            error_message: result.reason,
            retryable: result.retryable,
            ..Default::default()
        },
    }
}

/// Send one queued message. When the message was received in signed form, the
/// JWT original is sent so the signature reaches the receiver.
#[cfg(test)]
pub(crate) async fn send(
    center: Option<&MessageCenter>,
    route: &NativeDispatchRoute,
    msg: &MsgObject,
    jwt: Option<&str>,
    expected_id: &ObjId,
) -> anyhow::Result<DeliveryReportResult> {
    send_authenticated(center, route, msg, jwt, expected_id).await
}

pub(crate) async fn send_authenticated(
    center: Option<&MessageCenter>,
    route: &NativeDispatchRoute,
    msg: &MsgObject,
    jwt: Option<&str>,
    expected_id: &ObjId,
) -> anyhow::Result<DeliveryReportResult> {
    let (id, json_body) = msg.gen_obj_id();
    if &id != expected_id {
        anyhow::bail!("native delivery body does not match the queued ObjectId");
    }
    let (encoding, body) = match jwt {
        Some(jwt) => {
            if build_named_object_by_jwt(OBJ_TYPE_MSG, jwt)?.0 != id {
                anyhow::bail!("stored message JWT does not match the queued ObjectId");
            }
            (CyfsNamedObjectEncoding::Jwt, jwt.to_string())
        }
        None => (CyfsNamedObjectEncoding::Json, json_body),
    };
    let target = reqwest::Url::parse(&route.target)?;
    let host = target
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("native dispatch target has no host"))?
        .to_string();
    let operation = async {
        let mut response = match route.authorization.as_deref() {
            // A configured route carries its own credential.
            Some(authorization) => {
                let mut url = reqwest::Url::parse(&route.upstream)?;
                url.set_path(target.path());
                reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()?
                    .put(url)
                    .header("host", &host)
                    .header("authorization", authorization)
                    .header("content-type", encoding.content_type())
                    .header(CYFS_HEADER_OBJ_ID, id.to_string())
                    .body(body)
                    .send()
                    .await?
            }
            None => {
                let center = center.ok_or_else(|| anyhow::anyhow!("cross-zone-unavailable"))?;
                let client = center
                    .cross_zone
                    .get()
                    .ok_or_else(|| anyhow::anyhow!("cross-zone-unavailable"))?;
                let request = CrossZoneRequest::new(http::Method::PUT, target.path())
                    .header("content-type", encoding.content_type())
                    .header(CYFS_HEADER_OBJ_ID, id.to_string())
                    .body(body)
                    .timeout(Duration::from_millis(route.timeout_ms));
                let principal = Principal::new(msg.from.clone());
                let sent = match &route.zone {
                    Some(zone) => client.request_to(zone, &host, MSG_CENTER_SERVICE, &principal, request).await,
                    None => client.request_host(&host, MSG_CENTER_SERVICE, &principal, request).await,
                };
                match sent {
                    Ok(response) => response,
                    Err(error @ CrossZoneError::Transport(_)) => return Err(error.into()),
                    // The target Zone refused the sender: retrying changes nothing
                    // unless it could not resolve a Zone right now.
                    Err(error) => {
                        return Ok(DeliveryReportResult {
                            ok: false,
                            error_code: Some("cross-zone-auth-rejected".into()),
                            error_message: Some(error.to_string()),
                            retryable: Some(error.is_retryable()),
                            retry_after_ms: error.is_retryable().then_some(60_000),
                            ..Default::default()
                        })
                    }
                }
            }
        };
        let status = response.status();
        let headers = response.headers().clone();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if bytes.len() + chunk.len() > 65536 {
                anyhow::bail!("dispatch response too large");
            }
            bytes.extend_from_slice(&chunk);
        }
        let result = parse_cyfs_dispatch_result(
            status.as_u16(),
            &headers,
            &bytes,
            &id,
            &route.target,
            false,
        )
        .inspect_err(|error| {
            log::warn!(
                "unreadable dispatch answer from {}: HTTP {} {:?} body {:?}: {}",
                route.target,
                status,
                headers.get("content-type"),
                String::from_utf8_lossy(&bytes[..bytes.len().min(300)]),
                error
            )
        })?;
        Ok::<_, anyhow::Error>(delivery_report(result))
    };
    tokio::time::timeout(Duration::from_millis(route.timeout_ms), operation).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn cyfs_dispatch_sender_replays_identical_object_until_accepted() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let route = NativeDispatchRoute {
            target: "https://alice.example/inbox".into(),
            upstream: format!("http://{}", listener.local_addr().unwrap()),
            authorization: Some("Bearer original-token".into()),
            timeout_ms: 1000,
            zone: None,
        };
        let msg = MsgObject {
            from: DID::new("bns", "bob"),
            to: vec![DID::new("bns", "alice")],
            created_at_ms: 1,
            ..Default::default()
        };
        let (id, original) = msg.gen_obj_id();
        let server_id = id.clone();
        let task = tokio::spawn(async move {
            for (status, code) in [
                (CyfsDispatchStatus::Cached, "202 Accepted"),
                (CyfsDispatchStatus::Accepted, "200 OK"),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                loop {
                    let mut chunk = [0u8; 4096];
                    let size = socket.read(&mut chunk).await.unwrap();
                    assert!(size > 0);
                    request.extend_from_slice(&chunk[..size]);
                    if let Some(split) = request.windows(4).position(|v| v == b"\r\n\r\n") {
                        if request.len() >= split + 4 + original.len() {
                            let headers = std::str::from_utf8(&request[..split])
                                .unwrap()
                                .to_ascii_lowercase();
                            assert!(headers.starts_with("put /inbox http/1.1"));
                            assert!(headers.contains("host: alice.example"));
                            assert!(headers.contains("authorization: bearer original-token"));
                            assert_eq!(&request[split + 4..], original.as_bytes());
                            break;
                        }
                    }
                }
                let result = CyfsDispatchResult::new(
                    Some(server_id.clone()),
                    "https://alice.example/inbox".into(),
                    status,
                );
                let body = serde_json::to_string(&result).unwrap();
                let response = format!("HTTP/1.1 {code}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\ncyfs-dispatch-status: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", status.as_str(), body.len());
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let pending = send(None, &route, &msg, None, &id).await.unwrap();
        assert!(!pending.ok);
        assert_eq!(pending.retryable, Some(true));
        assert_eq!(pending.error_code.as_deref(), Some("cyfs-cached"));
        let accepted = send(None, &route, &msg, None, &id).await.unwrap();
        assert!(accepted.ok);
        assert_eq!(
            accepted.external_msg_id.as_deref(),
            Some(id.to_string().as_str())
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn cyfs_dispatch_sender_replays_the_jwt_form_when_kept() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let route = NativeDispatchRoute {
            target: "https://alice.example/inbox".into(),
            upstream: format!("http://{}", listener.local_addr().unwrap()),
            authorization: Some("Bearer original-token".into()),
            timeout_ms: 1000,
            zone: None,
        };
        let msg = MsgObject {
            from: DID::new("dev", "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8"),
            to: vec![DID::new("bns", "alice")],
            to_session: Some("s".into()),
            created_at_ms: 1,
            ..Default::default()
        };
        let key = jsonwebtoken::EncodingKey::from_ed_pem(
            b"-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----\n",
        )
        .unwrap();
        let jwt = msg
            .to_jwt(&key, &format!("{}#main_key", msg.from.to_string()))
            .unwrap();
        let id = msg.gen_obj_id().0;
        let server_id = id.clone();
        let expected_body = jwt.clone();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            loop {
                let mut chunk = [0u8; 4096];
                let size = socket.read(&mut chunk).await.unwrap();
                assert!(size > 0);
                request.extend_from_slice(&chunk[..size]);
                if let Some(split) = request.windows(4).position(|v| v == b"\r\n\r\n") {
                    if request.len() >= split + 4 + expected_body.len() {
                        let headers = std::str::from_utf8(&request[..split])
                            .unwrap()
                            .to_ascii_lowercase();
                        assert!(headers.contains("content-type: application/cyfs-named-object+jwt"));
                        assert!(
                            headers.contains(&format!("cyfs-obj-id: {}", server_id.to_string()))
                        );
                        assert_eq!(&request[split + 4..], expected_body.as_bytes());
                        break;
                    }
                }
            }
            let result = CyfsDispatchResult::new(
                Some(server_id.clone()),
                "https://alice.example/inbox".into(),
                CyfsDispatchStatus::Accepted,
            );
            let body = serde_json::to_string(&result).unwrap();
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nCache-Control: no-store\r\ncyfs-dispatch-status: accepted\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let accepted = send(None, &route, &msg, Some(&jwt), &id).await.unwrap();
        assert!(accepted.ok);
        task.await.unwrap();

        // A kept JWT that does not belong to the queued message is refused.
        let mut other = msg.clone();
        other.created_at_ms = 2;
        assert!(send(None, &route, &other, Some(&jwt), &other.gen_obj_id().0)
            .await
            .is_err());
    }

    #[test]
    fn cyfs_dispatch_settings_reject_ambiguous_routes() {
        for target in [
            "https://alice.example/inbox/@/field",
            "https://alice.example/a/../inbox",
            "http://alice.example/inbox",
        ] {
            assert!(CyfsDispatchSettings::parse(&serde_json::json!({"cyfs_dispatch":{
                "outgoing":{"did:bns:alice":{"target":target,"upstream":"http://localhost:4050","authorization":"Bearer token"}}
            }})).is_err());
        }
        assert!(CyfsDispatchSettings::parse(
            &serde_json::json!({"cyfs_dispatch":{"accepted_paths":{"/inbox":"did:bns:alice"}}})
        )
        .is_err());
    }
}
