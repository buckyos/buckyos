//! aiworkspace service: kRPC method dispatch plus the asset and publication routes
//! (design doc §5). All store work is synchronous and runs on the blocking pool;
//! each Workspace has exactly one writer behind its mutex. Uploads and downloads go
//! through the zone's NDM and application object buckets (Durable Data Schema §3).

pub mod auth;
mod availability;
pub mod buckets;
pub mod contacts;
pub mod control;
pub mod crop;
pub mod directory;
pub mod ext;
mod joined;
mod map_link;
pub mod media;
pub mod mixer;
pub mod methods;
pub mod notices;
pub mod obj_provider;
pub mod pages;
pub mod presence;
mod photos;
pub mod print;
pub mod recurrence;
pub mod session;
mod share;
pub mod show;
pub mod source;
pub mod stream;
pub mod wish;
pub mod worklog;

use aiworkspace_core::{Code, Deny, WsError, WsResult};
use aiworkspace_store::entries::{parse_entry_methods, split_entry_id, EntryState, ENTRY_DID_LOGIN, ENTRY_GUEST, ENTRY_PASSWORD, ENTRY_SELF_REGISTER};
use aiworkspace_store::service::require_may_own;
use aiworkspace_store::workspace::{CommitOpts, Workspace, CONTACT_PREFIX};
use aiworkspace_store::{Caller, CallerClass, Service};
use auth::{AuthError, Authenticator};
use buckyos_api::{AccessDenial, AuthMethod, DenyReason, EntryDescription, EntryMethods, EntryResource, SsoSettings, ACCESS_DENIED_ERROR_CODE};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
pub use methods::METHODS;

pub const HTTP_PATH: &str = "/kapi/aiworkspace";

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_commit_bytes: usize,
    pub max_wait_ms: u64,
    pub max_asset_bytes: u64,
    /// Audio and video assets (played by Range, 控件机制 TODO Q16).
    pub max_media_bytes: u64,
    pub max_package_bytes: u64,
    /// Logical bytes one Workspace may occupy (D19); `None` = no quota.
    pub workspace_quota_bytes: Option<u64>,
    /// Retention of history-only resources (D06), in milliseconds.
    pub history_retention_ms: i64,
    /// Bytes a Workspace's Sources may fetch (D24); `None` = unlimited.
    pub traffic_quota_bytes: Option<u64>,
    /// The Workspace's own origin (D21): `https://aiws-{workspace_id}.<zonehost>`; `None` = links are paths only.
    pub public_base: Option<String>,
    /// The Desktop build this service serves the AI Workspace page from on a Workspace's own host (T4-8, `pages`);
    /// `None` = the page is not available here.
    pub web_dir: Option<std::path::PathBuf>,
    /// URL Sources may fetch loopback and private addresses (权限需求 R38 forbids it; standalone tests only).
    pub fetch_private: bool,
    /// The folder holding the Zone's `home/<user>/…` (B3-1, Zone sources): `$BUCKYOS_ROOT/data` on a node; `None` = Zone
    /// files are not readable here.
    pub zone_root: Option<std::path::PathBuf>,
    /// Where the Zone's Agents serve kRPC, `<agent_gateway>/<agent_id>` (余下任务 §8.2: a source's sync task runs on its
    /// Agent): the node gateway's `/kapi` on a node; `None` = no Agent is reachable here.
    pub agent_gateway: Option<String>,
    /// The `.pikg` files the product preinstalls into every user's library (M14): on a node the AI Workspace packages
    /// shipped with the buckyos-agent commands (`$BUCKYOS_ROOT/libexec/buckyos-agent/aiws-packages/`).
    pub preinstalled_dir: Option<std::path::PathBuf>,
}

impl Default for Limits {
    fn default() -> Self {
        let settings = buckyos_api::AiWorkspaceSettings::default();
        Limits { max_commit_bytes: settings.max_commit_bytes as usize, max_wait_ms: settings.max_wait_ms,
                 max_asset_bytes: settings.max_asset_bytes, max_media_bytes: settings.max_media_bytes, max_package_bytes: 2 << 30,
                 workspace_quota_bytes: None, history_retention_ms: aiworkspace_store::workspace::HISTORY_RETENTION_MS, traffic_quota_bytes: None, public_base: None, web_dir: None,
                 fetch_private: false, zone_root: None, agent_gateway: None, preinstalled_dir: None }
    }
}

/// A head or lock change of one Workspace: the payload of the wake-up hint.
#[derive(Debug, Clone)]
pub enum Wake {
    Head { workspace_id: String, epoch: String, head_seq: u64 },
    Locks { workspace_id: String, counter: u64 },
    Acl { workspace_id: String, acl_rev: u64 },
}

pub struct AppState {
    pub svc: Service,
    pub auth: Arc<dyn Authenticator>,
    pub contacts: Arc<dyn contacts::ContactsClient>,
    pub limits: Limits,
    pub wish: Arc<wish::WishRuntime>,
    /// Non-public shows (third phase §11.3): in memory, ended by a restart.
    pub shows: show::Shows,
    heads: Arc<Mutex<HashMap<String, watch::Sender<u64>>>>,
    /// Each open Workspace's permission revision (权限需求 R4): `doc.wait_changes` returns when it moves.
    acls: Arc<Mutex<HashMap<String, watch::Sender<u64>>>>,
    /// The NDM gateway (nfs-server origin) that judges whether a caller may read an object it asks to import.
    pub ndm_gateway: std::sync::OnceLock<String>,
    /// Each user's control library (扩展控件 P0, A5): `library.sqlite` in the data folder, files in the `library` buckets.
    pub library: aiworkspace_store::library::Library,
    /// The rooms of running presentation sessions (第四期规划 §5.1): connections, presence, the timeline's fan-out.
    pub rooms: session::Rooms,
    /// The voice of the sessions (§7.3.1).
    pub media: media::Media,
    /// Short-lived media addresses (§7.3.2).
    pub streams: stream::Streams,
    /// Who has each Workspace open (UI 框架 PRD K2), in memory.
    pub presence: presence::Presence,
    /// System Notify (`notices`).
    pub notifier: Arc<dyn notices::Notifier>,
    pub reminders: notices::Reminders,
    /// Uploads under way through the directory control, and the file facts it read (目录控件 TODO §3.2), in memory.
    pub directory: directory::DirState,
    cross_zone: tokio::sync::OnceCell<buckyos_api::CrossZoneClient>,
}

impl AppState {
    /// `wake` receives hints for an external event channel (kevent in system mode).
    pub fn new(mut svc: Service, auth: Arc<dyn Authenticator>, limits: Limits, wake: Option<tokio::sync::mpsc::UnboundedSender<Wake>>, wish: wish::WishConfig) -> Arc<AppState> {
        svc.quota = limits.workspace_quota_bytes;
        svc.history_retention_ms = limits.history_retention_ms;
        svc.traffic_quota = limits.traffic_quota_bytes;
        let heads: Arc<Mutex<HashMap<String, watch::Sender<u64>>>> = Arc::default();
        let acls: Arc<Mutex<HashMap<String, watch::Sender<u64>>>> = Arc::default();
        let hook_heads = heads.clone();
        let hook_acls = acls.clone();
        svc.on_open = Some(Box::new(move |ws: &mut Workspace| {
            let tx = hook_heads
                .lock()
                .unwrap()
                .entry(ws.workspace_id.clone())
                .or_insert_with(|| watch::Sender::new(ws.head_seq))
                .clone();
            tx.send_replace(ws.head_seq);
            let (id, epoch, wake_head) = (ws.workspace_id.clone(), ws.epoch.clone(), wake.clone());
            // called only after the commit is durable and published in memory
            ws.on_commit = Some(Box::new(move |seq| {
                tx.send_replace(seq);
                if let Some(w) = &wake_head {
                    let _ = w.send(Wake::Head { workspace_id: id.clone(), epoch: epoch.clone(), head_seq: seq });
                }
            }));
            let (id, wake_locks) = (ws.workspace_id.clone(), wake.clone());
            let counter = std::sync::atomic::AtomicU64::new(0);
            ws.on_lock_change = Some(Box::new(move || {
                if let Some(w) = &wake_locks {
                    let n = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    let _ = w.send(Wake::Locks { workspace_id: id.clone(), counter: n });
                }
            }));
            let acl_tx = hook_acls.lock().unwrap().entry(ws.workspace_id.clone()).or_insert_with(|| watch::Sender::new(ws.acl_rev())).clone();
            acl_tx.send_replace(ws.acl_rev());
            let (id, wake_acl) = (ws.workspace_id.clone(), wake.clone());
            ws.on_acl_change = Some(Box::new(move |rev| {
                acl_tx.send_replace(rev);
                if let Some(w) = &wake_acl {
                    let _ = w.send(Wake::Acl { workspace_id: id.clone(), acl_rev: rev });
                }
            }));
        }));
        let library = aiworkspace_store::library::Library::open(&svc.data_dir.join("library.sqlite"), svc.objects.clone(), svc.clock.clone()).expect("the control library database opens");
        Arc::new(AppState { svc, auth, contacts: Arc::new(contacts::RuntimeContacts), limits, wish: wish::WishRuntime::new(wish), shows: show::Shows::default(), heads, acls, ndm_gateway: std::sync::OnceLock::new(), library,
                            rooms: session::Rooms::default(), media: media::Media::default(), streams: stream::Streams::default(),
                            presence: presence::Presence::default(),
                            cross_zone: tokio::sync::OnceCell::new(),
                            notifier: Arc::new(notices::RuntimeNotifier), reminders: notices::Reminders::default(), directory: directory::DirState::default() })
    }

