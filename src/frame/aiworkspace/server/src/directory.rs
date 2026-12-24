//! The directory control's service side (目录控件 TODO §3.2–§3.6). Everyone reaches a directory's files through the
//! Workspace, a restricted session (an External, a Limited account) included: an upload goes to NDM — or, for a directory
//! mounted on a folder of the owner's, into that folder — through a route of the Workspace's own, signed for the caller;
//! renditions, originals and ratings are fetched by the service, as the service, after the Workspace judged the caller.
//! The file service never sees the caller's session.

use crate::{bearer, blocking, http_error, s, AppState, HTTP_PATH};
use aiworkspace_core::value::format_utc_ms;
use aiworkspace_core::{Code, WsError, WsResult};
use aiworkspace_store::directory::{DirUpload, DirView};
use aiworkspace_store::workspace::random_id;
use aiworkspace_store::{Caller, CallerClass};
use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderName, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// An upload ticket lives a day, like NDM's unfinished upload.
const TICKET_TTL_MS: i64 = 24 * 3_600_000;
/// One tus upload of NDM is one chunk.
const MAX_NDM_CHUNK: u64 = 32 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
/// A mounted directory lists at most as many entries as a directory holds members.
const MAX_LISTED: usize = 10_000;
/// The rendition sizes the file service makes (NFSP `repr`, `max_edge`).
const EDGES: [u64; 4] = [320, 640, 1280, 2048];
/// How long a rendition request waits for the file service before it answers 202.
const RENDITION_WAIT: Duration = Duration::from_secs(20);
/// Unrated counts as this in a total (Q17: 0–5, 3 by default).
const DEFAULT_RATING: u64 = 3;
/// How many uploaded files one Commit adds to a directory.
const MAX_FILES_A_COMMIT: usize = 100;
/// What the caches of file facts hold before they start over.
const CACHE_MAX: usize = 50_000;

/// What the service keeps in memory for the directory control: the uploads under way, and the facts of files it read.
#[derive(Default)]
pub struct DirState {
    uploads: Mutex<HashMap<String, Pending>>,
    /// Files waiting to be written into a directory (`(workspace, entity)`), while a Commit into it is under way.
    arrived: Mutex<HashMap<(String, String), Vec<Arrived>>>,
    mounted_commit: tokio::sync::Mutex<()>,
    pub(crate) ratings: Mutex<HashMap<String, tokio::sync::watch::Sender<VecDeque<(u64, Value)>>>>,
    /// `geo` / `captured_at` of a FileObject, by object id (they never change).
    object_facts: Mutex<HashMap<String, Value>>,
    /// The media facts of a file of a mounted folder, by node id and etag.
    file_facts: Mutex<HashMap<(String, String), Value>>,
}

/// An upload under way: what a ticket did so far (lost with a restart; NDM finds its sessions again by their path).
struct Pending {
    ticket: String,
    claims: Ticket,
    /// The NDM upload sessions created with this ticket.
    sessions: HashSet<String>,
    /// The chunks NDM stored through this ticket: a finalize may only name these.
    chunks: HashSet<String>,
    /// The FileObject the ticket's finalize registered, and its size.
    root: Option<(String, u64)>,
}

/// What a ticket says; signed with the Workspace's upload key ([`aiworkspace_store::directory`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ticket {
    ws: String,
    entity: String,
    principal: String,
    name: String,
    max: u64,
    exp: i64,
    nonce: String,
    /// `ndm`: into the Workspace (a FileObject); `nfs`: into the folder the directory is mounted on.
    mode: String,
    #[serde(default)]
    replace: bool,
    content: Option<String>,
    size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nfs: Option<NfsWrite>,
}

/// The file service's write a mounted upload holds open between `asset.begin_upload` and `asset.finish_upload`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct NfsWrite {
    session: String,
    lease: String,
    fb: String,
    /// The folder the file goes into, and its name there.
    dir: String,
    leaf: String,
    /// The member's folder inside the mounted folder (`""` at its top).
    prefix: String,
    replace: bool,
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
}

fn unavailable(e: impl std::fmt::Display) -> WsError {
    WsError::new(Code::DependencyUnavailable, format!("the file service: {e}"))
}

fn person(caller: &Caller) -> bool {
    matches!(caller.class, CallerClass::Account { .. } | CallerClass::External { .. }) && caller.publication.is_none()
}

// ---- the file service, as the service ----

/// NFSP and NDM of the Zone, called with the service's own session (in a standalone deployment, none: its nfs-server runs
/// without authentication).
pub(crate) struct Nfs {
    client: reqwest::Client,
    base: reqwest::Url,
    token: Option<String>,
}

impl Nfs {
    pub(crate) async fn open(state: &AppState) -> WsResult<Nfs> {
        let gateway = state.ndm_gateway.get().ok_or_else(|| WsError::new(Code::DependencyUnavailable, "this deployment has no file service"))?;
        let mut base = reqwest::Url::parse(gateway).map_err(unavailable)?;
        base.set_path("/");
        base.set_query(None);
        let token = match buckyos_api::get_buckyos_api_runtime() {
            Ok(runtime) => Some(runtime.get_session_token().await).filter(|t| !t.is_empty()),
            Err(_) => None,
        };
        let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(15)).build().map_err(unavailable)?;
        Ok(Nfs { client, base, token })
    }

    fn request(&self, method: Method, path_and_query: &str) -> reqwest::RequestBuilder {
        let url = self.base.join(path_and_query).unwrap_or_else(|_| self.base.clone());
        let r = self.client.request(method, url);
        match &self.token {
            Some(t) => r.bearer_auth(t),
            None => r,
        }
    }

    async fn control(&self, method: &str, body: Value) -> WsResult<Value> {
        let response = self.request(Method::POST, &format!("/nfs/v1/{method}")).timeout(Duration::from_secs(120)).json(&body).send().await.map_err(unavailable)?;
        let v: Value = response.json().await.map_err(unavailable)?;
        if v["ok"] != json!(true) {
            return Err(nfs_error(method, &v["error"]));
        }
        Ok(v["result"].clone())
    }

    async fn session(&self) -> WsResult<NfsSession<'_>> {
        let hello = self.control("hello", json!({ "args": { "versions": ["nfsp/0"] } })).await?;
        let id = hello["session"].as_str().ok_or_else(|| unavailable("hello opened no session"))?.to_string();
        Ok(NfsSession { nfs: self, id, seq: AtomicU64::new(0) })
    }

    /// A session opened by an earlier request, whose writes so far used `seq` numbers up to `seq`.
    fn resume(&self, id: &str, seq: u64) -> NfsSession<'_> {
        NfsSession { nfs: self, id: id.to_string(), seq: AtomicU64::new(seq) }
    }
}

fn nfs_error(method: &str, e: &Value) -> WsError {
    let code = e["code"].as_str().unwrap_or("INTERNAL");
    let detail = format!("{method}: {}", e["message"].as_str().unwrap_or(code));
    let error = match code {
        "NOT_FOUND" | "STALE" => WsError::not_found(detail),
        "PERMISSION_DENIED" | "POLICY_DENIED" => WsError::denied(detail),
        "INVALID_ARGUMENT" | "TARGET_MISMATCH" | "NAMESPACE_CONFLICT" | "NOT_EMPTY" | "NOT_A_CONTAINER" | "LEASE_CONFLICT" => WsError::invalid_op(detail),
        "QUOTA_EXCEEDED" => WsError::limit(detail),
        _ => WsError::new(Code::DependencyUnavailable, detail),
    };
    error.with_data(json!({ "file_service": code }))
}

fn nfs_code(e: &WsError) -> Option<String> {
    e.data.as_ref().and_then(|d| d["file_service"].as_str()).map(str::to_string)
}

struct NfsSession<'a> {
    nfs: &'a Nfs,
    id: String,
    seq: AtomicU64,
}

impl NfsSession<'_> {
    fn envelope(&self, at: Option<&str>, want: &[&str], args: Value) -> Value {
        let mut body = json!({ "session": self.id, "args": args });
        if let Some(path) = at {
            body["at"] = json!({ "path": path });
        }
        if !want.is_empty() {
            body["want"] = json!(want);
        }
        body
    }

    async fn read(&self, method: &str, at: Option<&str>, want: &[&str], args: Value) -> WsResult<Value> {
        self.nfs.control(method, self.envelope(at, want, args)).await
    }

    async fn write(&self, method: &str, at: Option<&str>, args: Value) -> WsResult<Value> {
        let mut body = self.envelope(at, &[], args);
        body["seq"] = json!(self.seq.fetch_add(1, Ordering::SeqCst) + 1);
        self.nfs.control(method, body).await
    }

    async fn close(self) {
        let _ = self.nfs.control("bye", json!({ "session": self.id, "args": {} })).await;
    }
}

