//! The Zone's NDM gateway over this node's named store (share design D18/D19):
//! the browser/app upload protocol `/ndm/v1/*` (cyfs-ndn
//! `doc/NDM Protocol/named-data-mgr-zone-protocol.md`) and the trusted-process
//! proxy `/ndm/proxy/v1/*` (`named-data-mgr-proxy-protocol.md`).
//!
//! - `uploads`: tus sessions, owned by the verified caller and kept in filedb.
//! - `forward`: everything else is authorized here and then served by
//!   cyfs-ndn's own handlers.
//!
//! Every request needs a verified session. RBAC decides what a caller may do:
//!
//! | resource            | action | allows                                              |
//! | ------------------- | ------ | --------------------------------------------------- |
//! | `obj://ndm/uploads` | write  | upload chunks, register own objects, existence checks |
//! | `obj://ndm/objects` | read   | read any object or chunk                            |
//! | `obj://ndm/retain`  | write  | pin/unpin under the caller's own owner prefix       |
//! | `obj://ndm/grant`   | write  | granting holdings, nothing else                     |
//! | `obj://ndm/manage`  | write  | delete, GC, fs anchors, edges, pins of any owner, granting holdings |
//!
//! What a caller uploaded or registered stays readable to it (`ndm_holdings`)
//! and is held in the store by a lease for [`HOLD_TTL_SECS`], long enough for
//! the business that uses it (a message, a post, an app package) to take its
//! own retention. A service that produced objects for an authorized requester
//! hands them over with [`grant_holdings`].
//! What a user hands to MessageHub or HomeStation in the share dialog is readable
//! to that user on the pages of the system while the handoff is open.

pub mod forward;
pub mod import;
pub mod uploads;

use crate::auth::Credentials;
use crate::bucket::Session;
use crate::config::AuthMode;
use crate::error::NfsResult;
use crate::fsutil::unix_now;
use crate::state::{AppState, SharedState};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bucket_store::{BucketError, BucketResult};
use named_store::{NamedDataMgr, NamedDataMgrNodeGateway, NamedDataMgrZoneGateway, NdmZoneGatewayConfig, PinScope};
use ndn_lib::ObjId;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

pub const RES_UPLOADS: &str = "obj://ndm/uploads";
pub const RES_OBJECTS: &str = "obj://ndm/objects";
pub const RES_RETAIN: &str = "obj://ndm/retain";
pub const RES_MANAGE: &str = "obj://ndm/manage";
/// Granting holdings only: what a service that authorizes reads by its own context
/// (a message, a post) needs to hand an object to a reader.
pub const RES_GRANT: &str = "obj://ndm/grant";

/// How long an upload or a registration holds what it brought into the store.
pub const HOLD_TTL_SECS: u64 = 24 * 3600;

pub const SCHEMA: &str = include_str!("ndm.sql");

pub struct NdmMgr {
    pub staging: PathBuf,
    gateways: tokio::sync::OnceCell<(Arc<NamedDataMgrZoneGateway>, Arc<NamedDataMgrNodeGateway>)>,
    /// Sessions with a PATCH in flight (tus requires PATCHes to be serial).
    busy: std::sync::Mutex<std::collections::HashSet<String>>,
}

impl NdmMgr {
    pub fn new(staging: PathBuf) -> NfsResult<NdmMgr> {
        std::fs::create_dir_all(&staging)?;
        Ok(NdmMgr { staging, gateways: tokio::sync::OnceCell::new(), busy: Default::default() })
    }

    pub(crate) fn try_busy(&self, session_id: &str) -> bool {
        self.busy.lock().unwrap().insert(session_id.to_string())
    }

    pub(crate) fn done(&self, session_id: &str) {
        self.busy.lock().unwrap().remove(session_id);
    }
}