    pub fn with_ws<T>(&self, id: &str, f: impl FnOnce(&mut Workspace) -> WsResult<T>) -> WsResult<T> {
        let handle = self.svc.workspace(id)?;
        let mut guard = match handle.lock() {
            Ok(g) => g,
            Err(_) => {
                // a panic left this writer in an unknown state: discard it and rebuild from the database
                self.svc.close(id);
                return Err(WsError::new(Code::WriterBusy, "workspace writer was reset; retry"));
            }
        };
        if !self.svc.is_current_workspace(id, &handle) {
            return Err(WsError::new(Code::WriterBusy, "workspace writer was replaced; retry"));
        }
        let started = std::time::Instant::now();
        let result = f(&mut guard);
        drop(guard);
        // every other call on this Workspace waited for this one
        let held = started.elapsed();
        if held >= LONG_HOLD {
            log::warn!("workspace {id} held for {} ms", held.as_millis());
        }
        result
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let weak = Arc::downgrade(&state);
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(std::time::Duration::from_secs(60));
        let mut ticks: u64 = 0;
        loop {
            timer.tick().await;
            let Some(state) = weak.upgrade() else { break };
            ticks += 1;
            // a stage left by an executor that went away (余下任务 D2)
            let st = state.clone();
            let _ = tokio::task::spawn_blocking(move || wish::release_lapsed(&st)).await;
            wish::macros::tick(&state).await;
            if ticks % 5 == 1 {
                // Sources on a schedule (D24)
                let st = state.clone();
                let _ = tokio::task::spawn_blocking(move || source::tick(&st)).await;
            }
            if ticks % 60 == 0 {
                // what nothing retains any more is unbound hourly (D06)
                let st = state.clone();
                let _ = tokio::task::spawn_blocking(move || match st.svc.sweep() {
                    Ok(r) => log::info!("sweep: {r}"),
                    Err(e) => log::warn!("sweep failed: {e}"),
                })
                .await;
            }
        }
    });
    tokio::spawn(notices::run(Arc::downgrade(&state)));
    let krpc_limit = state.limits.max_commit_bytes + 64 * 1024;
    let zone_did = buckyos_api::get_buckyos_api_runtime()
        .map(|runtime| runtime.zone_id.clone())
        .unwrap_or_else(|_| name_lib::DID::new("web", "localhost"));
    let objects = Arc::new(obj_provider::provider(state.clone(), zone_did));
    let objects_root = objects.clone();
    Router::new()
        .route(&obj_provider::obj_path(), any(move |req| obj_provider::serve(objects_root.clone(), req)))
        .route(&format!("{}/{{*rest}}", obj_provider::obj_path()), any(move |req| obj_provider::serve(objects.clone(), req)))
        .route(HTTP_PATH, post(krpc))
        .route(&format!("{HTTP_PATH}/"), post(krpc))
        .layer(DefaultBodyLimit::max(krpc_limit))
        .route(&format!("{HTTP_PATH}/asset/{{workspace_id}}/{{object_id}}"), get(asset))
        // the directory control (目录控件 TODO §3.2–§3.5): uploads, stills and files of a mounted folder through the Workspace
        .route(&format!("{HTTP_PATH}/upload/{{ticket}}/{{*rest}}"), any(directory::upload_route))
        .route(&format!("{HTTP_PATH}/repr/{{workspace_id}}/{{object_id}}"), get(directory::repr_route))
        .route(&format!("{HTTP_PATH}/mount/{{workspace_id}}/{{entity_id}}/{{*name}}"), get(directory::mount_route))
        // presentation sessions (第四期规划): the channel and media by Range
        .route(&format!("{HTTP_PATH}/session/ws"), get(session::ws_route))
        .route(&format!("{HTTP_PATH}/stream/{{token}}"), get(stream::serve))
        .route(&format!("{HTTP_PATH}/schemas/richtext.basic.v1.json"), get(schema))
        .route(&format!("{HTTP_PATH}/healthz"), get(|| async { "ok" }))
        // publications (D26): by path on the service, and on the Workspace's own host (D21)
        .route(&format!("{HTTP_PATH}/pub/{{workspace_id}}/{{name}}"), get(source::pub_get))
        .route(&format!("{HTTP_PATH}/pub/{{workspace_id}}/{{name}}/referrers"), post(source::pub_referrer))
        // everything else on a Workspace's own host (D21, T4-8): the AI Workspace page, its files, publications
        .fallback(get(pages::any))
        .with_state(state)
}

async fn schema() -> Response {
    ([(header::CONTENT_TYPE, "application/json")], aiworkspace_core::richtext::SCHEMA_JSON).into_response()
}

// ---- kRPC ----

fn rpc_error(seq: u64, message: &str) -> Response {
    // the kRPC error channel is a single string and always HTTP 200
    Json(json!({ "error": message, "sys": [seq] })).into_response()
}

/// A session this service refuses (D-4): the kRPC failure with `code: access_denied` and the denial as `data`.
fn rpc_denial(seq: u64, denial: &AccessDenial) -> Response {
    Json(json!({ "error": format!("access denied: {}", denial.reason.as_str()), "code": ACCESS_DENIED_ERROR_CODE, "data": denial, "sys": [seq] }))
        .into_response()
}

fn deny_reason(d: Deny) -> DenyReason {
    match d {
        Deny::SessionKindNotAllowed => DenyReason::SessionKindNotAllowed,
        Deny::ResourceGrantMissing => DenyReason::ResourceGrantMissing,
        Deny::EntryUnavailable => DenyReason::EntryUnavailable,
        Deny::ZoneMethodDisabled => DenyReason::ZoneMethodDisabled,
        Deny::AuthorizationUnavailable => DenyReason::AuthorizationUnavailable,
    }
}

fn class_name(caller: &Caller) -> &'static str {
    match caller.class {
        CallerClass::Account { restricted: false, .. } => "account",
        CallerClass::Account { restricted: true, .. } => "limited",
        CallerClass::External { .. } => "external",
        CallerClass::Guest => "guest",
        CallerClass::Service => "service",
    }
}

/// Give a business failure (`{ code, ..., denial?: { reason } }`) its D-4 form: `denial` becomes the full
/// `AccessDenial` (reason, who adjusts it, where). NOT_FOUND and PERMISSION_DENIED without a reason of their own are
/// `resource_grant_missing`; for a restricted caller their detail and extras are dropped, so a missing Workspace and
/// one not shared with it give the same answer (PERMISSION_DENIED only arises where it already holds a grant).
fn decorate_error(error: &mut Value, caller: Option<&Caller>, method: &str) {
    let code = error["code"].as_str().and_then(|c| Code::ALL.iter().copied().find(|x| x.as_str() == c));
    let explicit = error["denial"]["reason"].as_str().and_then(Deny::parse);
    let reason = match (explicit, code) {
        (Some(d), _) => d,
        (None, Some(Code::NotFound | Code::PermissionDenied)) if error.get("sub_code").is_none() => Deny::ResourceGrantMissing,
        _ => return,
    };
    let denial = AccessDenial::new(deny_reason(reason)).at("aiworkspace", method);
    if let Some(c) = caller {
        log::info!("denied {method} to {} ({}): {}", c.principal, class_name(c), denial.reason.as_str());
    }
    error["denial"] = serde_json::to_value(&denial).unwrap_or(Value::Null);
    if reason == Deny::ResourceGrantMissing && caller.is_some_and(Caller::is_restricted) {
        if let Some(o) = error.as_object_mut() {
            o.remove("data");
            o.remove("path");
            o.insert("detail".into(), json!("not found, or not shared with you"));
        }
    }
}

/// The failures a result carries inside (`error` of `{ ok: false }` / a rejected commit, `results[].error`).
fn decorate_result(v: &mut Value, caller: Option<&Caller>, method: &str) {
    if v.get("error").is_some_and(Value::is_object) {
        decorate_error(&mut v["error"], caller, method);
    }
    if let Some(items) = v.get_mut("results").and_then(Value::as_array_mut) {
        for item in items {
            if item.get("error").is_some_and(Value::is_object) {
                decorate_error(&mut item["error"], caller, method);
            }
        }
    }
}

fn failure_json(e: &WsError, caller: Option<&Caller>, method: &str) -> Value {
    let mut v = e.to_json();
    decorate_error(&mut v, caller, method);
    v
}

/// Settle the `group:` / `contact:` memberships the request can depend on, before any Workspace is locked: those
/// of the Workspace named in `params` (every Workspace for `ws.list`).
pub(crate) async fn prepare_caller(state: &Arc<AppState>, caller: &mut Caller, method: &str, workspace_id: Option<&str>) {
    let person = matches!(caller.class, CallerClass::Account { .. } | CallerClass::External { .. });
    if !person && caller.acting_for.is_none() {
        return;
    }
    let st = state.clone();
    let id = workspace_id.map(str::to_string);
    let list = method == "ws.list" || method == "session.list_open";
    let subjects = blocking(move || match (list, id) {
        (true, _) => st.svc.dynamic_subjects(),
        (false, Some(id)) => st.with_ws(&id, |ws| ws.dynamic_subjects()),
        (false, None) => Ok(Vec::new()),
    })
    .await
    .unwrap_or_default();
    if !subjects.is_empty() {
        if person {
            state.auth.resolve_subjects(caller, &subjects).await;
        }
        // an Agent judged as its owner holds the owner's memberships (权限需求 R16)
        if let Some(owner) = caller.acting_for.as_deref_mut() {
            state.auth.resolve_subjects(owner, &subjects).await;
        }
    }
}