enum Rendition {
    Ready(String),
    Pending,
    Unsupported(String),
}

/// A still of `edge` pixels on its long side: of an object (`source`) or of a file of a folder (`at`).
async fn rendition(nfs: &Nfs, at: Option<&str>, source: Option<Value>, edge: u64) -> WsResult<Rendition> {
    let session = nfs.session().await?;
    let result = async {
        let mut args = json!({ "purpose": "thumbnail", "max_edge": edge });
        if let Some(source) = source {
            args["source"] = source;
        }
        let mut r = session.read("repr", at, &[], args).await?;
        let deadline = Instant::now() + RENDITION_WAIT;
        loop {
            match r["state"].as_str() {
                Some("completed") => {
                    return r["result"]["read_url"].as_str().map(|u| Rendition::Ready(u.to_string())).ok_or_else(|| unavailable("a rendition without a read_url"));
                }
                Some("unsupported") => return Ok(Rendition::Unsupported(r["reason"].as_str().unwrap_or("unsupported").to_string())),
                Some("processing") if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    r = session.read("get_repr", None, &[], json!({ "work_key": r["work_key"] })).await?;
                }
                Some("processing") => return Ok(Rendition::Pending),
                _ => return Err(unavailable(r["error"]["message"].as_str().unwrap_or("the rendition failed"))),
            }
        }
    }
    .await;
    session.close().await;
    result
}