/// The verified caller of an NDM request.
#[derive(Debug, Clone)]
pub struct Principal {
    pub user: String,
    /// RBAC subject of the token's target (`app:<id>` / `system:<service>`).
    pub app_key: String,
    /// Canonical target (`app:<app>@<owner>` / `system:<service>`).
    pub app: String,
    token: Option<String>,
}

fn holding_key(user: &str, app: &str) -> String {
    format!("{user}|{app}")
}

impl Principal {
    pub fn new(user: String, app_key: String, app: String, token: Option<String>) -> Self {
        Principal { user, app_key, app, token }
    }

    /// Owner of uploads and holdings: the same user through the same app.
    pub fn key(&self) -> String {
        holding_key(&self.user, &self.app)
    }

    /// Pin owners a caller with `obj://ndm/retain` may use.
    pub fn pin_prefix(&self) -> String {
        format!("{}/{}/", self.app_key, self.user)
    }

    fn hold_owner(&self) -> String {
        format!("ndm-hold:{}", self.key())
    }
}

pub fn ndm_error(status: StatusCode, code: &str, message: impl std::fmt::Display) -> Response {
    let message = message.to_string();
    log::warn!("ndm request failed: {} {}: {}", status.as_u16(), code, message);
    let body = serde_json::json!({"error": code, "message": message});
    (status, [(header::CONTENT_TYPE, "application/json; charset=utf-8")], body.to_string()).into_response()
}

/// tus responses carry `Tus-Resumable` even when they fail.
pub fn tus_error(status: StatusCode, code: &str, message: impl std::fmt::Display) -> Response {
    let mut r = ndm_error(status, code, message);
    r.headers_mut().insert("tus-resumable", HeaderValue::from_static(uploads::TUS_VERSION));
    r
}

/// The caller's verified session; an explicit Bearer must be valid, cookies may be stale.
pub async fn principal(state: &AppState, headers: &HeaderMap) -> Result<Principal, Response> {
    let test_key = match &state.config.auth {
        AuthMode::Disabled => {
            return Ok(Principal { user: "local".into(), app_key: "system:local".into(), app: "system:local".into(), token: None })
        }
        AuthMode::TestKey { public_key, .. } => Some(public_key.as_str()),
        AuthMode::Runtime => None,
    };
    let creds = Credentials::from_headers(headers);
    let candidates: Vec<&str> = match creds.bearer() {
        Some(bearer) => vec![bearer],
        None => creds.cookie_tokens().iter().map(String::as_str).collect(),
    };
    for token in candidates {
        if let Ok(claims) = buckyos_api::verify_nfs_session_token(token, test_key).await {
            return Ok(Principal {
                user: claims.subject,
                app_key: claims.authorization_key,
                app: claims.app_id,
                token: Some(token.to_string()),
            });
        }
    }
    Err(ndm_error(StatusCode::UNAUTHORIZED, "unauthenticated", "a valid session token is required"))
}

/// RBAC: the caller's user and its app must both be allowed `action` on `resource`.
pub async fn allowed(state: &AppState, p: &Principal, resource: &str, action: &str) -> bool {
    match &state.config.auth {
        AuthMode::Disabled => true,
        AuthMode::TestKey { .. } => rbac::enforce(&p.user, &p.app_key, resource, action, None).await,
        AuthMode::Runtime => {
            let Ok(runtime) = buckyos_api::get_buckyos_api_runtime() else { return false };
            let mut req = kRPC::RPCRequest::new("ndm.authorize", serde_json::Value::Null);
            req.token = p.token.clone();
            runtime.enforce(&req, action, resource).await.is_ok()
        }
    }
}

pub fn denied(what: &str) -> Response {
    ndm_error(StatusCode::FORBIDDEN, "permission_denied", format!("not allowed to {what}"))
}