/// `acl.query` about someone else (`principal`): that caller as the service knows it, its memberships settled.
fn other_principal(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Option<Caller>> {
    let Some(principal) = p.get("principal").and_then(Value::as_str).filter(|x| *x != caller.principal) else {
        // `subject` naming a single caller asks about that caller too
        return match p.get("subject").and_then(Value::as_str).filter(|x| *x != caller.principal && !x.starts_with('@')) {
            Some(x) => other_principal(state, &json!({ "principal": x, "workspace_id": p["workspace_id"] }), caller),
            None => Ok(None),
        };
    };
    let ws = s(p, "workspace_id")?.to_string();
    let handle = tokio::runtime::Handle::current();
    let mut other = handle.block_on(state.auth.caller_for(principal));
    let subjects = state.with_ws(&ws, |w| w.dynamic_subjects()).unwrap_or_default();
    if !subjects.is_empty() {
        if matches!(other.class, CallerClass::Account { .. } | CallerClass::External { .. }) {
            handle.block_on(state.auth.resolve_subjects(&mut other, &subjects));
        }
        if let Some(owner) = other.acting_for.as_deref_mut() {
            handle.block_on(state.auth.resolve_subjects(owner, &subjects));
        }
    }
    Ok(Some(other))
}

/// A call on a Workspace that keeps the others waiting this long is logged, and so is an RPC that takes this long.
const LONG_HOLD: std::time::Duration = std::time::Duration::from_millis(300);
const SLOW_RPC: std::time::Duration = std::time::Duration::from_millis(1000);
/// Long polls: slow by design.
const LONG_POLLS: &[&str] = &["doc.wait_changes", "session.watch", "show.watch"];

pub(crate) async fn krpc(State(state): State<Arc<AppState>>, body: bytes::Bytes) -> Response {
    let req: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return rpc_error(0, &format!("invalid request: {e}")),
    };
    let seq = req["sys"][0].as_u64().unwrap_or(0);
    let Some(method) = req["method"].as_str().map(str::to_string) else { return rpc_error(seq, "method required") };
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    let (started, about) = (std::time::Instant::now(), workspace_of(&params));
    // public: the entry page describes a link before anyone signs in
    if method == "share.callback" {
        return match share::callback(&state,&params).await {
            Ok(result) => Json(json!({"result": result, "sys":[seq]})).into_response(),
            Err(e) => Json(json!({"result":{"ok":false,"error":failure_json(&e,None,&method)},"sys":[seq]})).into_response(),
        };
    }
    if method == "entry.describe" {
        return match describe_entry(&state, &params).await {
            Ok(v) => Json(json!({ "result": v, "sys": [seq] })).into_response(),
            Err(e) => Json(json!({ "result": { "ok": false, "error": failure_json(&e, None, &method) }, "sys": [seq] })).into_response(),
        };
    }
    // a prompter link carries the show's token instead of a session (third phase §11.1)
    let prompter = if method.starts_with("show.") { show::prompter_token(&params) } else { None };
    // a session's links (第四期规划 Q14): `params.link` on session methods; a display or prompter link may also stand in
    // for the session token, reading the run Workspace under its own subject
    let mut link = if method.starts_with("session.") { session::link_of(&state, &params) } else { None };
    let token = req["sys"][1].as_str().filter(|t| !t.trim().is_empty());
    let link_session = match token.and_then(|t| session::link_caller(&state, t)) {
        Some((c, invite)) => {
            link = link.or(Some(invite));
            Some(c)
        }
        None => None,
    };
    let mut caller = match (prompter.is_some(), token) {
        (true, _) => None,
        (false, _) if link_session.is_some() => link_session,
        (false, None) if link.as_ref().is_some_and(|l| l.kind != "at") => Some(Caller::link(&link.as_ref().unwrap().invite_id)),
        (false, None) => return rpc_error(seq, "session token required"),
        (false, Some(token)) if token.starts_with("rt_") => {
            // a run token (M3): the run's execution identity, for that run only
            let ws_id = params.get("workspace_id").and_then(Value::as_str).map(str::to_string);
            match run_token_caller(&state, ws_id.as_deref(), token, &method).await {
                Ok(c) => Some(c),
                // an executor learns that its attempt is over as a business failure, like any other refusal of its run
                Err(TokenRefusal::Revoked(e)) => return Json(json!({ "result": { "ok": false, "error": e.to_json() }, "sys": [seq] })).into_response(),
                Err(TokenRefusal::Invalid(e)) => return rpc_error(seq, &e),
            }
        }
        (false, Some(token)) => match Caller::guest(token) {
            // a link's visitor: a guest token instead of a session (reaches `public` grants and guest entries only)
            Some(guest) => Some(guest),
            None => match if method == "ws.list" && params["memberships_only"] == true {
                joined::authenticate(&state, token).await
            } else {
                state.auth.authenticate(token).await
            } {
                Ok(c) => Some(c),
                Err(AuthError::Invalid(e)) => return rpc_error(seq, &e),
                Err(AuthError::Denied(d)) => {
                    log::info!("refused {method}: {}", d.reason.as_str());
                    return rpc_denial(seq, &d.at("aiworkspace", method.clone()));
                }
            },
        },
    };
    if let Some(c) = caller.as_mut() {
        // the Workspace the request is about: named, or the one an entry id names, or a session's courseware (whose
        // readers may open it, K7)
        let courseware = if method.starts_with("session.") && params.get("workspace_id").is_none() {
            params.get("session_id").and_then(Value::as_str).and_then(|sid| state.svc.sessions.get(sid).ok().flatten()).map(|s| s.source_workspace_id)
        } else {
            None
        };
        let workspace_id = params
            .get("workspace_id")
            .and_then(Value::as_str)
            .or_else(|| params.get("entry_id").and_then(Value::as_str).and_then(split_entry_id).map(|(ws, _)| ws))
            .or(courseware.as_deref());
        if method != "ws.list" || params["joined_zones"] != true {
            prepare_caller(&state, c, &method, workspace_id).await;
        }
        if matches!(method.as_str(), "ws.get_info" | "doc.undo" | "doc.redo")
            || (method == "asset.stream_url" && params.get("postcard").is_some())
            || (matches!(method.as_str(), "doc.commit" | "doc.prepare") &&
            (params.get("staged").is_some() || params["operations"].as_array().is_some_and(|ops| ops.iter().any(|op| op["op"] == "table.put_footprint")))) {
            let _ = state.auth.load_did(c).await;
        }
    }
    // naming a contact group as a member is for its owner: the store compares the group's owner with the caller's DID
    let mut ready: WsResult<()> = Ok(());
    let adds_contact = params.get("add").and_then(Value::as_array).is_some_and(|a| a.iter().any(|m| m.as_str().is_some_and(|s| s.starts_with(CONTACT_PREFIX))));
    if method == "acl.members" && adds_contact {
        if let Some(c) = caller.as_mut() {
            ready = state.auth.load_did(c).await.map_err(|_| {
                WsError::refused(Code::PermissionDenied, Deny::AuthorizationUnavailable, "the caller's DID could not be read; retry later")
            });
        }
    }
    // the method table's generic checks (权限需求 R21) come before any handler
    if ready.is_ok() && prompter.is_none() {
        if let Some(c) = caller.clone() {
            let (st, m, p) = (state.clone(), method.clone(), params.clone());
            ready = blocking(move || precheck(&st, &m, &p, &c)).await;
        }
    }
    let result = if let Err(e) = ready {
        Err(e)
    } else if let Some(token) = prompter {
        show::handle(&state, &method, &params, show::Auth::Token(token)).await
    } else if method.starts_with("show.") {
        show::handle(&state, &method, &params, show::Auth::Session(caller.clone().expect("authenticated above"))).await
    } else if method.starts_with("session.") || matches!(method.as_str(), "asset.stream_url" | "asset.grant_preview" | "asset.grant_use" | "asset.release_use") {
        session::handle(&state, &method, &params, caller.clone().expect("authenticated above"), link).await
    } else if method == "proc.tool" {
        let ws = params.get("workspace_id").and_then(Value::as_str).map(str::to_string);
        match ws {
            Some(ws) => wish::exec::tool(&state, caller.as_ref().expect("authenticated above"), &ws, &params).await,
            None => Err(WsError::invalid_op("workspace_id required")),
        }
    } else if method.starts_with("macro.") {
        wish::macros::handle(&state, &method, &params, caller.as_ref().expect("authenticated above")).await
    } else if method == "proc.resume" || method == "proc.retry_write" {
        let c = caller.as_ref().expect("authenticated above");
        match (params.get("workspace_id").and_then(Value::as_str), params.get("run_id").and_then(Value::as_str)) {
            (Some(ws), Some(run)) if method == "proc.resume" => wish::macros::resume(&state, c, ws, run).await,
            (Some(ws), Some(run)) => wish::macros::retry_write(&state, c, ws, run, params["overwrite"] == true).await,
            _ => Err(WsError::invalid_op("workspace_id and run_id required")),
        }
    } else if method == "doc.wait_changes" {
        wait_changes(&state, &params, caller.as_ref().expect("authenticated above")).await
    } else if method == "ws.list" && params["joined_zones"] == true {
        joined::list(&state, caller.as_ref().expect("authenticated above")).await
    } else if method == "ws.list" && (params["avatars"] == true || params["memberships_only"] == true) {
        joined::home_cards(&state, caller.as_ref().expect("authenticated above"), params["memberships_only"] == true).await
    } else if method == "ws.issue_share" {
        share::issue(&state,&params,caller.as_ref().expect("authenticated above")).await
    } else if method == "share.member_invite" {
        share::member_invite(&state, &params, caller.as_ref().expect("authenticated above")).await
    } else if method == "ws.join_entry" {
        join_entry(&state, &params, caller.as_ref().expect("authenticated above")).await
    } else if matches!(method.as_str(), "asset.begin_upload" | "asset.finish_upload" | "asset.rate" | "dir.query" | "dir.list" | "dir.mount_remove" | "dir.mount_move" | "dir.mount_mkdir" | "dir.mount_put") {
        let c = caller.as_ref().expect("authenticated above");
        match method.as_str() {
            "asset.begin_upload" => directory::begin_upload(&state, &params, c).await,
            "asset.finish_upload" => directory::finish_upload(&state, &params, c).await,
            "asset.rate" => directory::rate(&state, &params, c).await,
            "dir.query" => photos::query(&state, &params, c).await,
            "dir.list" => directory::list(&state, &params, c).await,
            "dir.mount_remove" => directory::mount_remove(&state, &params, c).await,
            "dir.mount_move" => directory::mount_move(&state, &params, c).await,
            "dir.mount_mkdir" => directory::mount_mkdir(&state, &params, c).await,
            _ => directory::mount_put(&state, &params, c).await,
        }
    } else if method == "asset.import_object" {
        import_asset_object(&state, &params, caller.as_ref().expect("authenticated above"), req["sys"][1].as_str().unwrap_or_default()).await
    } else if method == "ext.build" {
        ext::build(&state, &params, caller.as_ref().expect("authenticated above"), req["sys"][1].as_str().unwrap_or_default()).await
    } else if method == "ext.install" {
        ext::install(&state, &params, caller.as_ref().expect("authenticated above"), req["sys"][1].as_str().unwrap_or_default()).await
    } else if method == "ext.uninstall" {
        ext::uninstall(&state, &params, caller.as_ref().expect("authenticated above")).await
    } else if matches!(method.as_str(), "availability.describe"|"availability.free_busy") {
        availability::handle(&state,&method,&params,token.unwrap_or_default()).await
    } else if method == "source.bind_contacts" {
        source::bind_contacts(&state, caller.as_ref().expect("authenticated above"), &params).await
    } else if method == "map.resolve_link" {
        map_link::handle(&state, &params, caller.as_ref().expect("authenticated above")).await
    } else if method == "ws.import" {
        import_package(&state, &params, caller.as_ref().expect("authenticated above"), req["sys"][1].as_str().unwrap_or_default()).await
    } else if method == "print.package" {
        print::package(&state, &params, caller.as_ref().expect("authenticated above")).await
    } else {
        let c = caller.clone().expect("authenticated above");
        let st = state.clone();
        let m = method.clone();
        let session = req["sys"][1].as_str().unwrap_or_default().to_string();
        match tokio::task::spawn_blocking(move || dispatch(&st, &m, &params, &c, &session)).await {
            Ok(r) => r,
            Err(e) => Err(WsError::io(format!("handler panicked: {e}"))),
        }
    };
    let took = started.elapsed();
    if took >= SLOW_RPC && !LONG_POLLS.contains(&method.as_str()) {
        log::warn!("slow {method} {}: {} ms", about.as_deref().unwrap_or("-"), took.as_millis());
    }
    match result {
        Ok(mut v) => {
            decorate_result(&mut v, caller.as_ref(), &method);
            Json(json!({ "result": v, "sys": [seq] })).into_response()
        }
        Err(e) if e.detail == UNKNOWN_METHOD => rpc_error(seq, &format!("unknown method {method}")),
        // the entry page (a sign-in flow, not the app) reads the shared kRPC wire: a refusal is `access_denied`
        Err(e) if method == "ws.join_entry" => {
            let error = failure_json(&e, caller.as_ref(), &method);
            match serde_json::from_value::<AccessDenial>(error["denial"].clone()) {
                Ok(denial) => rpc_denial(seq, &denial),
                Err(_) => rpc_error(seq, &e.to_string()),
            }
        }
        // business failures are results, not kRPC errors: clients branch on `error.code` (and `error.denial.reason`)
        Err(e) => Json(json!({ "result": { "ok": false, "error": failure_json(&e, caller.as_ref(), &method) }, "sys": [seq] })).into_response(),
    }
}

