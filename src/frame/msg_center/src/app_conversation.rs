use crate::msg_center::MessageCenter;
use crate::owner_session::normalize_title;
use buckyos_api::{
    AppConversationError as Error, AppConversationReply as Reply, AppRequestReceipt,
    AppRequestStatus, DeliveryState, MailboxAddress, MailboxKind, MsgCenterGetAppRequestReq,
    MsgCenterOpenAppSessionReq, OpenedAppSession, OwnerSessionState, PostSendResult,
    SessionLifecycle, TokenPrincipalKind,
};
use kRPC::{RPCContext, RPCErrors};
use name_lib::DID;
use ndn_lib::{
    MsgContent, MsgContentFormat, MsgObjKind, MsgObject, ObjId, RefItem, RefRole, RefTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

pub(crate) const APP_SEND_SCOPE: &str = "app_send_v1";

pub(crate) struct AppSubmission {
    pub key: String,
    pub digest: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum AppAdmission {
    App {
        digest: String,
        post: PostSendResult,
    },
    Plain(PostSendResult),
}

impl AppAdmission {
    pub(crate) fn replay(self, app: Option<&AppSubmission>) -> Result<PostSendResult, RPCErrors> {
        match (self, app) {
            (Self::Plain(post), None) => Ok(post),
            (Self::App { digest, mut post }, Some(request)) => {
                if digest != request.digest {
                    post.ok = false;
                    post.reason = Some("app_request_conflict".into());
                }
                Ok(post)
            }
            _ => Err(RPCErrors::ReasonError(
                "unexpected app request scope".into(),
            )),
        }
    }
}

fn digest(value: serde_json::Value) -> String {
    hex::encode(Sha256::digest(value.to_string().as_bytes()))
}

fn valid(value: &str, max: usize) -> bool {
    !value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

fn reject<T>(error: Error) -> Reply<T> {
    Reply::Error {
        retryable: matches!(error, Error::Busy | Error::Unavailable),
        error,
    }
}

impl MessageCenter {
    pub(crate) async fn discard_app_attempt(
        &self,
        id: &ObjId,
        msg: &MsgObject,
    ) -> Result<(), RPCErrors> {
        if let Some(buckets) = self.open_buckets().await? {
            let prefix = Self::attachment_prefix(id, msg);
            self.purge_message(&buckets, id, Some(prefix)).await?;
        }
        Ok(())
    }

    async fn authorize_app_conversation(
        &self,
        ctx: &RPCContext,
        owner: &DID,
        write: bool,
    ) -> Result<(), RPCErrors> {
        if let Some(caller) = self.caller_identity(ctx).await? {
            if caller.principal_kind != TokenPrincipalKind::User
                || caller.user_did.as_ref() != Some(owner)
                || caller.app_key != "system:control-panel"
            {
                return Err(RPCErrors::NoPermission(
                    "app conversation requires the owner's system session".into(),
                ));
            }
        }
        if write {
            self.authorize_owner_write(ctx, owner).await
        } else {
            self.authorize_owner_read(ctx, owner).await
        }
    }

    async fn checked_app_session(
        &self,
        owner: &DID,
        app_id: &str,
        session_id: &str,
    ) -> Result<Reply<OwnerSessionState>, RPCErrors> {
        if !valid(app_id, 512) || MailboxAddress::validate_session_id(session_id).is_err() {
            return Ok(reject(Error::InvalidParams));
        }
        let Some(session) = self.msg_box_db.get_owner_session(owner, session_id).await? else {
            return Ok(reject(Error::NotFound));
        };
        if !session.registered && session.deleted_at_ms.is_some() {
            return Ok(reject(
                if session.origin.as_deref() == Some(&format!("app:{app_id}")) {
                    Error::Deleted
                } else {
                    Error::Denied
                },
            ));
        }
        let source = self
            .msg_box_db
            .get_owner_ui_session_state(owner, session_id, "ui.source")
            .await?;
        if !session.registered
            || session.peer_did.is_none()
            || source.as_ref().and_then(|s| s.value.as_str()) != Some(app_id)
            || session.binding.as_ref().and_then(|b| b["kind"].as_str()) != Some("native")
        {
            return Ok(reject(Error::Denied));
        }
        if session.lifecycle == SessionLifecycle::Archived {
            return Ok(reject(Error::Archived));
        }
        Ok(Reply::Ok(session))
    }

    pub(crate) async fn open_app_session(
        &self,
        req: MsgCenterOpenAppSessionReq,
        ctx: &RPCContext,
    ) -> Result<Reply<OpenedAppSession>, RPCErrors> {
        self.authorize_app_conversation(ctx, &req.owner, req.session_id.is_none())
            .await?;
        if !valid(&req.app_id, 512) || req.app_id.trim() != req.app_id {
            return Ok(reject(Error::InvalidParams));
        }
        let session_id = match (&req.session_id, &req.peer_did) {
            (Some(id), None)
                if req.conversation_key.is_none()
                    && req.title.is_none()
                    && req.memory_mode.is_none() =>
            {
                id.clone()
            }
            (None, Some(peer)) => {
                let id = match req.conversation_key.as_deref().map(str::trim) {
                    Some(key) if valid(key, 128) => {
                        format!("app-{}", digest(json!([req.owner, req.app_id, peer, key])))
                    }
                    Some(_) => return Ok(reject(Error::InvalidParams)),
                    None => uuid::Uuid::new_v4().to_string(),
                };
                if req
                    .title
                    .as_deref()
                    .is_some_and(|title| title.trim().chars().any(char::is_control))
                {
                    return Ok(reject(Error::InvalidParams));
                }
                let Ok(title) = normalize_title(req.title) else {
                    return Ok(reject(Error::InvalidParams));
                };
                let mut session =
                    Self::new_owner_session_state(req.owner.clone(), id.clone(), Self::now_ms());
                session.registered = true;
                session.origin = Some(format!("app:{}", req.app_id));
                session.peer_did = Some(peer.clone());
                session.binding = Some(json!({ "kind": "native", "targetDid": peer }));
                session.title = title;
                session.memory_mode = req.memory_mode.unwrap_or_default();
                if self
                    .msg_box_db
                    .insert_app_session(&session, &req.app_id)
                    .await?
                {
                    return Ok(Reply::Ok(OpenedAppSession {
                        session,
                        created: true,
                    }));
                }
                id
            }
            _ => return Ok(reject(Error::InvalidParams)),
        };
        let session = match self
            .checked_app_session(&req.owner, &req.app_id, &session_id)
            .await?
        {
            Reply::Ok(session) => session,
            Reply::Error { error, .. } => return Ok(reject(error)),
        };
        if req.peer_did.is_some() && req.peer_did != session.peer_did {
            return Ok(reject(Error::Denied));
        }
        if req
            .memory_mode
            .is_some_and(|mode| mode != session.memory_mode)
        {
            return Ok(reject(Error::MemoryModeConflict));
        }
        Ok(Reply::Ok(OpenedAppSession {
            session,
            created: false,
        }))
    }

    async fn app_receipt(
        &self,
        request_id: String,
        result: PostSendResult,
    ) -> Result<Reply<AppRequestReceipt>, RPCErrors> {
        if !result.ok {
            return Ok(reject(match result.reason.as_deref() {
                Some("app_request_conflict") => Error::Conflict,
                Some("blocked_author") => Error::Denied,
                Some(reason) if reason.starts_with("recipient-has-no-inbox:") => Error::NotFound,
                _ => Error::Unavailable,
            }));
        }
        let mut receipt = AppRequestReceipt {
            request_id,
            status: AppRequestStatus::Accepted,
            message_id: Some(result.msg_id),
            error: None,
            retryable: None,
        };
        for delivery in result.deliveries {
            if self
                .msg_box_db
                .get_delivery(&delivery.delivery_id)
                .await?
                .is_some_and(|d| matches!(d.state, DeliveryState::Failed | DeliveryState::Dead))
            {
                receipt.status = AppRequestStatus::Failed;
                receipt.error = Some(Error::DeliveryFailed);
                receipt.retryable = Some(false);
            }
        }
        Ok(Reply::Ok(receipt))
    }

    pub(crate) async fn app_request(
        &self,
        req: MsgCenterGetAppRequestReq,
        payload: Option<(String, Vec<String>)>,
        ctx: &RPCContext,
    ) -> Result<Reply<AppRequestReceipt>, RPCErrors> {
        self.authorize_app_conversation(ctx, &req.owner, payload.is_some())
            .await?;
        let request_id = req.request_id.trim().to_string();
        if !valid(&request_id, 128) {
            return Ok(reject(Error::InvalidParams));
        }
        let hash = Sha256::digest(json!([req.app_id, request_id]).to_string().as_bytes());
        let key = hex::encode(hash);
        let _guard = if payload.is_some() {
            let slot = usize::from(hash[0]) % self.app_request_locks.len();
            Some(self.app_request_locks[slot].lock().await)
        } else {
            None
        };
        let session = match self
            .checked_app_session(&req.owner, &req.app_id, &req.session_id)
            .await?
        {
            Reply::Ok(session) => session,
            Reply::Error { error, .. } => return Ok(reject(error)),
        };
        let mailbox = MailboxAddress::new(req.owner.clone(), Some(req.session_id.clone()))
            .map_err(RPCErrors::ParseRequestError)?;
        let scope = mailbox.to_string();
        let load = || {
            self.msg_box_db.get_idempotency_result::<AppAdmission>(
                APP_SEND_SCOPE,
                &scope,
                &key,
                Self::now_ms(),
            )
        };
        let cached = load().await?;
        let Some((text, attachments)) = payload else {
            return match cached.map(|row| row.result) {
                Some(AppAdmission::App { post, .. }) => self.app_receipt(request_id, post).await,
                Some(_) => Err(RPCErrors::ReasonError("invalid app request result".into())),
                None => Ok(Reply::Ok(AppRequestReceipt {
                    request_id,
                    status: AppRequestStatus::NotFound,
                    message_id: None,
                    error: None,
                    retryable: None,
                })),
            };
        };
        let text = text.trim();
        if text.encode_utf16().count() > 65536
            || attachments.len() > 32
            || (text.is_empty() && attachments.is_empty())
        {
            return Ok(reject(Error::InvalidParams));
        }
        let submission = AppSubmission {
            key: key.clone(),
            digest: digest(json!([text, attachments])),
        };
        if let Some(row) = cached {
            return self
                .app_receipt(request_id, row.result.replay(Some(&submission))?)
                .await;
        }
        let mut refs = Vec::new();
        for raw in attachments {
            let Ok(obj_id) = ObjId::new(&raw) else {
                return Ok(reject(Error::InvalidParams));
            };
            refs.push(RefItem {
                role: RefRole::Input,
                target: RefTarget::DataObj {
                    obj_id,
                    uri_hint: Some(format!("cyfs://{raw}")),
                },
                label: None,
            });
        }
        let Some(peer) = session.peer_did else {
            return Ok(reject(Error::NotFound));
        };
        let msg = MsgObject {
            from: req.owner,
            to: vec![peer],
            kind: MsgObjKind::Chat,
            to_session: Some(req.session_id),
            content: MsgContent {
                format: Some(MsgContentFormat::TextPlain),
                content: text.to_owned(),
                refs,
                ..Default::default()
            },
            nonce: Some((uuid::Uuid::new_v4().as_u128() as u64) >> 11),
            created_at_ms: Self::now_ms(),
            ..Default::default()
        };
        self.authorize_mailbox(ctx, &mailbox, MailboxKind::Sent, "write")
            .await?;
        self.authorize_outgoing_attachments(ctx, &msg).await?;
        let result = match self
            .post_send_inner(msg, None, Some(&submission), true)
            .await
        {
            Ok(post) => post,
            Err(error) => match load().await? {
                Some(row) => row.result.replay(Some(&submission))?,
                None => return Err(error),
            },
        };
        self.app_receipt(request_id, result).await
    }
}