pub(crate) async fn cover_still(nfs: &Nfs, object_id: &str) -> Option<String> {
    let result = rendition(nfs, None, Some(json!({ "obj_id": object_id })), EDGES[0]).await;
    let response = rendition_response(nfs, result).await;
    if response.status() != StatusCode::OK {
        return None;
    }
    let media = response.headers().get(header::CONTENT_TYPE)?.to_str().ok()?.to_owned();
    let bytes = axum::body::to_bytes(response.into_body(), 160 * 1024).await.ok()?;
    Some(format!("data:{media};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// The rendition's bytes, or what stands for them.
async fn rendition_response(nfs: &Nfs, r: WsResult<Rendition>) -> Response {
    match r {
        Ok(Rendition::Ready(url)) => {
            let Ok(url) = nfs.base.join(&url) else { return StatusCode::BAD_GATEWAY.into_response() };
            match nfs.client.get(url).send().await {
                Ok(resp) if resp.status().is_success() => {
                    let ctype = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(crate::passive_type).unwrap_or_else(|| "image/jpeg".into());
                    let mut out = Response::builder()
                        .header(header::CONTENT_TYPE, ctype)
                        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                        .header(header::CACHE_CONTROL, "private, max-age=86400");
                    if let Some(len) = resp.headers().get(header::CONTENT_LENGTH) {
                        out = out.header(header::CONTENT_LENGTH, len.clone());
                    }
                    out.body(Body::from_stream(resp.bytes_stream())).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
                }
                Ok(resp) => {
                    log::warn!("rendition read answered {}", resp.status());
                    StatusCode::BAD_GATEWAY.into_response()
                }
                Err(e) => {
                    log::warn!("rendition read failed: {e}");
                    StatusCode::BAD_GATEWAY.into_response()
                }
            }
        }
        // still being made: ask again in a moment
        Ok(Rendition::Pending) => (StatusCode::ACCEPTED, [(header::RETRY_AFTER, "2"), (header::CACHE_CONTROL, "no-store")]).into_response(),
        Ok(Rendition::Unsupported(reason)) => (StatusCode::UNSUPPORTED_MEDIA_TYPE, axum::Json(json!({ "ok": false, "reason": reason }))).into_response(),
        Err(e) => http_error(e, None, "repr"),
    }
}

fn edge_of(q: &HashMap<String, String>) -> u64 {
    let asked = q.get("edge").and_then(|e| e.parse::<u64>().ok()).unwrap_or(640);
    EDGES.iter().copied().find(|e| *e >= asked).unwrap_or(2048)
}

// ---- tickets ----

fn ticket_parts(ticket: &str) -> WsResult<(&str, &str, Ticket)> {
    let bad = || WsError::denied("not an upload ticket of this service");
    let (payload, sig) = ticket.split_once('.').ok_or_else(bad)?;
    let claims: Ticket = serde_json::from_slice(&b64().decode(payload).map_err(|_| bad())?).map_err(|_| bad())?;
    Ok((payload, sig, claims))
}

async fn issue(state: &Arc<AppState>, claims: &Ticket) -> WsResult<String> {
    let payload = b64().encode(serde_json::to_vec(claims).map_err(|e| WsError::io(e.to_string()))?);
    let (st, ws, p) = (state.clone(), claims.ws.clone(), payload.clone());
    let sig = blocking(move || st.with_ws(&ws, |w| w.sign_upload(&p))).await?;
    Ok(format!("{payload}.{sig}"))
}

/// The claims of a ticket this service signed and that has not expired.
async fn redeem(state: &Arc<AppState>, ticket: &str) -> WsResult<Ticket> {
    let (payload, sig, claims) = ticket_parts(ticket)?;
    let now = (state.svc.clock)();
    if claims.exp <= now {
        return Err(WsError::denied("the upload ticket expired: upload again"));
    }
    if state.directory.uploads.lock().unwrap().get(&claims.nonce).is_some_and(|p| p.ticket == ticket) {
        return Ok(claims);
    }
    let (st, ws, p, g) = (state.clone(), claims.ws.clone(), payload.to_string(), sig.to_string());
    if !blocking(move || st.with_ws(&ws, |w| w.verify_upload(&p, &g))).await? {
        return Err(WsError::denied("not an upload ticket of this service"));
    }
    let mut uploads = state.directory.uploads.lock().unwrap();
    uploads.retain(|_, p| p.claims.exp > now);
    uploads.entry(claims.nonce.clone()).or_insert_with(|| Pending { ticket: ticket.to_string(), claims: claims.clone(), sessions: HashSet::new(), chunks: HashSet::new(), root: None });
    Ok(claims)
}

// ---- reading a directory ----

/// The folder a mounted directory names, still a folder of the owner's home. The service writes there as an
/// administrator of the file service, so the Workspace keeps it inside the owner's home itself (as the `zone` Source).
async fn mount_folder(state: &AppState, view: &DirView) -> WsResult<String> {
    let path = view.mount.clone().ok_or_else(|| WsError::invalid_op(format!("{} is not mounted on a folder", view.entity_id)))?;
    let segs = aiworkspace_core::types::zone_path_segments(&path)?;
    if segs[1] != view.owner {
        return Err(WsError::denied(format!("{path} is not in the home of this workspace's owner ({})", view.owner)));
    }
    inside_home(state, &path, "").await?;
    Ok(path)
}

/// `rel` under the folder `path` stays inside the owner's home, links included: checked on what exists of it.
async fn inside_home(state: &AppState, path: &str, rel: &str) -> WsResult<()> {
    if !rel.is_empty() {
        aiworkspace_core::types::check_member_name(rel)?;
    }
    let root = state.limits.zone_root.clone().ok_or_else(|| WsError::new(Code::DependencyUnavailable, "mounted directories are not available on this deployment"))?;
    let segs: Vec<String> = aiworkspace_core::types::zone_path_segments(path)?.into_iter().map(str::to_string).collect();
    let rel = rel.to_string();
    let (folder, shown) = (path.to_string(), path.to_string());
    blocking(move || {
        let home = root.join("home").join(&segs[1]);
        let folder_path = segs[2..].iter().fold(home.clone(), |p, s| p.join(s));
        let missing = |e: std::io::Error| WsError::new(Code::DependencyUnavailable, format!("{shown} cannot be read: {e}"));
        let (home, dir) = (home.canonicalize().map_err(missing)?, folder_path.canonicalize().map_err(missing)?);
        if !dir.starts_with(&home) || !dir.is_dir() {
            return Err(WsError::new(Code::DependencyUnavailable, format!("{folder} is not a folder of the owner's home")));
        }
        // the deepest part of `rel` that exists
        let mut target = rel.split('/').filter(|s| !s.is_empty()).fold(folder_path, |p, s| p.join(s));
        loop {
            if let Ok(real) = target.canonicalize() {
                if !real.starts_with(&dir) {
                    return Err(WsError::denied(format!("{rel} leads out of {folder}")));
                }
                return Ok(());
            }
            if !target.pop() {
                return Ok(());
            }
        }
    })
    .await
}

fn join(dir: &str, rel: &str) -> String {
    match (dir.is_empty(), rel.is_empty()) {
        (_, true) => dir.to_string(),
        (true, false) => rel.to_string(),
        _ => format!("{dir}/{rel}"),
    }
}

/// The file's place on disk, for reading its media facts.
fn disk_path(state: &AppState, path: &str) -> Option<std::path::PathBuf> {
    let root = state.limits.zone_root.clone()?;
    Some(path.trim_start_matches('/').split('/').fold(root, |p, s| p.join(s)))
}

fn media_facts(v: &Value) -> Value {
    let mut out = Map::new();
    for key in ["geo", "captured_at", "width", "height", "camera", "content"] {
        if let Some(x) = v.get(key).filter(|x| !x.is_null()) {
            out.insert(key.into(), x.clone());
        }
    }
    if let Some(ms) = v["duration_ms"].as_u64() {
        out.insert("duration_ms".into(), json!(ms));
    }
    Value::Object(out)
}

/// The entries of a mounted folder, its subfolders included, as directory members (at most [`MAX_LISTED`]).
async fn list_mounted(nfs: &Nfs, folder: &str) -> WsResult<(Map<String, Value>, bool)> {
    let session = nfs.session().await?;
    let result = async {
        let mut members = Map::new();
        let mut queue = VecDeque::from([String::new()]);
        while let Some(prefix) = queue.pop_front() {
            let mut cursor: Option<String> = None;
            loop {
                let mut args = json!({ "limit": 1000, "order": "name" });
                if let Some(c) = &cursor {
                    args["cursor"] = json!(c);
                }
                let page = session.read("list", Some(&join(folder, &prefix)), &["base", "ident"], args).await?;
                for e in page["entries"].as_array().into_iter().flatten() {
                    let Some(name) = e["name"].as_str() else { continue };
                    let rel = join(&prefix, name);
                    if aiworkspace_core::types::check_member_name(&rel).is_err() {
                        continue;
                    }
                    let (target, attrs) = (&e["target"], &e["target"]["attrs"]);
                    match target["kind"].as_str() {
                        Some("dir") => {
                            members.insert(rel.clone(), json!({ "kind": "folder" }));
                            queue.push_back(rel);
                        }
                        Some("file") => {
                            let media_type = name.rsplit_once('.').and_then(|(_, ext)| ndn_lib::media_type_from_extension(&ext.to_ascii_lowercase())).unwrap_or_else(|| "application/octet-stream".into());
                            let node_id = target["ref"]["node_id"].as_str().unwrap_or_default();
                            members.insert(rel, json!({ "kind": "file", "node_id": node_id, "etag": attrs["etag"], "size": attrs["size"], "mtime": attrs["mtime"], "full_hash": attrs["obj_id"], "media_type": media_type }));
                        }
                        // a symbolic link (`symlink`) and anything else is not followed out of the folder
                        _ => {}
                    }
                    if members.len() >= MAX_LISTED {
                        return Ok((members, true));
                    }
                }
                match page["next_cursor"].as_str() {
                    Some(c) if page["truncated"] == json!(true) => cursor = Some(c.to_string()),
                    _ => break,
                }
            }
        }
        Ok((members, false))
    }
    .await;
    session.close().await;
    result
}

/// The ratings of these items (`objs` or `ats`, in that order) as the file service answers them; a failure leaves them
/// unrated.
async fn ratings(nfs: &Nfs, key: &str, items: Vec<Value>) -> Vec<Value> {
    let Ok(session) = nfs.session().await else { return Vec::new() };
    let mut out = Vec::with_capacity(items.len());
    for part in items.chunks(1000) {
        match session.read("rating.get", None, &[], json!({ key: part })).await {
            Ok(r) => out.extend(r["items"].as_array().cloned().unwrap_or_default()),
            Err(e) => {
                log::warn!("rating.get: {e}");
                out.extend(part.iter().map(|_| Value::Null));
            }
        }
    }
    session.close().await;
    out
}

/// A member's rating as this Workspace shows it: the current members' only, the unrated counting [`DEFAULT_RATING`].
fn rating_summary(item: &Value, people: &BTreeSet<String>, caller: &Caller) -> Value {
    let mut shown = Map::new();
    for (rater, v) in item["ratings"].as_object().into_iter().flatten() {
        if people.contains(rater) {
            shown.insert(rater.clone(), v.clone());
        }
    }
    let count = shown.len();
    let sum = shown.values().filter_map(Value::as_u64).sum::<u64>();
    let avg = (count > 0).then(|| sum as f64 / count as f64);
    let total = sum + DEFAULT_RATING * (people.len() - count) as u64;
    let mine = item["ratings"].get(&caller.principal).cloned().unwrap_or(Value::Null);
    json!({ "total": total, "by": shown, "mine": mine, "avg":avg, "count":count })
}

/// `dir.list { workspace_id, entity_id }`: the directory's members as the caller sees them, each file with what its
/// content tells (`geo`, `captured_at`, `width`, `height`) and its rating here. A mounted directory lists its folder.
pub async fn list(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let (ws, entity) = (s(p, "workspace_id")?.to_string(), s(p, "entity_id")?.to_string());
    let (st, c, e) = (state.clone(), caller.clone(), entity.clone());
    let view = blocking(move || st.with_ws(&ws, |w| w.dir_view(&c, &e))).await?;
    let nfs = Nfs::open(state).await.ok();
    let (mut members, truncated, folder) = match &view.mount {
        None => (view.members.clone(), false, None),
        Some(_) => {
            let folder = mount_folder(state, &view).await?;
            let nfs = nfs.as_ref().ok_or_else(|| unavailable("not reachable"))?;
            let (members, truncated) = list_mounted(nfs, &folder).await?;
            (members, truncated, Some(folder))
        }
    };
    if p.get("names").is_some() {
        let names: HashSet<_> = crate::strings(p, "names")?.into_iter().collect();
        members.retain(|name, _| names.contains(name));
    }
    // who added what
    for (name, m) in members.iter_mut() {
        if let Some(by) = view.added_by(name) {
            m["added_by"] = json!(by);
        }
    }
    // what each file's content tells
    match &folder {
        None => {
            let ids: Vec<(String, String)> = members.iter().filter_map(|(n, m)| m["object_id"].as_str().map(|o| (n.clone(), o.to_string()))).collect();
            let st = state.clone();
            let facts: Vec<(String, Value)> = blocking(move || {
                let mut out = Vec::new();
                for (name, id) in ids {
                    let facts = file_facts(&st, &id);
                    out.push((name, facts));
                }
                Ok(out)
            })
            .await?;
            for (name, f) in facts {
                merge(&mut members[&name], &f);
            }
        }
        Some(folder) => {
            for (name, m) in members.iter_mut() {
                if m["kind"] != json!("file") {
                    continue;
                }
                let mt = m["media_type"].as_str().unwrap_or_default().to_string();
                if !(mt.starts_with("image/") || mt.starts_with("video/")) {
                    continue;
                }
                let key = (m["node_id"].as_str().unwrap_or_default().to_string(), m["etag"].as_str().unwrap_or_default().to_string());
                let known = state.directory.file_facts.lock().unwrap().get(&key).cloned();
                let facts = match known {
                    Some(f) => f,
                    None => {
                        let path = join(folder, name);
                        let f = match disk_path(state, &path) {
                            Some(disk) => media_facts(&json!(ndn_lib::probe_local_file_media_meta(&disk, name, Some(&mt)).await)),
                            None => json!({}),
                        };
                        let mut cache = state.directory.file_facts.lock().unwrap();
                        if cache.len() >= CACHE_MAX {
                            cache.clear();
                        }
                        cache.insert(key, f.clone());
                        f
                    }
                };
                merge(m, &facts);
            }
        }
    }
    let context = crate::photos::Context::load(state, caller, p, &view).await?;
    for (name, m) in &mut members {
        if m["kind"] != "file" { continue; }
        m["rev"] = json!(view.revs.get(&format!("m:{name}")).copied().unwrap_or(0));
        if let Some(link) = view.links.get(name) {
            m["link"] = link.clone();
        }
        if folder.is_some() {
            m["object_id"] = json!(m["full_hash"].as_str().or(m["node_id"].as_str()));
            if let Some(ms) = m["mtime"].as_i64() {
                m["added_at"] = json!(format_utc_ms(ms));
            }
        }
        m["rating"] = rating_summary(&Value::Null, &view.people, caller);
        context.enrich(m);
        m.as_object_mut().unwrap().remove("content");
    }
    // ratings: the content's, shared with Files and other Workspaces (Q3); the current members' only
    if let Some(nfs) = &nfs {
        let (key, names, items): (&str, Vec<String>, Vec<Value>) = match &folder {
            None => {
                let pairs: Vec<(String, Value)> = members.iter().filter_map(|(n, m)| m["object_id"].as_str().map(|o| (n.clone(), json!(o)))).collect();
                let (names, items) = pairs.into_iter().unzip();
                ("objs", names, items)
            }
            Some(folder) => {
                let pairs: Vec<(String, Value)> = members.iter().filter(|(_, m)| m["kind"] == json!("file")).map(|(n, _)| (n.clone(), json!({ "path": join(folder, n) }))).collect();
                let (names, items) = pairs.into_iter().unzip();
                ("ats", names, items)
            }
        };
        if !items.is_empty() {
            let answers = ratings(nfs, key, items).await;
            for (name, item) in names.iter().zip(answers.iter()) {
                if item.get("ratings").is_some() {
                    members[name]["rating"] = rating_summary(item, &view.people, caller);
                }
            }
        }
    }
    Ok(json!({ "ok": true, "entity_id": entity, "mount": view.mount, "members": members, "truncated": truncated,
        "photo_comments": view.mount.is_none(),
               "places":context.places, "items":context.items, "raters": view.people.len(), "can": { "update": view.can_update, "append": view.can_append } }))
}

fn merge(member: &mut Value, facts: &Value) {
    for (k, v) in facts.as_object().into_iter().flatten() {
        member[k] = v.clone();
    }
}

// ---- uploading ----

fn file_facts(state: &AppState, id: &str) -> Value {
    use aiworkspace_core::materialize::ObjectSource;
    if let Some(f) = state.directory.object_facts.lock().unwrap().get(id).cloned() { return f; }
    let Some(v) = state.svc.objects.get_object(id).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return json!({}) };
    let facts = media_facts(&v);
    let mut cache = state.directory.object_facts.lock().unwrap();
    if cache.len() >= CACHE_MAX { cache.clear(); }
    cache.insert(id.into(), facts.clone());
    facts
}

fn duplicate(state: &AppState, members: &Map<String, Value>, oid: &str, content: Option<&str>, size: u64) -> Option<Value> {
    for (name, member) in members {
        if member["kind"] != "file" {
            continue;
        }
        let Some(id) = member["object_id"].as_str() else { continue };
        if id == oid || (member["size"] == size && content.is_some_and(|hash| file_facts(state, id)["content"] == hash)) {
            return Some(json!({ "ok": true, "already": name, "name": name, "object_id": id }));
        }
    }
    None
}

async fn mounted_duplicate(nfs: &Nfs, folder: &str, files: &Map<String, Value>, ticket: &Ticket) -> Option<Value> {
    let content = ticket.content.as_deref()?;
    if ticket.size > ndn_lib::CHUNK_DEFAULT_SIZE {
        return None;
    }
    let (names, paths): (Vec<_>, Vec<_>) = files.iter()
        .filter(|(_, m)| m["kind"] == "file" && m["size"] == ticket.size)
        .map(|(name, _)| (name, json!({ "path": join(folder, name) })))
        .unzip();
    if paths.is_empty() {
        return None;
    }
    let items = ratings(nfs, "ats", paths).await;
    let (name, _) = names.into_iter().zip(items).find(|(_, item)| item["anchor"] == content)?;
    Some(json!({ "ok": true, "already": name, "name": name }))
}

fn free_name(members: &Map<String,Value>, name: &str) -> WsResult<String> {
    let (prefix,leaf) = split(name);
    let (stem,ext) = match leaf.rfind('.') { Some(i) if i>0 => leaf.split_at(i), _ => (leaf.as_str(),"") };
    for n in 1..=MAX_LISTED+1 {
        let candidate = if n==1 { name.into() } else {
            let suffix = format!(" ({n}){ext}");
            let room = 255usize.saturating_sub(prefix.len() + usize::from(!prefix.is_empty()) + suffix.len());
            if room == 0 { return Err(WsError::limit("no room for a numbered name")); }
            join(&prefix, &format!("{}{suffix}",&stem[..stem.floor_char_boundary(room.min(stem.len()))]))
        };
        if !members.contains_key(&candidate) && !members.keys().any(|k| k.strip_prefix(&candidate).is_some_and(|tail| tail.starts_with('/'))) {
            return Ok(candidate);
        }
    }
    Err(WsError::limit("directory full"))
}

/// `asset.begin_upload { workspace_id, entity_id, name, size, media_type? }`: a ticket for one file into a directory —
/// `append` (or `update`) on it, and replacing what holds the name now is the caller's to do (§3.1). `endpoint` is the
/// base an NDM upload (websdk `ensureUploaded`) or, for a mounted directory, a tus upload (`<endpoint>/nfs`) is sent to.
pub async fn begin_upload(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let (ws, entity, name) = (s(p, "workspace_id")?.to_string(), s(p, "entity_id")?.to_string(), s(p, "name")?.to_string());
    let size = p.get("size").and_then(Value::as_u64).ok_or_else(|| WsError::invalid_op("size must be a whole number of bytes"))?;
    let media_type = p.get("media_type").and_then(Value::as_str).unwrap_or_default();
    let max = if media_type.starts_with("audio/") || media_type.starts_with("video/") { state.limits.max_media_bytes } else { state.limits.max_asset_bytes };
    if size > max {
        return Err(WsError::limit(format!("files of this kind are limited to {max} bytes")));
    }
    let (st, c, e, n) = (state.clone(), caller.clone(), entity.clone(), name.clone());
    let replace = p["replace"] == true;
    let content = p["content"].as_str().filter(|s| s.len() <= 128).map(str::to_string);
    let oid = p["object_id"].as_str().unwrap_or("").to_string();
    let hash = content.clone();
    let (view,already) = blocking(move || st.with_ws(&ws, |w| {
        let v = w.dir_for_upload(&c, &e, &n, replace)?;
        let duplicate = duplicate(&st, &v.members, &oid, hash.as_deref(), size);
        Ok((v,duplicate))
    })).await?;
    if let Some(existing) = already { return Ok(existing); }
    let ws = s(p, "workspace_id")?.to_string();
    let now = (state.svc.clock)();
    let mut claims = Ticket { ws, entity, principal: caller.principal.clone(), name: name.clone(), max, exp: now + TICKET_TTL_MS, nonce: random_id("up"), mode: "ndm".into(), nfs: None, replace, content, size };
    if view.mount.is_some() {
        let folder = mount_folder(state, &view).await?;
        let nfs = Nfs::open(state).await?;
        let (files, truncated) = list_mounted(&nfs, &folder).await?;
        if truncated { return Err(WsError::limit("mounted directory too large")); }
        if let Some(existing) = mounted_duplicate(&nfs, &folder, &files, &claims).await {
            return Ok(existing);
        }
        let name = if replace { name } else { free_name(&files, &name)? };
        claims.name = name.clone();
        inside_home(state, &folder, &name).await?;
        let (prefix, leaf) = name.rsplit_once('/').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_else(|| (String::new(), name.clone()));
        let dir = join(&folder, &prefix);
        let session = nfs.session().await?;
        let opened = async {
            let parent = session.read("stat", Some(&dir), &["base", "ident"], json!({})).await?;
            if parent["kind"] != json!("dir") {
                return Err(WsError::invalid_op(format!("{prefix} is not a folder")));
            }
            session.write("open_write", None, json!({ "parent_ref": parent["ref"], "name": leaf, "size": size })).await
        }
        .await;
        let opened = match opened {
            Ok(o) => o,
            Err(e) => {
                session.close().await;
                return Err(e);
            }
        };
        let target = opened["target"]["name"].as_str().unwrap_or(&leaf).to_string();
        let replace = opened["target"]["exists"] == json!(true);
        if replace && (!claims.replace || !view.may_change(caller, &join(&prefix, &target))) {
            let _ = session.write("abort_write", None, json!({ "lease_id": opened["lease"]["lease_id"] })).await;
            session.close().await;
            return Err(WsError::denied(format!("{name} was added by someone else: replacing it needs update")).with_data(json!({ "name": name })));
        }
        claims.mode = "nfs".into();
        claims.nfs = Some(NfsWrite {
            session: session.id.clone(),
            lease: opened["lease"]["lease_id"].as_str().unwrap_or_default().to_string(),
            fb: opened["fb_handle"].as_str().ok_or_else(|| unavailable("open_write gave no upload handle"))?.to_string(),
            dir,
            leaf,
            prefix,
            replace,
        });
    }
    let ticket = issue(state, &claims).await?;
    Ok(json!({ "ok": true, "ticket": ticket, "endpoint": format!("{HTTP_PATH}/upload/{ticket}"), "mode": claims.mode, "max_bytes": max,
               "expires_at": format_utc_ms(claims.exp) }))
}

/// A file that arrived whole, to be written into its directory.
struct Arrived {
    caller: Caller,
    claims: Ticket,
    root: String,
    size: u64,
    link: Option<Value>,
    answer: tokio::sync::oneshot::Sender<WsResult<Value>>,
}

/// Every Commit writes the whole directory into the history, so the files that arrive while one is being written go
/// together in the next (内核性能 H3): nobody waits for a file to come, and the answer is each file's own.
async fn write_with_others(state: &Arc<AppState>, caller: &Caller, claims: Ticket, root: String, size: u64, link: Option<Value>) -> WsResult<Value> {
    let (answer, answered) = tokio::sync::oneshot::channel();
    let directory = (claims.ws.clone(), claims.entity.clone());
    let writing = {
        let mut arrived = state.directory.arrived.lock().unwrap();
        let writing = arrived.contains_key(&directory);
        arrived.entry(directory.clone()).or_default().push(Arrived { caller: caller.clone(), claims, root, size, link, answer });
        writing
    };
    if !writing {
        tokio::spawn(write_arrived(state.clone(), directory));
    }
    answered.await.map_err(|_| WsError::io("the directory was not written"))?
}

async fn write_arrived(state: Arc<AppState>, directory: (String, String)) {
    loop {
        let files = {
            let mut arrived = state.directory.arrived.lock().unwrap();
            let waiting = arrived.remove(&directory).unwrap_or_default();
            let Some(caller) = waiting.first().map(|f| f.caller.clone()) else { return };
            let (mut files, mut rest) = (Vec::new(), Vec::new());
            for f in waiting {
                if files.len() < MAX_FILES_A_COMMIT && f.caller == caller { files.push(f) } else { rest.push(f) }
            }
            // the entry says a writer is at work, also when nobody waits
            arrived.insert(directory.clone(), rest);
            files
        };
        let (st, ws) = (state.clone(), directory.0.clone());
        let written = blocking(move || {
            let answers = st.with_ws(&ws, |w| {
                Ok(match add_files(&st, w, &files) {
                    Err(_) if files.len() > 1 => files.iter().map(|f| add_files(&st, w, std::slice::from_ref(f)).and_then(|mut a| a.remove(0))).collect(),
                    Err(e) => vec![Err(e)],
                    Ok(answers) => answers,
                })
            });
            let answers = answers.unwrap_or_else(|e| files.iter().map(|_| Err(e.clone())).collect::<Vec<_>>());
            for (f, a) in files.into_iter().zip(answers) {
                let _ = f.answer.send(a);
            }
            Ok(())
        });
        if let Err(e) = written.await {
            log::error!("uploads into {}/{}: {e}", directory.0, directory.1);
        }
    }
}

/// `files` (of one caller, for one directory) added in one Commit: each file's own answer, or `Err` when none was added.
fn add_files(state: &AppState, w: &mut aiworkspace_store::Workspace, files: &[Arrived]) -> WsResult<Vec<WsResult<Value>>> {
    let (caller, entity) = (&files[0].caller, &files[0].claims.entity);
    let mut view = w.dir_view(caller, entity)?;
    if view.mount.is_some() {
        return Err(WsError::invalid_op("directory was mounted during upload"));
    }
    let mut adding = Vec::new();
    // `None`: it goes into the Commit
    let mut answers: Vec<Option<WsResult<Value>>> = Vec::new();
    for f in files {
        let facts = file_facts(state, &f.root);
        let name = view.check_upload(caller, &f.claims.name, f.claims.replace).and_then(|_| {
            if let Some(existing) = duplicate(state, &view.members, &f.root, facts["content"].as_str(), f.size) {
                return Ok(Err(existing));
            }
            if f.claims.replace { Ok(Ok(f.claims.name.clone())) } else { free_name(&view.members, &f.claims.name).map(Ok) }
        });
        let name = match name {
            Ok(Ok(name)) => name,
            Ok(Err(existing)) => {
                answers.push(Some(Ok(existing)));
                continue;
            }
            Err(e) => {
                answers.push(Some(Err(e)));
                continue;
            }
        };
        let link = f.link.clone().map(|mut l| {
            if !facts["geo"].is_null() {
                if let Some(o) = l.as_object_mut() { o.remove("geo"); }
            }
            l
        }).filter(|l| l != &json!({}));
        view.members.insert(name.clone(), json!({ "kind": "file", "object_id": f.root, "size": f.size }));
        adding.push(DirUpload { name, object_id: f.root.clone(), link });
        answers.push(None);
    }
    let names: Vec<String> = adding.iter().map(|f| f.name.clone()).collect();
    let added = w.finish_dir_uploads(caller, entity, adding, (state.limits.max_asset_bytes, state.limits.max_media_bytes))?;
    let failed: HashMap<&str, WsError> = names.iter().zip(&added).filter_map(|(n, a)| Some((n.as_str(), a.as_ref().err()?.clone()))).collect();
    let mut added = added.iter().cloned();
    Ok(answers
        .into_iter()
        .map(|a| match a {
            // the same file as one of this Commit that was not added after all
            Some(Ok(v)) if v["already"].as_str().is_some_and(|n| failed.contains_key(n)) => Err(failed[v["already"].as_str().unwrap()].clone()),
            Some(a) => a,
            None => added.next().expect("an answer per file"),
        })
        .collect())
}

pub async fn finish_upload(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let ticket = s(p, "ticket")?;
    let claims = redeem(state, ticket).await?;
    if claims.principal != caller.principal || claims.ws != s(p, "workspace_id")? {
        return Err(WsError::denied("this upload ticket is someone else's"));
    }
    match claims.nfs.clone() {
        None => {
            let root = state.directory.uploads.lock().unwrap().get(&claims.nonce).and_then(|p| p.root.clone());
            let (root, size) = root.ok_or_else(|| WsError::invalid_op("the upload is not finished: nothing was registered with this ticket"))?;
            let link = p.get("link").cloned();
            write_with_others(state, caller, claims, root, size, link).await
        }
        Some(w) => {
            let _guard = state.directory.mounted_commit.lock().await;
            let link = p.get("link").filter(|l| !l.is_null()).cloned();
            if let Some(l) = link.as_ref() {
                aiworkspace_core::types::validate_photo_link(l)?;
                let (st, c, ws, l) = (state.clone(), caller.clone(), claims.ws.clone(), l.clone());
                blocking(move || st.with_ws(&ws, |w| {
                    for r in ["place", "item"].into_iter().filter_map(|key| l.get(key)) {
                        let rows = w.table_rows(&c, s(r,"entity_id")?, 10000)?;
                        if !rows.iter().any(|row| row["record_id"] == r["selector"]["record_id"]) {
                            return Err(WsError::not_found("missing linked record"));
                        }
                    }
                    Ok(())
                })).await?;
            }
            let (view, folder) = mounted(state, &json!({"workspace_id":claims.ws,"entity_id":claims.entity}), caller).await?;
            if !view.can_append || join(&folder, &w.prefix) != w.dir || (w.replace && !view.may_change(caller,&claims.name)) {
                return Err(WsError::denied("mount or write access changed"));
            }
            inside_home(state,&folder,&claims.name).await?;
            let nfs = Nfs::open(state).await?;
            let session = nfs.resume(&w.session, 1);
            if claims.content.is_some() {
                let (files, _) = list_mounted(&nfs, &folder).await?;
                if let Some(existing) = mounted_duplicate(&nfs, &folder, &files, &claims).await {
                    let _ = session.write("abort_write",None,json!({"lease_id":w.lease})).await;
                    session.close().await;
                    return Ok(existing);
                }
            }
            let args = |lease: bool| {
                let mut a = json!({ "name": w.leaf, "fb_handle": w.fb, "overwrite": w.replace });
                if lease {
                    a["lease_id"] = json!(w.lease);
                }
                a
            };
            let committed = match session.write("commit_file", Some(&w.dir), args(true)).await {
                // a long upload outlived its lease (10 minutes): the file is committed without it
                Err(e) if nfs_code(&e).as_deref() == Some("LEASE_CONFLICT") => session.write("commit_file", Some(&w.dir), args(false)).await,
                other => other,
            };
            session.close().await;
            let committed = committed?;
            let name = join(&w.prefix, committed["name"].as_str().unwrap_or(&w.leaf));
            let (st, c, ws, entity, n) = (state.clone(), caller.clone(), claims.ws.clone(), claims.entity.clone(), name.clone());
            blocking(move || st.with_ws(&ws, |x| x.record_mount_upload(&c, &entity, &[(n, Some(c.principal.clone()))], link, None))).await?;
            state.directory.uploads.lock().unwrap().remove(&claims.nonce);
            Ok(json!({ "ok": true, "name": name, "size": committed["obj"]["size"], "node_id": committed["ref"]["node_id"] }))
        }
    }
}

fn tus_error(status: StatusCode, message: &str) -> Response {
    (status, [(HeaderName::from_static("tus-resumable"), "1.0.0")], axum::Json(json!({ "error": message }))).into_response()
}

const TUS_HEADERS: [&str; 7] = ["tus-resumable", "upload-offset", "upload-length", "upload-expires", "ndm-upload-id", "ndm-chunk-status", "ndm-chunk-object-id"];

/// `ANY /kapi/aiworkspace/upload/<ticket>/<rest>`: an upload the ticket allows, forwarded to the file service as the
/// service. `rest` is what the uploader asks of NDM (`ndm/v1/uploads`, `ndm/v1/uploads/<id>`, `ndm/v1/import/finalize`)
/// or, for a mounted directory, `nfs` (the tus upload of the file).
pub async fn upload_route(State(state): State<Arc<AppState>>, Path((ticket, rest)): Path<(String, String)>, req: Request) -> Response {
    let claims = match redeem(&state, &ticket).await {
        Ok(c) => c,
        Err(e) => return tus_error(StatusCode::FORBIDDEN, &e.detail),
    };
    let nfs = match Nfs::open(&state).await {
        Ok(n) => n,
        Err(e) => return tus_error(StatusCode::SERVICE_UNAVAILABLE, &e.detail),
    };
    let method = effective_method(&req);
    match (claims.nfs.as_ref(), rest.as_str()) {
        (None, "ndm/v1/uploads") if method == Method::POST => ndm_create(&state, &nfs, &ticket, &claims, req).await,
        (None, r) if r.starts_with("ndm/v1/uploads/") => {
            let id = r.trim_start_matches("ndm/v1/uploads/").to_string();
            let known = state.directory.uploads.lock().unwrap().get(&claims.nonce).is_some_and(|p| p.sessions.contains(&id));
            if !known {
                return tus_error(StatusCode::NOT_FOUND, "unknown upload");
            }
            let response = forward(&nfs, req, &format!("/ndm/v1/uploads/{id}"), &["tus-resumable", "upload-offset", "content-type", "content-length", "x-http-method-override"]).await;
            note_chunk(&state, &claims, &response);
            response
        }
        // no dedupe through the service: it could read what the caller cannot
        (None, "ndm/v1/objects/lookup") => (StatusCode::NOT_FOUND, axum::Json(json!({ "error": "not_found", "message": "uploads through a workspace are not deduplicated" }))).into_response(),
        (None, "ndm/v1/import/finalize") if method == Method::POST => ndm_finalize(&state, &nfs, &claims, req).await,
        (Some(w), "nfs") if matches!(method, Method::PATCH | Method::HEAD) => {
            let fb = w.fb.clone();
            forward(&nfs, req, &format!("/nfs/v1/uploads/{fb}"), &["tus-resumable", "upload-offset", "content-type", "content-length"]).await
        }
        _ => tus_error(StatusCode::NOT_FOUND, "nothing to upload there"),
    }
}

fn effective_method(req: &Request) -> Method {
    match req.headers().get("x-http-method-override").and_then(|v| v.to_str().ok()) {
        Some(m) if req.method() == Method::POST => Method::from_bytes(m.to_ascii_uppercase().as_bytes()).unwrap_or(Method::POST),
        _ => req.method().clone(),
    }
}

/// The request, its listed headers and its body streamed, sent to `path` of the file service; its answer with the tus
/// headers (a `Location` made one of this route's).
async fn forward(nfs: &Nfs, req: Request, path: &str, headers: &[&str]) -> Response {
    let (parts, body) = req.into_parts();
    let mut out = nfs.request(parts.method.clone(), path);
    for h in headers {
        if let Some(v) = parts.headers.get(*h) {
            out = out.header(*h, v.clone());
        }
    }
    if matches!(parts.method, Method::PATCH | Method::POST | Method::PUT) {
        out = out.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    match out.send().await {
        Ok(resp) => relay(resp, None),
        Err(e) => tus_error(StatusCode::BAD_GATEWAY, &e.to_string()),
    }
}

fn relay(resp: reqwest::Response, location: Option<String>) -> Response {
    let mut out = Response::builder().status(resp.status());
    for h in TUS_HEADERS {
        if let Some(v) = resp.headers().get(h) {
            out = out.header(h, v.clone());
        }
    }
    if let Some(l) = location {
        out = out.header(header::LOCATION, l);
    }
    if let Some(v) = resp.headers().get(header::CONTENT_TYPE) {
        out = out.header(header::CONTENT_TYPE, v.clone());
    }
    out = out.header(header::CACHE_CONTROL, "no-store");
    out.body(Body::from_stream(resp.bytes_stream())).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// A chunk NDM stored for this ticket.
fn note_chunk(state: &AppState, claims: &Ticket, response: &Response) {
    let h = response.headers();
    if h.get("ndm-chunk-status").and_then(|v| v.to_str().ok()) == Some("completed") {
        if let Some(id) = h.get("ndm-chunk-object-id").and_then(|v| v.to_str().ok()).and_then(|v| ndn_lib::ObjId::new(v).ok()) {
            if let Some(p) = state.directory.uploads.lock().unwrap().get_mut(&claims.nonce) {
                p.chunks.insert(id.to_string());
            }
        }
    }
}

/// `POST …/ndm/v1/uploads`: one chunk's upload session, created as the service. Its path is made the ticket's own, so
/// no other upload finds it, and the chunk's claimed hash is dropped, so NDM takes the bytes instead of what it may have:
/// a ticket's FileObject holds only chunks sent with it.
async fn ndm_create(state: &Arc<AppState>, nfs: &Nfs, ticket: &str, claims: &Ticket, req: Request) -> Response {
    let headers = req.headers();
    let Some(size) = headers.get("upload-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()) else {
        return tus_error(StatusCode::BAD_REQUEST, "missing Upload-Length header");
    };
    if size > MAX_NDM_CHUNK || size > claims.max {
        return tus_error(StatusCode::PAYLOAD_TOO_LARGE, "the chunk is too large");
    }
    let raw = headers.get("upload-metadata").and_then(|v| v.to_str().ok()).unwrap_or_default();
    let mut metadata = Vec::new();
    let mut has_path = false;
    for pair in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once(' ').map(|(k, v)| (k, Some(v))).unwrap_or((pair, None));
        match key {
            "chunk_hash" => {}
            "logical_path" => {
                let decoded = value.and_then(|v| base64::engine::general_purpose::STANDARD.decode(v).ok()).and_then(|v| String::from_utf8(v).ok()).unwrap_or_default();
                let path = format!("aiws/{}/{decoded}", claims.nonce);
                metadata.push(format!("logical_path {}", base64::engine::general_purpose::STANDARD.encode(path)));
                has_path = true;
            }
            _ => metadata.push(pair.to_string()),
        }
    }
    if !has_path {
        return tus_error(StatusCode::BAD_REQUEST, "Upload-Metadata needs logical_path");
    }
    let mut out = nfs.request(Method::POST, "/ndm/v1/uploads").header("tus-resumable", "1.0.0").header("upload-length", size.to_string()).header("upload-metadata", metadata.join(","));
    if let Some(v) = headers.get("ndm-upload-id") {
        out = out.header("ndm-upload-id", v.clone());
    }
    let resp = match out.send().await {
        Ok(r) => r,
        Err(e) => return tus_error(StatusCode::BAD_GATEWAY, &e.to_string()),
    };
    let sid = resp.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()).and_then(|l| l.rsplit('/').next()).map(str::to_string);
    let location = sid.as_ref().map(|id| format!("{HTTP_PATH}/upload/{ticket}/ndm/v1/uploads/{id}"));
    if let Some(id) = &sid {
        if let Some(p) = state.directory.uploads.lock().unwrap().get_mut(&claims.nonce) {
            p.sessions.insert(id.clone());
        }
    }
    let response = relay(resp, location);
    note_chunk(state, claims, &response);
    response
}

/// The chunks a FileObject's content is made of, from the import manifest.
fn content_chunks(content: &str, objects: &[Value]) -> Result<Vec<String>, String> {
    let id = ndn_lib::ObjId::new(content).map_err(|e| format!("content: {e}"))?;
    if id.is_chunk() {
        return Ok(vec![id.to_string()]);
    }
    if !id.is_chunk_list() {
        return Err("the file's content is neither a chunk nor a chunk list".into());
    }
    let data = objects.iter().find(|o| o["obj_id"].as_str().and_then(|x| ndn_lib::ObjId::new(x).ok()).as_ref() == Some(&id)).and_then(|o| o["obj_data"].as_str()).ok_or("the chunk list is not in the manifest")?;
    let chunks: Vec<ndn_lib::ChunkId> = serde_json::from_str(data).map_err(|e| format!("chunk list: {e}"))?;
    let (actual, _) = ndn_lib::ChunkList::from_chunk_list(chunks.clone()).map_err(|e| e.to_string())?.gen_obj_id();
    if actual != id {
        return Err("the chunk list does not hash to its id".into());
    }
    Ok(chunks.iter().map(|c| c.to_obj_id().to_string()).collect())
}

/// `POST …/ndm/v1/import/finalize`: the ticket's one FileObject, of chunks sent with the ticket, registered as the
/// service; binding it is `asset.finish_upload`'s.
async fn ndm_finalize(state: &Arc<AppState>, nfs: &Nfs, claims: &Ticket, req: Request) -> Response {
    let refuse = |m: &str| (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "invalid_data", "message": m }))).into_response();
    let bytes = match axum::body::to_bytes(req.into_body(), MAX_MANIFEST_BYTES).await {
        Ok(b) => b,
        Err(_) => return refuse("the manifest is too large"),
    };
    let Ok(mut manifest) = serde_json::from_slice::<Value>(&bytes) else { return refuse("the manifest is not JSON") };
    if manifest.get("auto_bind").is_some_and(|v| !v.is_null()) {
        return refuse("an upload through a workspace is bound by asset.finish_upload");
    }
    let roots: Vec<String> = manifest["roots"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let [root] = roots.as_slice() else { return refuse("one file per upload") };
    let Ok(root_id) = ndn_lib::ObjId::new(root) else { return refuse("the root is not an object id") };
    if !root_id.is_file_object() {
        return refuse("the root must be a file");
    }
    let objects = manifest["objects"].as_array().cloned().unwrap_or_default();
    let Some(data) = objects.iter().find(|o| o["obj_id"].as_str().and_then(|x| ndn_lib::ObjId::new(x).ok()).as_ref() == Some(&root_id)).and_then(|o| o["obj_data"].as_str()) else {
        return refuse("the file object is not in the manifest");
    };
    if ndn_lib::verify_named_object_from_str(&root_id, data).is_err() {
        return refuse("the file object does not hash to its id");
    }
    let Ok(file) = serde_json::from_str::<ndn_lib::FileObject>(data) else { return refuse("not a file object") };
    if file.size > claims.max {
        return (StatusCode::PAYLOAD_TOO_LARGE, axum::Json(json!({ "error": "payload_too_large", "message": format!("files of this kind are limited to {} bytes", claims.max) }))).into_response();
    }
    if !file.content.is_empty() {
        let chunks = match content_chunks(&file.content, &objects) {
            Ok(c) => c,
            Err(m) => return refuse(&m),
        };
        let sent = state.directory.uploads.lock().unwrap().get(&claims.nonce).map(|p| p.chunks.clone()).unwrap_or_default();
        if let Some(missing) = chunks.iter().find(|c| !sent.contains(*c)) {
            return (StatusCode::CONFLICT, axum::Json(json!({ "error": "missing_dependency", "message": format!("{missing} was not uploaded with this ticket") }))).into_response();
        }
    }
    manifest["qcid_links"] = json!([]);
    let resp = match nfs.request(Method::POST, "/ndm/v1/import/finalize").json(&manifest).send().await {
        Ok(r) => r,
        Err(e) => return (StatusCode::BAD_GATEWAY, axum::Json(json!({ "error": "unavailable", "message": e.to_string() }))).into_response(),
    };
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or_else(|_| json!({ "error": "unavailable", "message": "the file service answered no JSON" }));
    if status.is_success() && body["ready"] == json!(true) {
        if let Some(p) = state.directory.uploads.lock().unwrap().get_mut(&claims.nonce) {
            p.root = Some((root_id.to_string(), file.size));
        }
    }
    (status, axum::Json(body)).into_response()
}