pub(crate) const UNKNOWN_METHOD: &str = "\u{0}unknown-method";

fn s<'a>(p: &'a Value, key: &str) -> WsResult<&'a str> {
    p.get(key).and_then(Value::as_str).ok_or_else(|| WsError::invalid_op(format!("{key} required")))
}

fn strings(p: &Value, key: &str) -> WsResult<Vec<String>> {
    p.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .ok_or_else(|| WsError::invalid_op(format!("{key} must be an array of strings")))
}

fn okv(mut v: Value) -> Value {
    if v.get("ok").is_none() && v.get("status").is_none() {
        v["ok"] = json!(true);
    }
    v
}

/// The Workspace a request is about: named, or the one an entry id names.
fn workspace_of(p: &Value) -> Option<String> {
    p.get("workspace_id").and_then(Value::as_str).or_else(|| p.get("entry_id").and_then(Value::as_str).and_then(split_entry_id).map(|(ws, _)| ws)).map(str::to_string)
}

/// The generic checks of a method's row in [`METHODS`]: who may own, the owner, membership, a capability on the
/// Workspace or on the entity a parameter names. A read's per-entity filtering stays with its handler (an unreadable
/// entity is NOT_FOUND there, not refused here).
fn precheck(state: &Arc<AppState>, method: &str, p: &Value, caller: &Caller) -> WsResult<()> {
    use aiworkspace_core::access::Cap;
    use methods::Check;
    let Some(spec) = methods::spec(method) else { return Ok(()) };
    for check in spec.checks {
        match check {
            Check::MayOwn => require_may_own(caller)?,
            Check::Owner | Check::Member | Check::Ws(_) | Check::Entity(..) => {
                let Some(ws_id) = workspace_of(p) else { continue };
                if matches!(check, Check::Entity(Cap::Read, _)) {
                    continue;
                }
                state.with_ws(&ws_id, |ws| match check {
                    Check::Owner => ws.require_owner(caller).map(|_| ()),
                    Check::Member => ws.require_ws_any(caller).map(|_| ()),
                    Check::Ws(cap) => ws.require_ws(caller, *cap).map(|_| ()),
                    Check::Entity(cap, param) => {
                        let access = ws.require_ws_any(caller)?;
                        let Some(target) = p.get(*param).and_then(Value::as_str) else { return Ok(()) };
                        let scope = ws.resolve_resource(&access, target)?;
                        ws.require_on(caller, (!scope.is_empty()).then_some(scope.as_str()), *cap).map(|_| ())
                    }
                    _ => Ok(()),
                })?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Synchronous method dispatch. Every method authorizes against the grants of
/// the trusted `caller`.
/// `session`: the caller's own token, for a call the service makes on the caller's behalf (a hosted run's dispatch).
fn dispatch(state: &Arc<AppState>, method: &str, p: &Value, caller: &Caller, session: &str) -> WsResult<Value> {
    let svc = &state.svc;
    let ws_id = || s(p, "workspace_id");
    Ok(okv(match method {
        "ws.create" => svc.create_workspace_with(caller, p.get("title").and_then(Value::as_str).unwrap_or(""), p.get("workspace_id").and_then(Value::as_str), p.get("name").and_then(Value::as_str))?,
        "ws.lookup" => svc.lookup_workspace(caller, s(p, "name")?)?,
        "ws.select_name" => svc.select_workspace_name(caller, s(p, "name")?, ws_id()?)?,
        "ws.ensure" => svc.ensure_workspace(caller, s(p, "name")?, p.get("title").and_then(Value::as_str))?,
        // the service's clock for the clients' calibration (控件机制 TODO G16, Q10): any session, no Workspace
        "ws.time" => json!({ "ok": true, "server_ms": (svc.clock)() }),
        "ws.list" => svc.list_workspaces(caller)?,
        "ws.get_info" => {
            let mut v = state.with_ws(ws_id()?, |ws| ws.info(caller))?;
            v["wish_execution"] = json!({ "default": state.wish.config.default_execution });
            v["public_base"] = json!(source::public_base(state, ws_id()?));
            v["traffic"] = json!(state.with_ws(ws_id()?, |ws| ws.traffic())?);
            // the Workspace's shared settings (UI 框架 PRD K4): every member reads them, `manage` writes the root's config
            let (settings, rev) = state.with_ws(ws_id()?, |ws| ws.settings())?;
            v["settings"] = settings;
            v["settings_rev"] = json!(rev);
            // a Workspace session opening (K6): the caller's “recently opened”
            if p.get("record_open").and_then(Value::as_bool) == Some(true) {
                svc.users.record_open(caller, ws_id()?, (svc.clock)())?;
            }
            v
        }
        // the caller's own preferences across Workspaces (UI 框架 PRD §4.6, K4): never part of a Workspace
        "user.get_prefs" => svc.users.get_prefs(caller)?,
        "user.set_prefs" => svc.users.set_prefs(caller, p, (svc.clock)())?,
        "ws.delete" => svc.delete_workspace(caller, ws_id()?)?,
        // permissions (权限需求 §4): entries, groups and members, the anonymous switch, macro bindings, the record
        "acl.set" => state.with_ws(ws_id()?, |ws| ws.acl_set(caller, p.get("changes").unwrap_or(&Value::Null)))?,
        "acl.query" => {
            let other = other_principal(state, p, caller)?;
            state.with_ws(ws_id()?, |ws| ws.acl_query(caller, p, other.as_ref()))?
        }
        "acl.groups" => state.with_ws(ws_id()?, |ws| ws.acl_groups(caller))?,
        "acl.set_group" => state.with_ws(ws_id()?, |ws| ws.acl_set_group(caller, s(p, "group_id")?, p.get("title").and_then(Value::as_str), p.get("description").and_then(Value::as_str)))?,
        "acl.delete_group" => state.with_ws(ws_id()?, |ws| ws.acl_delete_group(caller, s(p, "group_id")?))?,
        "acl.members" => state.with_ws(ws_id()?, |ws| {
            let list = |k: &str| -> WsResult<Vec<String>> { if p.get(k).is_some_and(|v| !v.is_null()) { strings(p, k) } else { Ok(Vec::new()) } };
            ws.acl_members(caller, s(p, "group_id")?, &list("add")?, &list("remove")?)
        })?,
        "acl.set_anonymous" => state.with_ws(ws_id()?, |ws| ws.acl_set_anonymous(caller, p.get("enabled").and_then(Value::as_bool).ok_or_else(|| WsError::invalid_op("enabled must be a boolean"))?))?,
        "acl.bind_macro" => state.with_ws(ws_id()?, |ws| {
            ws.acl_bind_macro(caller, s(p, "wish")?, p.get("group_id").and_then(Value::as_str), p.get("mode").and_then(Value::as_str).unwrap_or("union"))
        })?,
        "acl.audit" => state.with_ws(ws_id()?, |ws| ws.acl_audit(caller, p.get("after").and_then(Value::as_i64).unwrap_or(0), p.get("limit").and_then(Value::as_u64).unwrap_or(200) as usize))?,
        "ws.work_log" => worklog::handle(state, p, caller)?,
        "presence.heartbeat" | "presence.leave" | "presence.list" => presence::handle(state, method, p, caller)?,
        "map.locations" => state.with_ws(ws_id()?, |ws| ws.map_locations(caller, s(p, "entity_id")?, None))?,
        "map.set_location" => state.with_ws(ws_id()?, |ws| {
            let point = p.get("location").ok_or_else(|| WsError::invalid_op("location required, null to withdraw"))?;
            ws.map_locations(caller, s(p, "entity_id")?, Some(point))
        })?,
        "ws.get_user_state" => state.with_ws(ws_id()?, |ws| ws.get_user_state(caller))?,
        "ws.set_user_state" => state.with_ws(ws_id()?, |ws| ws.set_user_state(caller, p.get("entries").unwrap_or(&Value::Null), p.get("expect")))?,
        "ws.list_subjects" => {
            // zone-level: any account that may own Workspaces may ask (the list itself is as public as the zone makes it)
            require_may_own(caller)?;
            let subjects = tokio::runtime::Handle::current().block_on(state.auth.subjects());
            json!({ "ok": true, "subjects": subjects })
        }
        "ws.clone" => svc.clone_workspace(caller, ws_id()?)?,
        "ws.create_entry" => state.with_ws(ws_id()?, |ws| {
            let methods = parse_entry_methods(p.get("methods").unwrap_or(&Value::Null))?;
            let int = |k: &str| -> WsResult<Option<i64>> {
                match p.get(k) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => Ok(Some(v.as_i64().ok_or_else(|| WsError::invalid_op(format!("{k} must be an integer")))?)),
                }
            };
            if methods != ENTRY_GUEST { return Err(WsError::invalid_op("an authenticated entry requires ws.issue_share")); }
            ws.create_entry(caller, s(p, "group_id")?, methods, int("expires_at")?, int("max_joins")?)
        })?,
        "ws.list_entries" => state.with_ws(ws_id()?, |ws| ws.list_entries(caller))?,
        "ws.close_entry" => {
            let (ws, local) = entry_of(p)?;
            state.with_ws(ws, |w| w.close_entry(caller, local, p.get("remove_members").and_then(Value::as_bool).unwrap_or(false)))?
        }
        "doc.outline" => state.with_ws(ws_id()?, |ws| ws.outline(caller))?,
        // Block-controls (脑图方案 §8.1): the catalogue needs a session only; import / export act in a Workspace
        "control.list" => control::list(),
        "control.describe" => control::describe(s(p, "kind")?)?,
        "control.import" => state.with_ws(ws_id()?, |ws| control::import(ws, caller, p))?,
        "control.export" => state.with_ws(ws_id()?, |ws| control::export(ws, caller, p))?,
        // extension controls (扩展控件 P0): the Workspace's definitions and the caller's library
        m if m.starts_with("ext.") => ext::dispatch(state, m, p, caller)?,
        "doc.resolve" => state.with_ws(ws_id()?, |ws| ws.resolve(caller, p.get("reference"), p.get("path").and_then(Value::as_str)))?,
        "doc.read" => state.with_ws(ws_id()?, |ws| match p.get("targets").and_then(Value::as_array) {
            // batch form: each item (`entity_id` | `path`, `as`, `selector`, …) succeeds or fails on its own
            Some(targets) => {
                if targets.len() > 1000 {
                    return Err(WsError::limit("at most 1000 targets"));
                }
                Ok(json!({ "ok": true, "head_seq": ws.head_seq, "results": ws.read_many(caller, targets).into_iter().map(|r| {
                    r.map(okv).unwrap_or_else(|e| json!({ "ok": false, "error": e.to_json() }))
                }).collect::<Vec<_>>() }))
            }
            None => ws.read_as(caller, p),
        })?,
        "doc.list" => state.with_ws(ws_id()?, |ws| ws.list(caller, p))?,
        // the Workspace object's index (核心 API 调整 R1): one index, the action in `op`
        "doc.index" => match p.get("op").and_then(Value::as_str).unwrap_or("ls") {
            "ls" => state.with_ws(ws_id()?, |ws| ws.list(caller, p))?,
            "find" => state.with_ws(ws_id()?, |ws| ws.find(caller, p))?,
            "grep" => {
                let mut q = p.clone();
                q.as_object_mut().unwrap().remove("op");
                state.with_ws(ws_id()?, |ws| ws.read_snapshot(caller))?.query(&q)?
            }
            other => return Err(WsError::invalid_op(format!("op must be ls, find or grep, not {other}"))),
        },
        "doc.find" => state.with_ws(ws_id()?, |ws| ws.find(caller, p))?,
        "doc.list_annotations" => state.with_ws(ws_id()?, |ws| {
            let targets = match p.get("target_ids") {
                None | Some(Value::Null) => Vec::new(),
                Some(_) => strings(p, "target_ids")?,
            };
            ws.list_annotations(caller, &targets, p.get("parent_id").and_then(Value::as_str))
        })?,
        "doc.freshness" => state.with_ws(ws_id()?, |ws| ws.freshness(caller, &strings(p, "entity_ids")?))?,
        "doc.relations" => state.with_ws(ws_id()?, |ws| ws.relations(caller, s(p, "entity_id")?))?,
        "media.moments" => state.with_ws(ws_id()?, |ws| ws.media_moments(caller, s(p, "entity_id")?))?,
        "doc.list_versions" => state.with_ws(ws_id()?, |ws| ws.list_versions(caller, s(p, "entity_id")?))?,
        "doc.restore_version" => state.with_ws(ws_id()?, |ws| {
            ws.restore_version_plan(caller, s(p, "entity_id")?, p.get("content_rev").and_then(Value::as_u64).ok_or_else(|| WsError::invalid_op("content_rev required"))?)
        })?,
        // read outside the Workspace's lock: a query may take seconds
        "doc.query" => state.with_ws(ws_id()?, |ws| ws.read_snapshot(caller))?.query(p)?,
        "doc.source_query" => state.with_ws(ws_id()?, |ws| ws.source_query(caller, p, &state.svc.sources))?,
        "doc.source_capabilities" => state.with_ws(ws_id()?, |ws| ws.source_capabilities(caller, s(p, "source_id")?, &state.svc.sources))?,
        "doc.get_collab_state" => state.with_ws(ws_id()?, |ws| ws.get_collab_state(caller, s(p, "entity_id")?))?,
        "doc.prepare" => state.with_ws(ws_id()?, |ws| Ok(ws.prepare(p, caller)))?,
        "doc.commit" => state.with_ws(ws_id()?, |ws| Ok(ws.commit(p, caller, &CommitOpts::default())))?,
        "doc.stage" => state.with_ws(ws_id()?, |ws| ws.stage_commit(caller, p))?,
        "doc.get_submission" => state.with_ws(ws_id()?, |ws| match p.get("source_id").and_then(Value::as_str) {
            Some(table) => ws.table_submission(caller, s(p, "epoch")?, s(p, "idempotency_key")?, table),
            None => ws.get_submission(caller, s(p, "epoch")?, s(p, "idempotency_key")?),
        })?,
        "doc.undo" => state.with_ws(ws_id()?, |ws| Ok(ws.undo(caller, p)))?,
        "doc.get_changes" => state.with_ws(ws_id()?, |ws| {
            let detail = aiworkspace_store::ChangeDetail::parse(p["filter"]["detail"].as_str());
            let notify_private = p["filter"]["notify_private"] == true;
            ws.get_changes_filtered(caller, s(p, "epoch")?, p.get("after_seq").and_then(Value::as_u64).unwrap_or(0),
                                    p.get("limit").and_then(Value::as_u64).unwrap_or(200) as usize, detail, notify_private)
        })?,
        "doc.checkpoint" => state.with_ws(ws_id()?, |ws| Ok(ws.checkpoint(caller)?.to_json()))?,
        "doc.export" => state.with_ws(ws_id()?, |ws| {
            ws.export(caller, p.get("mode").and_then(Value::as_str).unwrap_or("share"),
                      p.get("self_contained").and_then(Value::as_bool).unwrap_or(true), p.get("include_notes").and_then(Value::as_bool))
        })?,
        "replica.bootstrap" => state.with_ws(ws_id()?, |ws| ws.replica_bootstrap(caller))?,
        "proc.start" if s(p, "program")? == aiworkspace_store::source::SOURCE_PROGRAM => {
            source::start(state, caller, ws_id()?, p.get("params").unwrap_or(&Value::Null), s(p, "idempotency_key")?)?
        }
        "ws.publish" => {
            let id = ws_id()?;
            let mut v = state.with_ws(id, |ws| ws.publish_entity(caller, s(p, "entity_id")?, p.get("name").and_then(Value::as_str)))?;
            if let Some(base) = source::public_base(state, id) {
                v["url"] = json!(format!("{base}{}", v["path"].as_str().unwrap_or("")));
            }
            v
        }
        "ws.unpublish" => state.with_ws(ws_id()?, |ws| ws.unpublish(caller, s(p, "entity_id")?))?,
        "ws.list_publications" => {
            let id = ws_id()?;
            let mut v = state.with_ws(id, |ws| ws.list_publications(caller))?;
            if let Some(base) = source::public_base(state, id) {
                for item in v["publications"].as_array_mut().into_iter().flatten() {
                    item["url"] = json!(format!("{base}{}", item["path"].as_str().unwrap_or("")));
                }
            }
            v
        }
        "ws.list_referrers" => state.with_ws(ws_id()?, |ws| ws.list_referrers(caller, s(p, "entity_id")?))?,
        "proc.start" if wish::is_wish(s(p, "program")?) => {
            wish::start(state, caller, ws_id()?, s(p, "program")?, p.get("params").unwrap_or(&Value::Null), s(p, "idempotency_key")?, session)?
        }
        "proc.start" => return Err(WsError::new(Code::MissingExtension, format!("unknown program {}", s(p, "program")?))),
        "proc.get" if p.get("confirm_token").is_some() => wish::get_confirmed(state, caller, ws_id()?, s(p, "confirm_token")?)?,
        "proc.get" if is_wish_run(state, ws_id()?, s(p, "run_id")?) => wish::get(state, caller, ws_id()?, s(p, "run_id")?)?,
        "proc.get" => state.with_ws(ws_id()?, |ws| ws.source_run_get(caller, s(p, "run_id")?))?,
        "proc.cancel" if is_wish_run(state, ws_id()?, s(p, "run_id")?) => wish::cancel(state, caller, ws_id()?, s(p, "run_id")?)?,
        "proc.cancel" => state.with_ws(ws_id()?, |ws| ws.source_run_cancel(caller, s(p, "run_id")?))?,
        "proc.rollback" => wish::rollback(state, caller, ws_id()?, p)?,
        "proc.list" => wish::list(state, caller, ws_id()?, p)?,
        "proc.claim" => wish::exec::claim(state, caller, ws_id()?, p)?,
        "proc.heartbeat" => wish::exec::heartbeat(state, caller, ws_id()?, p)?,
        "proc.report" => wish::exec::report(state, caller, ws_id()?, p)?,
        "proc.program" => wish::exec::program(state, caller, ws_id()?, p)?,
        "proc.files" => wish::exec::files(state, caller, ws_id()?, p)?,
        "proc.step" => wish::macros::step(state, caller, ws_id()?, p)?,
        "lock.acquire" => state.with_ws(ws_id()?, |ws| ws.lock_acquire(caller, &strings(p, "entity_ids")?, s(p, "session_id")?))?,
        "lock.renew" => state.with_ws(ws_id()?, |ws| ws.lock_renew(caller, &strings(p, "lock_ids")?))?,
        "lock.release" => state.with_ws(ws_id()?, |ws| ws.lock_release(caller, &strings(p, "lock_ids")?))?,
        "lock.break" => state.with_ws(ws_id()?, |ws| ws.lock_break(caller, s(p, "entity_id")?))?,
        "lock.list" => state.with_ws(ws_id()?, |ws| {
            let ids = p.get("entity_ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>());
            ws.lock_list(caller, ids.as_deref())
        })?,
        // the maintenance channel (D19): `manage`, accepted over quota
        "ws.release_retention" => state.with_ws(ws_id()?, |ws| {
            ws.require_ws(caller, aiworkspace_core::access::Cap::Manage)?;
            Ok(json!({ "ok": true, "released": ws.release_retention(s(p, "kind")?, s(p, "ref")?)? }))
        })?,
        "ws.delete_checkpoint" => state.with_ws(ws_id()?, |ws| ws.delete_checkpoint(caller, s(p, "snapshot_id")?))?,
        "ws.purge_deleted" => state.with_ws(ws_id()?, |ws| {
            let ids = match p.get("entity_ids") {
                None | Some(Value::Null) => None,
                Some(_) => Some(strings(p, "entity_ids")?),
            };
            ws.purge_deleted(caller, ids.as_deref(), p.get("session_id").and_then(Value::as_str))
        })?,
        "ws.clear_staged" => state.with_ws(ws_id()?, |ws| ws.clear_staged(caller))?,
        "diag.list_unretained" => state.with_ws(ws_id()?, |ws| ws.list_unretained(caller))?,
        "diag.verify_refs" => state.with_ws(ws_id()?, |ws| {
            ws.require_ws(caller, aiworkspace_core::access::Cap::Manage)?;
            ws.verify_refs()
        })?,
        _ => return Err(WsError::invalid_op(UNKNOWN_METHOD)),
    }))
}

/// Methods a run token may call: the run's own lifecycle and reads of the Workspace it runs in.
const RUN_TOKEN_METHODS: &[&str] = &["proc.get", "proc.heartbeat", "proc.report", "proc.tool", "proc.program", "proc.files", "proc.step", "proc.list", "ws.get_info", "doc.read", "doc.query", "doc.resolve", "doc.outline", "doc.list"];

enum TokenRefusal {
    Invalid(String),
    Revoked(WsError),
}

/// The holder of a run token acts as the run's trigger (权限需求 R14, R15): the class it signed in as, its memberships
/// settled now, for that run only.
async fn run_token_caller(state: &Arc<AppState>, ws_id: Option<&str>, token: &str, method: &str) -> Result<Caller, TokenRefusal> {
    if !RUN_TOKEN_METHODS.contains(&method) {
        return Err(TokenRefusal::Invalid(format!("a run token cannot call {method}")));
    }
    let ws_id = ws_id.ok_or_else(|| TokenRefusal::Invalid("workspace_id required".to_string()))?;
    // valid only for its attempt while that attempt is the run's current one and the run is executing (权限需求 S5, R15)
    let found = state
        .with_ws(ws_id, |ws| {
            let Some((run, attempt)) = ws.wish_run_by_token(token)? else { return Ok(None) };
            ws.wish_run_check_attempt(&run, attempt)?;
            if run["state"] != json!("running") {
                return Err(WsError::new(Code::RunRevoked, format!("the run is {}: its run token is no longer valid", run["state"].as_str().unwrap_or("?"))));
            }
            Ok(Some(run))
        })
        .map_err(|e| if e.code == Code::RunRevoked { TokenRefusal::Revoked(e) } else { TokenRefusal::Invalid(e.to_string()) })?;
    let run = found.ok_or_else(|| TokenRefusal::Invalid("invalid run token".to_string()))?;
    let mut caller = wish::delegated(state, ws_id, &run).await;
    caller.kind = Some("run".into());
    caller.run_scope = run["run_id"].as_str().map(str::to_string);
    // a coding or running stage reads as its macro identity (权限需求 §4.5), its executor's reads too
    caller.macro_of = wish::macro_scope(&run);
    Ok(caller)
}

/// `entry_id` of `params` as (Workspace, entry within it); a `workspace_id` given beside it must name the same one.
fn entry_of(p: &Value) -> WsResult<(&str, &str)> {
    let not_found = || WsError::not_found("entry not found");
    let (ws, local) = split_entry_id(s(p, "entry_id")?).ok_or_else(not_found)?;
    match p.get("workspace_id").and_then(Value::as_str) {
        Some(w) if w != ws => Err(not_found()),
        _ => Ok((ws, local)),
    }
}

fn entry_methods(bits: u8) -> EntryMethods {
    EntryMethods {
        oauth: bits & aiworkspace_store::entries::ENTRY_OAUTH != 0,
        guest: bits & ENTRY_GUEST != 0,
        password: bits & ENTRY_PASSWORD != 0,
        self_register: bits & ENTRY_SELF_REGISTER != 0,
        did_login: bits & ENTRY_DID_LOGIN != 0,
    }
}

/// `entry.describe { entry_id }` (public, no session): what the entry page may show before anyone signs in —
/// the Workspace's title, its owner and the entry's own methods (the Control Panel intersects them with the Zone
/// switches). A missing, closed or expired entry is `state: unavailable` and nothing else.
async fn describe_entry(state: &Arc<AppState>, p: &Value) -> WsResult<Value> {
    let entry_id = s(p, "entry_id")?.to_string();
    let st = state.clone();
    let description = blocking(move || {
        let Some((ws_id, local)) = split_entry_id(&entry_id) else { return Ok(EntryDescription::unavailable()) };
        let found = st.with_ws(ws_id, |ws| {
            if ws.purpose().is_some() {
                return Ok(None);
            }
            Ok(ws.entry(local)?.filter(|e| e.state == EntryState::Active).map(|e| (e, ws.title(), ws.owner().ok().flatten(), ws.workspace_slug())))
        });
        Ok(match found {
            Ok(Some((entry, title, owner, slug))) => EntryDescription {
                state: buckyos_api::EntryState::Active,
                // the Workspace's page on its own origin (T4-8); only a deployment without a host has no page to name
                resource: Some(EntryResource { kind: "workspace".into(), title, owner_name: owner, path: pages::page_url(&st, ws_id, &slug, None).unwrap_or_else(|| "/".into()) }),
                methods: entry_methods(entry.methods),
                expires_at: entry.expires_at.map(|e| e.max(0) as u64),
            },
            _ => EntryDescription::unavailable(),
        })
    })
    .await?;
    let mut v = serde_json::to_value(&description).map_err(|e| WsError::io(e.to_string()))?;
    v["ok"] = json!(true);
    Ok(v)
}

/// Whether an entry offering `bits` admits a session that signed in by `method`: the entry's methods ∩ the Zone
/// switches. Refused because the Zone closed the method → `zone_method_disabled`, else `entry_unavailable`.
fn entry_admits(bits: u8, settings: &SsoSettings, method: Option<AuthMethod>) -> WsResult<()> {
    let offered = entry_methods(bits);
    let (effective, _) = offered.effective(settings);
    if effective.allows_session(method) {
        Ok(())
    } else if offered.allows_session(method) {
        Err(WsError::refused(Code::PermissionDenied, Deny::ZoneMethodDisabled, "the Zone turned this way of signing in off"))
    } else {
        Err(WsError::refused(Code::PermissionDenied, Deny::EntryUnavailable, "the entry does not accept this way of signing in"))
    }
}

/// `ws.join_entry { entry_id }`: a visitor — signed in, or a guest with its browser's token — joins the entry's group (R8).
async fn join_entry(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let unavailable = || WsError::refused(Code::NotFound, Deny::EntryUnavailable, "the entry is closed, expired or does not exist");
    let entry_id = s(p, "entry_id")?.to_string();
    let (ws_id, local) = split_entry_id(&entry_id).map(|(w, l)| (w.to_string(), l.to_string())).ok_or_else(unavailable)?;
    if !matches!(caller.class,CallerClass::Guest) {
        return Err(WsError::refused(Code::PermissionDenied,Deny::EntryUnavailable,"sign in through the system invitation"));
    }
    let settings = state.auth.sso_settings().await.map_err(|_| {
        WsError::refused(Code::PermissionDenied, Deny::AuthorizationUnavailable, "the Zone's sign-in settings could not be read; retry later")
    })?;
    let method = match caller.class {

        CallerClass::Guest => None,
        _ => caller.auth_method.as_deref().and_then(AuthMethod::parse),
    };
    if method == Some(AuthMethod::OAuth) && !settings.oauth_sources.iter().any(|s|s.enabled && Some(&s.id)==caller.oauth_source_id.as_ref()) {
        return Err(WsError::refused(Code::PermissionDenied, Deny::ZoneMethodDisabled, "the OAuth provider is disabled"));
    }
    if matches!(caller.class, CallerClass::External { .. }) && method.is_none() {
        return Err(WsError::refused(Code::PermissionDenied, Deny::EntryUnavailable, "external session has no sign-in source"));
    }
    let (st, c) = (state.clone(), caller.clone());
    let joined = blocking(move || st.with_ws(&ws_id, |ws| ws.join_entry(&c, &local, |bits| entry_admits(bits, &settings, method)).map(|v| (v, ws.workspace_slug())))).await;
    let (mut v, slug) = joined.map_err(|e| if e.code == Code::NotFound && e.denial.is_none() { unavailable() } else { e })?;
    if let Some(ws) = v["workspace_id"].as_str() {
        v["path"] = json!(pages::page_url(state, ws, &slug, None).unwrap_or_else(|| "/".into()));
    }
    log::info!("{} ({}) joined {}", caller.principal, class_name(caller), v["entry_id"]);
    Ok(v)
}

/// Whether a run is a wish run (those are served by `wish::*`).
fn is_wish_run(state: &Arc<AppState>, ws_id: &str, run_id: &str) -> bool {
    state.with_ws(ws_id, |ws| Ok(ws.run_program(run_id))).ok().flatten().is_some_and(|p| wish::is_wish(&p))
}

/// `doc.wait_changes`: long poll; returns as soon as `head_seq > after_seq`, or the permissions moved past
/// `after_acl_rev` (权限需求 R4: the caller reads its capabilities again), or on timeout. It only ever says "there is
/// something new" — content comes from `get_changes`, capabilities from `ws.get_info` / reads.
async fn wait_changes(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let id = s(p, "workspace_id")?.to_string();
    let after = p.get("after_seq").and_then(Value::as_u64).unwrap_or(0);
    let after_acl = p.get("after_acl_rev").and_then(Value::as_u64);
    let timeout = p.get("timeout_ms").and_then(Value::as_u64).unwrap_or(state.limits.max_wait_ms).min(state.limits.max_wait_ms);
    let (st, c, wid, epoch) = (state.clone(), caller.clone(), id.clone(), p.get("epoch").and_then(Value::as_str).map(str::to_string));
    let info = tokio::task::spawn_blocking(move || st.with_ws(&wid, |ws| ws.info(&c)))
        .await
        .map_err(|e| WsError::io(e.to_string()))??;
    if let Some(e) = &epoch {
        if info["epoch"] != json!(e) {
            return Err(WsError::new(Code::EpochMismatch, "the workspace history was replaced; resynchronize"));
        }
    }
    let mut rx = state.heads.lock().unwrap().get(&id).map(|tx| tx.subscribe()).ok_or_else(|| WsError::not_found("workspace not found"))?;
    let mut acl_rx = state.acls.lock().unwrap().get(&id).map(|tx| tx.subscribe()).ok_or_else(|| WsError::not_found("workspace not found"))?;
    let mut ratings = state.directory.ratings.lock().unwrap().entry(id.clone()).or_insert_with(|| watch::channel(Default::default()).0).subscribe();
    let mut cursor = p["after_rating"].as_u64().unwrap_or_else(|| ratings.borrow().back().map_or(0,|x|x.0));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout);
    loop {
        let head = *rx.borrow_and_update();
        let acl = *acl_rx.borrow_and_update();
        // the show lock rides along (第三期规划 §8.1): followers learn that writes are closed, and when they reopen
        let show_lock = || state.svc.show_locks.lock().unwrap().get(&id).filter(|l| l.expires_ms > (state.svc.clock)()).map(|l| l.to_json());
        let acl_moved = after_acl.is_some_and(|a| acl > a);
        let (last, pending) = {
            let log = ratings.borrow_and_update();
            (log.back().map_or(0,|x|x.0), log.iter().filter(|x| x.0 > cursor).map(|x|x.1.clone()).collect::<Vec<_>>())
        };
        cursor = last;
        let events = if pending.is_empty() { pending } else {
            let (st,w,c) = (state.clone(),id.clone(),caller.clone());
            blocking(move || st.with_ws(&w,|ws| {
                let mut allowed = HashMap::new();
                Ok(pending.into_iter().filter(|event| {
                    let entity = event["entity_id"].as_str().unwrap_or_default();
                    *allowed.entry(entity.to_owned()).or_insert_with(|| ws.dir_view(&c,entity).is_ok())
                }).collect::<Vec<_>>())
            })).await?
        };
        let answer = |timed_out| {
            let mut result = json!({ "ok": true, "epoch": info["epoch"], "head_seq": head, "acl_rev": acl, "timed_out": timed_out, "show_lock": show_lock(), "server_ms": (state.svc.clock)() });
            if p["after_rating"].is_u64() {
                result["rating_seq"] = json!(cursor);
                result["events"] = json!(events);
            }
            Ok(result)
        };
        if head > after || acl_moved || !events.is_empty() {
            return answer(false);
        }
        tokio::select! {
            Ok(()) = ratings.changed(), if p["after_rating"].is_u64() => continue,
            r = tokio::time::timeout_at(deadline, rx.changed()) => if !matches!(r, Ok(Ok(()))) { return answer(true); },
            r = tokio::time::timeout_at(deadline, acl_rx.changed()) => if !matches!(r, Ok(Ok(()))) { return answer(true); },
        }
    }
}

// ---- imports through NDM and buckets ----

/// An upload the caller bound itself (`ndm` finalize `auto_bind`, `PUT /bucket/v1/...`): it must sit in the
/// caller's own `name` bucket of this service — an Agent's are its owner's (R16), where its session writes;
/// `bucket.get` proves the binding and names the object.
fn own_binding(state: &AppState, caller: &Caller, p: &Value, name: &str) -> WsResult<(String, String, String)> {
    let (bucket, key) = (s(p, "bucket_id")?, s(p, "key")?);
    if aiworkspace_store::objects::bucket_id(caller.owner_principal(), name).ok().as_deref() != Some(bucket) {
        return Err(WsError::denied(format!("an upload is bound into the caller's own {name} bucket")));
    }
    let (obj_id, _) = state.svc.objects.binding(bucket, key)?.ok_or_else(|| WsError::not_found("no upload is bound under that key"))?;
    Ok((bucket.to_string(), key.to_string(), obj_id))
}

/// An unbound object the caller names (`obj_id`): the NDM gateway judges with the caller's own token whether it
/// may read it, before the service — which may read every object — touches it on its behalf.
async fn authorize_object(state: &Arc<AppState>, token: &str, id: &ndn_lib::ObjId) -> WsResult<()> {
    if !id.is_file_object() {
        return Err(WsError::invalid_op("expected a FileObject; import folders as workspace containers"));
    }
    let gateway = state.ndm_gateway.get().ok_or_else(|| WsError::new(Code::DependencyUnavailable, "this deployment has no NDM gateway"))?;
    let mut url = reqwest::Url::parse(gateway).map_err(|e| WsError::io(e.to_string()))?;
    url.set_path("/ndm/v1/store/get_object");
    url.set_query(None);
    let response = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().map_err(|e| WsError::io(e.to_string()))?
        .post(url).bearer_auth(token).json(&json!({"obj_id": id.to_string()})).send().await.map_err(|e| WsError::io(e.to_string()))?;
    if !response.status().is_success() {
        return Err(WsError::denied("the current session cannot read the imported object"));
    }
    Ok(())
}

/// `ws.import { bucket_id, key | obj_id, semantics, replace? }`: a package the caller bound into its own `exports`
/// bucket — a successful import consumes it (the binding goes), so the same upload is never replayed — or an
/// unbound FileObject it may read (an Agent's upload).
async fn import_package(state: &Arc<AppState>, p: &Value, caller: &Caller, token: &str) -> WsResult<Value> {
    require_may_own(caller)?;
    let semantics = s(p, "semantics")?.to_string();
    if !matches!(semantics.as_str(), "new" | "restore") {
        return Err(WsError::invalid_op("semantics must be \"restore\" or \"new\""));
    }
    if p.get("bucket_id").is_none() {
        let id = ndn_lib::ObjId::new(s(p, "obj_id")?).map_err(|e| WsError::invalid_op(e.to_string()))?;
        authorize_object(state, token, &id).await?;
    }
    let (st, c, p) = (state.clone(), caller.clone(), p.clone());
    blocking(move || {
        let uploaded = match p.get("bucket_id") {
            Some(_) => Some(own_binding(&st, &c, &p, aiworkspace_store::objects::EXPORTS)?),
            None => None,
        };
        let obj_id = match &uploaded {
            Some((_, _, obj)) => obj.clone(),
            None => s(&p, "obj_id")?.to_string(),
        };
        if st.svc.objects.file_size(&obj_id)? > st.limits.max_package_bytes {
            return Err(WsError::limit("package is too large"));
        }
        let tmp = aiworkspace_store::export::TempFile::new("import.bcanvas")?;
        st.svc.objects.read_to_file(&obj_id, &tmp.0)?;
        let result = st.svc.import(&c, &tmp.0, &semantics, p.get("replace").and_then(Value::as_bool).unwrap_or(false))?;
        if let Some((bucket, key, _)) = uploaded {
            st.svc.objects.unbind(&bucket, &key)?;
        }
        Ok(result)
    })
    .await
}

/// `asset.import_object { workspace_id, bucket_id, key }` (the uploader bound the FileObject) or `{ workspace_id,
/// obj_id }` (an unbound upload: the NDM gateway judges with the caller's own token whether it may read it). Either
/// way the Workspace owner's `assets` bucket binds it under `<ws>/<object_id>`; nothing is copied. `aspect` (`W:H`, a
/// generated picture's asked shape): a picture off it by more than 5% is answered cropped ([`in_aspect`]).
async fn import_asset_object(state: &Arc<AppState>, params: &Value, caller: &Caller, token: &str) -> WsResult<Value> {
    let workspace = s(params, "workspace_id")?.to_string();
    let aspect = match params.get("aspect").filter(|v| !v.is_null()) {
        Some(v) => Some(v.as_str().and_then(crop::parse_aspect).ok_or_else(|| WsError::invalid_op("aspect is W:H with positive integers, such as 3:4"))?),
        None => None,
    };
    if params.get("bucket_id").is_none() {
        let id = ndn_lib::ObjId::new(s(params, "obj_id")?).map_err(|e| WsError::invalid_op(e.to_string()))?;
        authorize_object(state, token, &id).await?;
    }
    let (st, c, p) = (state.clone(), caller.clone(), params.clone());
    blocking(move || {
        let uploaded = match p.get("bucket_id") {
            Some(_) => Some(own_binding(&st, &c, &p, aiworkspace_store::objects::ASSETS)?),
            None => None,
        };
        let obj_id = match &uploaded {
            Some((_, _, obj)) => obj.clone(),
            None => s(&p, "obj_id")?.to_string(),
        };
        let (max, media) = (st.limits.max_asset_bytes, st.limits.max_media_bytes);
        let result = st.with_ws(&workspace, |ws| ws.stage_upload(&c, &obj_id, max, media))?;
        if let Some((bucket, key, _)) = uploaded {
            if result["bucket_id"].as_str() != Some(bucket.as_str()) || result["key"].as_str() != Some(key.as_str()) {
                st.svc.objects.unbind(&bucket, &key)?;
            }
        }
        Ok(match aspect {
            Some(aspect) => in_aspect(&st, &workspace, &c, result, aspect),
            None => result,
        })
    })
    .await
}

/// A staged picture off the asked `aspect` by more than 5%: its centred crop, staged beside it and
/// answered with `original` (the picture as it came, which stays staged too). Within 5%, not a picture, or one that cannot
/// be cropped (logged): the picture as it came.
fn in_aspect(st: &Arc<AppState>, workspace: &str, caller: &Caller, staged: Value, aspect: (u32, u32)) -> Value {
    let media_type = staged["media_type"].as_str().unwrap_or_default();
    if !media_type.starts_with("image/") || staged["size"].as_u64().unwrap_or(0) > aiworkspace_core::canonical::MAX_CHUNK_SIZE {
        return staged;
    }
    if let (Some(w), Some(h)) = (staged["image"]["width"].as_u64(), staged["image"]["height"].as_u64()) {
        if !crop::off_aspect(w, h, aspect) {
            return staged;
        }
    }
    let original = staged["object_id"].as_str().unwrap_or_default().to_string();
    let cropped = || -> WsResult<Option<Value>> {
        if !crop::CROPPABLE.contains(&media_type) {
            return Err(WsError::invalid_op(format!("{media_type} pictures are not cropped")));
        }
        let bytes = st.svc.objects.file_head(&original, staged["size"].as_u64().unwrap_or(0))?;
        let Some(bytes) = crop::crop_to_aspect(&bytes, aspect).map_err(WsError::invalid_op)? else { return Ok(None) };
        let id = aiworkspace_core::materialize::ObjectSink::put_file(&mut aiworkspace_store::objects::StoreSink::new(&st.svc.objects), &bytes)?.to_string();
        let (max, media) = (st.limits.max_asset_bytes, st.limits.max_media_bytes);
        st.with_ws(workspace, |ws| ws.stage_upload(caller, &id, max, media)).map(Some)
    };
    match cropped() {
        Ok(Some(mut out)) => {
            out["original"] = json!({ "object_id": original, "media_type": staged["media_type"], "size": staged["size"], "image": staged["image"] });
            out
        }
        Ok(None) => staged,
        Err(e) => {
            log::warn!("{original} was not cropped to {}:{}: {e}", aspect.0, aspect.1);
            staged
        }
    }
}

/// The caller of an HTTP route, its memberships settled for `workspace_id` (when the route names one).
async fn bearer(state: &Arc<AppState>, headers: &HeaderMap, route: &str, workspace_id: Option<&str>) -> Result<Caller, Response> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| (StatusCode::UNAUTHORIZED, "session token required").into_response())?;
    if let Some(guest) = Caller::guest(token) {
        return Ok(guest);
    }
    // a session's display or prompter link reads assets of the run Workspace under its own subject (第四期规划 Q14)
    if let Some((link, _)) = session::link_caller(state, token) {
        return Ok(link);
    }
    let mut caller = state.auth.authenticate(token).await.map_err(|e| match e {
        AuthError::Invalid(e) => (StatusCode::UNAUTHORIZED, e).into_response(),
        AuthError::Denied(d) => {
            let d = d.at("aiworkspace", route);
            (StatusCode::FORBIDDEN, Json(json!({ "ok": false, "error": { "code": ACCESS_DENIED_ERROR_CODE, "retryable": false, "detail": format!("access denied: {}", d.reason.as_str()), "denial": d } }))).into_response()
        }
    })?;
    prepare_caller(state, &mut caller, route, workspace_id).await;
    Ok(caller)
}

fn http_error(e: WsError, caller: Option<&Caller>, route: &str) -> Response {
    let status = match e.code {
        Code::NotFound | Code::TargetDeleted => StatusCode::NOT_FOUND,
        Code::PermissionDenied => StatusCode::FORBIDDEN,
        Code::LimitExceeded => StatusCode::PAYLOAD_TOO_LARGE,
        Code::InvalidOperation | Code::InvalidSchema => StatusCode::BAD_REQUEST,
        Code::DependencyUnavailable => StatusCode::GONE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "ok": false, "error": failure_json(&e, caller, route) }))).into_response()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> WsResult<T> + Send + 'static) -> WsResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| WsError::io(e.to_string()))?
}