pub async fn store(state: &AppState) -> Result<&NamedDataMgr, Response> {
    state
        .share
        .store(&state.config)
        .await
        .map_err(|e| ndm_error(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable", e.message))
}

pub(crate) async fn gateways(state: &AppState) -> Result<&(Arc<NamedDataMgrZoneGateway>, Arc<NamedDataMgrNodeGateway>), Response> {
    let mgr = store(state).await?.clone();
    let cache_dir = state.ndm.staging.join("zone-gateway");
    Ok(state
        .ndm
        .gateways
        .get_or_init(|| async move {
            let mgr = Arc::new(mgr);
            let zone = NamedDataMgrZoneGateway::new(mgr.clone(), NdmZoneGatewayConfig { cache_dir, ..Default::default() });
            // Restricted calls are authorized here before they reach the proxy.
            (Arc::new(zone), Arc::new(NamedDataMgrNodeGateway::with_restricted(mgr)))
        })
        .await)
}

/// The caller brought `obj_id` into the store (an upload, a write or a registration).
pub fn record_holding(state: &AppState, p: &Principal, obj_id: &ObjId, how: &str) {
    let conn = state.db.lock();
    if let Err(e) = conn.execute(
        "INSERT INTO ndm_holdings(principal, obj_id, how, at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(principal, obj_id) DO UPDATE SET at=excluded.at",
        params![p.key(), obj_id.to_string(), how, unix_now()],
    ) {
        log::warn!("record ndm holding of {} failed: {}", obj_id, e);
    }
}

pub fn holds(state: &AppState, p: &Principal, obj_id: &str) -> bool {
    let conn = state.db.lock();
    conn.query_row(
        "SELECT 1 FROM ndm_holdings WHERE principal=?1 AND obj_id=?2",
        params![p.key(), obj_id],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Keeps what a caller just brought in until its business takes over (lease, no cascade).
pub async fn lease(store: &NamedDataMgr, obj_id: &ObjId, owner: &str) {
    if let Err(e) = store.pin(obj_id, owner, PinScope::Lease, Some(std::time::Duration::from_secs(HOLD_TTL_SECS))).await {
        log::warn!("lease {} for {} failed: {}", obj_id, owner, e);
    }
}

pub async fn hold(state: &AppState, store: &NamedDataMgr, p: &Principal, obj_id: &ObjId, how: &str) {
    record_holding(state, p, obj_id, how);
    lease(store, obj_id, &p.hold_owner()).await;
}

pub async fn hold_checked(state: &AppState, store: &NamedDataMgr, p: &Principal, obj_id: &ObjId, how: &str) -> Result<(), Response> {
    store.pin(obj_id, &p.hold_owner(), PinScope::Recursive, Some(std::time::Duration::from_secs(HOLD_TTL_SECS))).await
        .map_err(|e| ndm_error(StatusCode::SERVICE_UNAVAILABLE, "retention_failed", e))?;
    state.db.lock().execute(
        "INSERT INTO ndm_holdings(principal, obj_id, how, at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(principal, obj_id) DO UPDATE SET at=excluded.at",
        params![p.key(), obj_id.to_string(), how, unix_now()],
    ).map_err(|e| ndm_error(StatusCode::SERVICE_UNAVAILABLE, "retention_failed", e))?;
    Ok(())
}

/// `bucket.grant_holdings { user_id, app_id, obj_ids }`: exactly these objects become
/// readable to that user through that app. Nothing below them is covered: a held file
/// is read through the file, its chunks stay out of reach. No lease is taken; the
/// granting service keeps retaining what it produced. Needs `obj://ndm/grant` (or
/// `obj://ndm/manage`, which includes it).
///
/// With `tag` the holding is on loan: [`revoke_holdings`] with the same tag takes it back.
/// What the caller held before, by whatever way, is neither marked nor taken by it.
pub async fn grant_holdings(state: &SharedState, session: &Session, user_id: &str, app_id: &str, obj_ids: &[String], tag: Option<&str>) -> BucketResult<Value> {
    let ids = granting(state, session, user_id, app_id, obj_ids).await?;
    let how = match tag {
        Some(tag) => loan(tag)?,
        None => "granted".to_string(),
    };
    let key = holding_key(user_id, app_id);
    let now = unix_now();
    let mut conn = state.db.lock();
    let tx = conn.transaction()?;
    for id in &ids {
        tx.execute(
            // what was on loan becomes the holder's own with a grant that has no tag
            "INSERT INTO ndm_holdings(principal, obj_id, how, at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(principal, obj_id) DO UPDATE SET at=excluded.at,
               how=CASE WHEN ndm_holdings.how LIKE 'loan:%' THEN excluded.how ELSE ndm_holdings.how END",
            params![key, id, how, now],
        )?;
    }
    tx.commit()?;
    Ok(serde_json::json!({"granted": ids.len()}))
}

/// `bucket.revoke_holdings { user_id, app_id, obj_ids, tag }`: ends the loans made with this
/// `tag`; nothing else the caller may read is touched. The rights of [`grant_holdings`].
pub async fn revoke_holdings(state: &SharedState, session: &Session, user_id: &str, app_id: &str, obj_ids: &[String], tag: &str) -> BucketResult<Value> {
    let ids = granting(state, session, user_id, app_id, obj_ids).await?;
    let (key, how) = (holding_key(user_id, app_id), loan(tag)?);
    let mut conn = state.db.lock();
    let tx = conn.transaction()?;
    let mut revoked = 0;
    for id in &ids {
        revoked += tx.execute("DELETE FROM ndm_holdings WHERE principal=?1 AND obj_id=?2 AND how=?3", params![key, id, how])?;
    }
    tx.commit()?;
    Ok(serde_json::json!({"revoked": revoked}))
}

fn loan(tag: &str) -> BucketResult<String> {
    let plain = !tag.is_empty() && tag.len() <= 64 && tag.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/' | b'.'));
    plain.then(|| format!("loan:{tag}")).ok_or_else(|| BucketError::InvalidArgument("tag: 1…64 letters, digits, - _ / .".into()))
}

/// The right to grant holdings, and the objects of the call.
async fn granting(state: &SharedState, session: &Session, user_id: &str, app_id: &str, obj_ids: &[String]) -> BucketResult<Vec<String>> {
    if crate::ndn::public::require(state, session, RES_GRANT).await.is_err() {
        crate::ndn::public::require(state, session, RES_MANAGE).await?;
    }
    if user_id.is_empty() || app_id.is_empty() {
        return Err(BucketError::InvalidArgument("user_id and app_id are required".into()));
    }
    obj_ids
        .iter()
        .map(|id| ObjId::new(id).map(|o| o.to_string()).map_err(|e| BucketError::InvalidArgument(format!("obj_ids: {e}"))))
        .collect()
}

/// Read access to one object or chunk: the caller's own holding, the general read right, or
/// an open handoff.
pub async fn may_read(state: &AppState, p: &Principal, obj_id: &str) -> bool {
    holds(state, p, obj_id) || allowed(state, p, RES_OBJECTS, "read").await || handed_over(state, p, obj_id)
}

/// The user handed this object to MessageHub or HomeStation (`share.app.handoff`) and the handoff is
/// still open. The holding is the sharing App's, or nobody's for a file of the Zone; the targets are
/// pages of the system, with a session of the same user.
fn handed_over(state: &AppState, p: &Principal, obj_id: &str) -> bool {
    p.app.starts_with("system:")
        && state.db.share_handed_over(&p.user, obj_id).unwrap_or_else(|e| {
            log::warn!("look up the handoff of {obj_id} failed: {}", e.message);
            false
        })
}

/// Once a minute: expire idle upload sessions and drop finished ones whose hold ran out.
pub async fn sweeper_loop(state: crate::state::SharedState) {
    uploads::remove_orphan_parts(&state);
    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        uploads::sweep(&state).await;
    }
}