// ---- mounted directories: changes ----

/// The mounted folder of `entity_id`, as `caller` sees it, and a file service session.
async fn mounted(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<(DirView, String)> {
    let (ws, entity) = (s(p, "workspace_id")?.to_string(), s(p, "entity_id")?.to_string());
    let (st, c) = (state.clone(), caller.clone());
    let view = blocking(move || st.with_ws(&ws, |w| w.dir_view(&c, &entity))).await?;
    let folder = mount_folder(state, &view).await?;
    Ok((view, folder))
}

async fn record(state: &Arc<AppState>, p: &Value, caller: &Caller, changes: Vec<(String, Option<String>)>) -> WsResult<()> {
    let (st, c, ws, entity) = (state.clone(), caller.clone(), s(p, "workspace_id")?.to_string(), s(p, "entity_id")?.to_string());
    let renamed = p["from"].as_str().zip(p["to"].as_str()).map(|(a,b)| (a.to_owned(), b.to_owned()));
    blocking(move || st.with_ws(&ws, |w| w.record_mount_upload(&c, &entity, &changes, None, renamed))).await
}

fn split(name: &str) -> (String, String) {
    name.rsplit_once('/').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_else(|| (String::new(), name.to_string()))
}

/// `dir.mount_remove { workspace_id, entity_id, name }`: deletes a file (or an empty folder) of the mounted folder — `update`,
/// or `append` and the caller added it; a folder with files in it needs `update`. The file is gone from the owner's
/// Files: undo does not bring it back.
pub async fn mount_remove(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let name = s(p, "name")?.to_string();
    let (view, folder) = mounted(state, p, caller).await?;
    if !view.may_change(caller, &name) {
        return Err(WsError::denied(format!("{name} was added by someone else: removing it needs update")).with_data(json!({ "name": name })));
    }
    inside_home(state, &folder, &name).await?;
    let (prefix, leaf) = split(&name);
    let nfs = Nfs::open(state).await?;
    let session = nfs.session().await?;
    let done = session.write("delete", Some(&join(&folder, &prefix)), json!({ "name": leaf, "recursive": view.can_update })).await;
    session.close().await;
    done?;
    let gone: Vec<(String, Option<String>)> = view.mount_uploads.keys().chain(view.links.keys()).filter(|k| **k == name || k.starts_with(&format!("{name}/"))).map(|k| (k.clone(), None)).collect();
    record(state, p, caller, gone).await?;
    Ok(json!({ "ok": true, "removed": name }))
}

/// `dir.mount_move { workspace_id, entity_id, from, to }`: renames or moves a file or folder inside the mounted folder,
/// judged as removing `from` (§3.1); who added it goes with it.
pub async fn mount_move(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let (from, to) = (s(p, "from")?.to_string(), s(p, "to")?.to_string());
    let (view, folder) = mounted(state, p, caller).await?;
    if !view.may_change(caller, &from) {
        return Err(WsError::denied(format!("{from} was added by someone else: moving it needs update")).with_data(json!({ "name": from })));
    }
    inside_home(state, &folder, &from).await?;
    inside_home(state, &folder, &to).await?;
    let ((fp, fl), (tp, tl)) = (split(&from), split(&to));
    let nfs = Nfs::open(state).await?;
    let session = nfs.session().await?;
    let moved = async {
        let (a, b) = (session.read("stat", Some(&join(&folder, &fp)), &["ident"], json!({})).await?, session.read("stat", Some(&join(&folder, &tp)), &["ident"], json!({})).await?);
        session.write("move", None, json!({ "from": { "parent_ref": a["ref"], "name": fl }, "to": { "parent_ref": b["ref"], "name": tl } })).await
    }
    .await;
    session.close().await;
    moved?;
    let mut changes = Vec::new();
    for (k, by) in &view.mount_uploads {
        let renamed = if *k == from { Some(to.clone()) } else { k.strip_prefix(&format!("{from}/")).map(|rest| format!("{to}/{rest}")) };
        if let Some(n) = renamed {
            changes.push((k.clone(), None));
            changes.push((n, by.as_str().map(str::to_string)));
        }
    }
    record(state, p, caller, changes).await?;
    Ok(json!({ "ok": true, "from": from, "to": to }))
}

/// `dir.mount_mkdir { workspace_id, entity_id, name }`: a folder in the mounted folder (`append` or `update`).
pub async fn mount_mkdir(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let name = s(p, "name")?.to_string();
    let (view, folder) = mounted(state, p, caller).await?;
    if !view.can_append {
        return Err(WsError::denied("adding to this directory needs append"));
    }
    inside_home(state, &folder, &name).await?;
    let nfs = Nfs::open(state).await?;
    let session = nfs.session().await?;
    let made = session.write("mkdir", Some(&join(&folder, &name)), json!({})).await;
    session.close().await;
    made?;
    if !view.mount_uploads.contains_key(&name) {
        record(state, p, caller, vec![(name.clone(), Some(caller.principal.clone()))]).await?;
    }
    Ok(json!({ "ok": true, "name": name }))
}

/// `dir.mount_put { workspace_id, entity_id, name, object_id }`: a file of this Workspace the caller reads (another
/// directory's, an asset) written into the mounted folder (`append` or `update`; an existing name is not replaced).
pub async fn mount_put(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let (name, object_id) = (s(p, "name")?.to_string(), s(p, "object_id")?.to_string());
    let (view, folder) = mounted(state, p, caller).await?;
    if !view.can_append {
        return Err(WsError::denied("adding to this directory needs append"));
    }
    let (st, c, ws, o) = (state.clone(), caller.clone(), s(p, "workspace_id")?.to_string(), object_id.clone());
    if !blocking(move || st.with_ws(&ws, |w| w.can_read_asset(&c, &o))).await? {
        return Err(WsError::not_found("asset not found"));
    }
    inside_home(state, &folder, &name).await?;
    let (prefix, leaf) = split(&name);
    let nfs = Nfs::open(state).await?;
    let session = nfs.session().await?;
    let put = session.write("commit_object", Some(&join(&folder, &prefix)), json!({ "name": leaf, "obj_id": object_id })).await;
    session.close().await;
    let put = put?;
    let written = join(&prefix, put["name"].as_str().unwrap_or(&leaf));
    record(state, p, caller, vec![(written.clone(), Some(caller.principal.clone()))]).await?;
    Ok(json!({ "ok": true, "name": written }))
}

// ---- ratings ----

/// `asset.rate { workspace_id, object_id, value }` or `{ workspace_id, entity_id, name, value }` (a file of a mounted
/// directory): the caller's 0–5 rating of a file it reads here, `null` to take it back. Kept by the file service on the
/// file's content (Q3), the caller its rater.
pub async fn rate(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    if !person(caller) {
        return Err(WsError::denied("ratings are given by signed-in people"));
    }
    let value = match p.get("value") {
        None => return Err(WsError::invalid_op("value required: 0–5, or null to take the rating back")),
        Some(Value::Null) => Value::Null,
        Some(v) => json!(v.as_u64().filter(|n| *n <= 5).ok_or_else(|| WsError::invalid_op("value must be a whole number from 0 to 5"))?),
    };
    let nfs = Nfs::open(state).await?;
    let (at, args) = match p.get("object_id").and_then(Value::as_str) {
        Some(object_id) => {
            let (st, c, ws, o) = (state.clone(), caller.clone(), s(p, "workspace_id")?.to_string(), object_id.to_string());
            if !blocking(move || st.with_ws(&ws, |w| w.can_read_asset(&c, &o))).await? {
                return Err(WsError::not_found("asset not found"));
            }
            (None, json!({ "obj": object_id, "value": value, "rater": caller.principal }))
        }
        None => {
            let name = s(p, "name")?.to_string();
            let (_, folder) = mounted(state, p, caller).await?;
            inside_home(state, &folder, &name).await?;
            (Some(join(&folder, &name)), json!({ "value": value, "rater": caller.principal }))
        }
    };
    let session = nfs.session().await?;
    let done = session.write("rating.set", at.as_deref(), args).await;
    session.close().await;
    let r = done?;
    let ws = s(p,"workspace_id")?.to_string();
    let events = if let Some(object) = p["object_id"].as_str() {
        let (st,w,c,id) = (state.clone(),ws.clone(),caller.clone(),object.to_string());
        blocking(move || st.with_ws(&w,|x| x.rated_files(&c,&id))).await.unwrap_or_default()
    } else { vec![json!({"entity_id":p["entity_id"],"names":[p["name"]]})] };
    {
        let mut ratings = state.directory.ratings.lock().unwrap();
        let tx = ratings.entry(ws).or_insert_with(|| tokio::sync::watch::channel(Default::default()).0);
        tx.send_modify(|log| {
            for mut event in events {
                event["type"] = json!("dir.rated");
                log.push_back((log.back().map_or(1,|x|x.0+1),event));
                if log.len()>256 { log.pop_front(); }
            }
        });
    }
    Ok(json!({ "ok": true, "mine": r["mine"] }))
}

// ---- reading files ----

/// `GET /kapi/aiworkspace/repr/<workspace_id>/<object_id>?edge=640`: a still of an asset the caller reads, made by the
/// file service (§3.3); 202 while it is being made.
pub async fn repr_route(State(state): State<Arc<AppState>>, Path((ws, object_id)): Path<(String, String)>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    let caller = match bearer(&state, &headers, "repr", Some(&ws)).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (st, c, o) = (state.clone(), caller.clone(), object_id.clone());
    let private = match blocking(move || st.with_ws(&ws, |w| {
        if !w.can_read_asset(&c, &o)? { return Err(WsError::not_found("asset not found")); }
        w.private_asset(&o)
    })).await {
        Ok(private) => private,
        Err(e) => return http_error(e, Some(&caller), "repr"),
    };
    let nfs = match Nfs::open(&state).await {
        Ok(n) => n,
        Err(e) => return http_error(e, Some(&caller), "repr"),
    };
    let r = rendition(&nfs, None, Some(json!({ "obj_id": object_id })), edge_of(&q)).await;
    let mut response = rendition_response(&nfs, r).await;
    if private {
        response.headers_mut().insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    }
    response
}

/// `GET /kapi/aiworkspace/mount/<workspace_id>/<entity_id>/<name>`: a file of a mounted directory the caller reads, by
/// Range; `?edge=` asks for a still of it instead.
pub async fn mount_route(State(state): State<Arc<AppState>>, Path((ws, entity, name)): Path<(String, String, String)>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    let caller = match bearer(&state, &headers, "mount", Some(&ws)).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let p = json!({ "workspace_id": ws, "entity_id": entity });
    let folder = match mounted(&state, &p, &caller).await {
        Ok((_, f)) => f,
        Err(e) => return http_error(e, Some(&caller), "mount"),
    };
    if let Err(e) = inside_home(&state, &folder, &name).await {
        return http_error(e, Some(&caller), "mount");
    }
    let nfs = match Nfs::open(&state).await {
        Ok(n) => n,
        Err(e) => return http_error(e, Some(&caller), "mount"),
    };
    let path = join(&folder, &name);
    if q.contains_key("edge") {
        let r = rendition(&nfs, Some(&path), None, edge_of(&q)).await;
        return rendition_response(&nfs, r).await;
    }
    let file = match stat_file(&nfs, &path).await {
        Ok(file) => file,
        Err(e) => return http_error(e, Some(&caller), "mount"),
    };
    stream_file(&nfs, &file.node_id, &name, &headers, &caller).await
}

#[derive(PartialEq)]
pub(crate) struct MountedFile {
    node_id: String,
    etag: String,
    pub size: u64,
}

async fn stat_file(nfs: &Nfs, path: &str) -> WsResult<MountedFile> {
    let session = nfs.session().await?;
    let info = session.read("stat", Some(path), &["base", "ident"], json!({})).await;
    session.close().await;
    let info = info?;
    if info["kind"] != "file" {
        return Err(WsError::not_found("not a file"));
    }
    let node_id = info["node_id"].as_str().or_else(|| info["ref"]["node_id"].as_str()).ok_or_else(|| unavailable("missing node id"))?;
    Ok(MountedFile {
        node_id: node_id.to_owned(),
        etag: info["etag"].as_str().unwrap_or_default().to_owned(),
        size: info["size"].as_u64().ok_or_else(|| unavailable("missing file size"))?,
    })
}

pub(crate) async fn mounted_export(state: &Arc<AppState>, caller: &Caller, p: &Value) -> WsResult<(Nfs, MountedFile)> {
    let (view, folder) = mounted(state, p, caller).await?;
    if !view.can_export {
        return Err(WsError::denied("downloading requires export"));
    }
    let name = s(p, "name")?;
    inside_home(state, &folder, name).await?;
    let nfs = Nfs::open(state).await?;
    let file = stat_file(&nfs, &join(&folder, name)).await?;
    Ok((nfs, file))
}

pub(crate) async fn download_mounted(state: &Arc<AppState>, caller: &Caller, p: &Value, granted: &MountedFile, headers: &HeaderMap) -> Response {
    match mounted_export(state, caller, p).await {
        Ok((nfs, file)) if file == *granted => stream_file(&nfs, &file.node_id, p["name"].as_str().unwrap_or_default(), headers, caller).await,
        Ok(_) => StatusCode::GONE.into_response(),
        Err(e) => http_error(e, Some(caller), "mount"),
    }
}

async fn stream_file(nfs: &Nfs, node_id: &str, name: &str, headers: &HeaderMap, caller: &Caller) -> Response {
    let mut req = nfs.request(Method::GET, &format!("/nfs/v1/read/{node_id}"));
    if let Some(r) = headers.get(header::RANGE) {
        req = req.header(header::RANGE, r.clone());
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => return http_error(unavailable(e), Some(caller), "mount"),
    };
    let media = name.rsplit_once('.').and_then(|(_, ext)| ndn_lib::media_type_from_extension(&ext.to_ascii_lowercase())).unwrap_or_else(|| "application/octet-stream".into());
    let mut out = Response::builder()
        .status(resp.status())
        .header(header::CONTENT_TYPE, crate::passive_type(&media))
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CACHE_CONTROL, "private, no-cache")
        .header(header::ACCEPT_RANGES, "bytes");
    for h in [header::CONTENT_LENGTH, header::CONTENT_RANGE, header::ETAG, header::LAST_MODIFIED] {
        if let Some(v) = resp.headers().get(&h) {
            out = out.header(h, v.clone());
        }
    }
    out.body(Body::from_stream(resp.bytes_stream())).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