/// What the service serves of user content as it is: pictures, sound, video, PDF and plain text are passive; anything else
/// (SVG, HTML, …) goes out as bytes to download, never as active content of the service origin.
pub(crate) fn passive_type(media: &str) -> String {
    let safe = matches!(media, "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif" | "image/bmp" | "application/pdf" | "text/plain")
        || (media.starts_with("audio/") || media.starts_with("video/")) && !media.contains(['+', ';']);
    if safe { media.to_string() } else { "application/octet-stream".to_string() }
}

/// `GET /kapi/aiworkspace/asset/<workspace_id>/<object_id>`: verified asset
/// bytes, authorized through an entity that references the asset; by `Range`, streamed (目录控件 TODO C4).
async fn asset(State(state): State<Arc<AppState>>, Path((workspace_id, object_id)): Path<(String, String)>, headers: HeaderMap) -> Response {
    let caller = match bearer(&state, &headers, "asset", Some(&workspace_id)).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (st, c, o) = (state.clone(), caller.clone(), object_id.clone());
    let result = blocking(move || {
        let (info, private) = st.with_ws(&workspace_id, |ws| {
            if !ws.can_read_asset(&c, &o)? {
                return Err(WsError::not_found("asset not found"));
            }
            Ok((ws.asset_info(&o)?, ws.private_asset(&o)?))
        })?;
        Ok(match info {
            Some(a) => (a.media_type, a.size, private),
            // staged, not yet referenced: its uploader reads it back
            None => ("application/octet-stream".to_string(), st.svc.objects.file_size(&o)?, true),
        })
    })
    .await;
    match result {
        Ok((media, size, private)) => stream::ranged(&state, &object_id, passive_type(&media), size, &headers,
            if private { "private, no-store" } else { "private, max-age=31536000, immutable" }).await,
        Err(e) => http_error(e, Some(&caller), "asset"),
    }
}

pub async fn serve(state: Arc<AppState>, listen: &str) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(listen).await?;
    let addr = listener.local_addr()?;
    log::info!("aiworkspace listening on http://{}{}", addr, HTTP_PATH);
    show::spawn_sweeper(state.clone());
    session::spawn_timers(state.clone());
    media::start(&state);
    axum::serve(listener, build_router(state)).await
}
