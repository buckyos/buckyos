//! The set of Workspaces of one deployment (design doc §4.1): a folder per
//! Workspace, no global database. The folder list *is* the catalogue.

use crate::export::{load_workspace, open_package, LoadSpec};
use crate::objects::ObjectStore;
use crate::urlsource::SourceRegistry;
use crate::docdb::db_err;
use crate::workspace::{random_id, require_workspace_storage, system_clock, Caller, Clock, FailPoint, Workspace};
use aiworkspace_core::value::format_utc_ms;
use rusqlite::{Connection, OptionalExtension};
use aiworkspace_core::access::Cap;
use aiworkspace_core::id::{is_prefixed_id, is_workspace_id, workspace_id, WORKSPACE_CODE_SPACE};
use aiworkspace_core::{Code, Deny, WsError, WsResult};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub type WsHandle = Arc<Mutex<Workspace>>;
type NameIndex = HashMap<(String, String), Vec<String>>;

pub struct Service {
    pub data_dir: PathBuf,
    pub objects: Arc<ObjectStore>,
    pub clock: Clock,
    pub sources: SourceRegistry,
    pub failpoint: Option<FailPoint>,
    /// Called for every Workspace this service opens (the server hooks its notifiers here).
    pub on_open: Option<Box<dyn Fn(&mut Workspace) + Send + Sync>>,
    /// Show locks of this deployment's Workspaces (third phase §8.1); in memory, a restart ends every show.
    pub show_locks: crate::show::ShowLocks,
    /// Logical bytes a Workspace may occupy (D19); `None` = no quota.
    pub quota: Option<u64>,
    /// Bytes a Workspace's Sources may fetch (D24); `None` = unlimited.
    pub traffic_quota: Option<u64>,
    /// Retention of history-only resources (D06), in milliseconds.
    pub history_retention_ms: i64,
    /// The presentation sessions of this deployment (第四期规划 §3): `sessions.sqlite` in the data folder.
    pub sessions: crate::session::registry::Sessions,
    /// How long an ended, unsaved session is kept (Q10).
    pub session_retention_ms: i64,
    /// What the service keeps per person across Workspaces (UI 框架 PRD K4, K6): `users.sqlite` in the data folder.
    pub users: crate::users::UserStore,
    open: Mutex<HashMap<String, WsHandle>>,
    /// Workspace ids handed out by [`Service::allocate_workspace_id`] whose folder is not in place yet.
    reserved: Mutex<HashSet<String>>,
    /// `(owner, name) → workspace id` of the named Workspaces (控件机制 TODO G9), built from the folders on first use. Its
    /// lock serializes a lookup with the creation that follows, so one name never makes two Workspaces.
    names: Mutex<Option<NameIndex>>,
}

/// A Workspace id this service will not hand out again until the lease is dropped — by then its folder exists
/// (or the creation failed). Keep it alive across the rename into place.
pub struct IdLease<'a> {
    pub id: String,
    svc: &'a Service,
}

impl Drop for IdLease<'_> {
    fn drop(&mut self) {
        self.svc.reserved.lock().unwrap().remove(&self.id);
    }
}

/// A deleted Workspace stays in `trash/`, its bindings kept, this long before the sweep releases them (D06).
pub const TRASH_RETENTION_MS: i64 = 30 * 24 * 3_600_000;

fn io(e: std::io::Error) -> WsError {
    WsError::io(e.to_string())
}

/// A folder in `trash/` that the sweep releases and removes after `TRASH_RETENTION_MS`. Other names never expire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashEntry<'a> {
    /// `<workspace id>-<ms>`: `ws.delete` moved the Workspace here at `at_ms`.
    Deleted { workspace_id: &'a str, at_ms: i64 },
    /// `restore_<random>`: the folder a restore replaced; it expires by its modification time.
    Replaced,
}

pub fn trash_entry(name: &str) -> Option<TrashEntry<'_>> {
    if is_prefixed_id("restore_", name) {
        return Some(TrashEntry::Replaced);
    }
    let (workspace_id, at) = name.rsplit_once('-')?;
    Some(TrashEntry::Deleted { workspace_id, at_ms: at.parse().ok()? })
}

impl Service {
    pub fn open(data_dir: &Path, objects: Arc<ObjectStore>) -> WsResult<Service> {
        Self::open_with_clock(data_dir, objects, system_clock())
    }

    pub fn open_with_clock(data_dir: &Path, objects: Arc<ObjectStore>, clock: Clock) -> WsResult<Service> {
        let root = data_dir.join("workspaces");
        std::fs::create_dir_all(&root).map_err(io)?;
        std::fs::create_dir_all(data_dir.join("trash")).map_err(io)?;
        for entry in std::fs::read_dir(&root).map_err(io)? {
            let entry = entry.map_err(io)?;
            if entry.file_name().to_string_lossy().starts_with(".tmp-") {
                let intent = std::fs::read(entry.path().join("restore-intent.json")).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
                if let Some(intent) = intent {
                    let workspace = intent["workspace_id"].as_str().unwrap_or_default();
                    let backup = intent["backup"].as_str().unwrap_or_default();
                    if is_workspace_id(workspace) && is_prefixed_id("restore_", backup)
                        && !root.join(workspace).exists() && data_dir.join("trash").join(backup).is_dir() {
                        std::fs::rename(entry.path(), root.join(workspace)).map_err(io)?;
                        let _ = std::fs::remove_file(root.join(workspace).join("restore-intent.json"));
                        continue;
                    }
                }
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        let svc = Service {
            data_dir: data_dir.to_path_buf(),
            objects,
            clock,
            sources: SourceRegistry::default(),
            failpoint: None,
            on_open: None,
            show_locks: Default::default(),
            quota: None,
            traffic_quota: None,
            history_retention_ms: crate::workspace::HISTORY_RETENTION_MS,
            sessions: crate::session::registry::Sessions::open(&data_dir.join("sessions.sqlite"))?,
            session_retention_ms: crate::session::DEFAULT_RETENTION_MS,
            users: crate::users::UserStore::open(&data_dir.join("users.sqlite"))?,
            open: Mutex::new(HashMap::new()),
            reserved: Mutex::new(HashSet::new()),
            names: Mutex::new(None),
        };
        // no connection survived a restart
        svc.sessions.all_offline()?;
        svc.drop_stale_clones()?;
        svc.mark_interrupted_runs()?;
        Ok(svc)
    }

    /// Service start (D15): no worker survived, so every run a worker owned is `interrupted` now — before
    /// anyone asks `proc.list` — and never restarted on its own. `applying` runs are reconciled through their
    /// idempotency record when they are next read.
    fn mark_interrupted_runs(&self) -> WsResult<()> {
        for id in self.workspace_ids()? {
            let dir = self.ws_dir(&id);
            let opened = (|| {
                let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
                let doc = Connection::open_with_flags(dir.join("doc.sqlite"), flags).map_err(db_err)?;
                let local = Connection::open_with_flags(dir.join("local.sqlite"), flags).map_err(db_err)?;
                require_workspace_storage(&doc, &local)?;
                Ok::<_, WsError>(local)
            })();
            let local = match opened {
                Ok(local) => local,
                Err(e) => {
                    log::error!("workspace {id}: {e}");
                    continue;
                }
            };
            let states = crate::wish::runs::active_states_sql().replace("'applying'", "''");
            let mut st = local.prepare(&format!("SELECT run_id, result_json FROM runs WHERE state IN ({states})")).map_err(db_err)?;
            let rows: Vec<(String, Option<String>)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
            drop(st);
            for (run_id, result) in rows {
                let mut detail: Value = result.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({}));
                detail["error"] = json!({ "code": "INTERRUPTED", "detail": "The service restarted during the run; it does not restart automatically" });
                local
                    .execute("UPDATE runs SET state = 'interrupted', result_json = ?2, updated_at = ?3 WHERE run_id = ?1", rusqlite::params![run_id, detail.to_string(), format_utc_ms((self.clock)())])
                    .map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// The periodic release (D06), hourly: every Workspace unbinds its expired staged uploads and history-only
    /// assets past their retention and drops the history before it; a folder in `trash/` older than `TRASH_RETENTION_MS` releases its bindings
    /// and goes. What the buckets no longer hold the named store reclaims. One that fails is logged, counted in `failed`
    /// and tried again the next hour; the others are swept all the same.
    pub fn sweep(&self) -> WsResult<Value> {
        let now = (self.clock)();
        let (mut workspaces, mut staged, mut history, mut truncated, mut failed) = (0, 0, 0, 0, 0);
        for id in self.workspace_ids()? {
            let Some(handle) = self.listed_workspace(&id) else { continue };
            let released = handle.lock().unwrap().release_expired();
            let released = match released {
                Ok(r) => r,
                Err(e) => {
                    log::warn!("sweep of {id}: {e}");
                    failed += 1;
                    continue;
                }
            };
            staged += released["staged"].as_u64().unwrap_or(0);
            history += released["history"].as_u64().unwrap_or(0);
            truncated += released["truncated"].as_u64().unwrap_or(0);
            workspaces += 1;
        }
        let mut trashed = 0;
        for entry in std::fs::read_dir(self.data_dir.join("trash")).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name().to_string_lossy().to_string();
            let modified = entry.metadata().ok().and_then(|m| m.modified().ok()).map(|t| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0));
            let expired = match trash_entry(&name) {
                Some(TrashEntry::Deleted { at_ms, .. }) => now - at_ms > TRASH_RETENTION_MS,
                Some(TrashEntry::Replaced) => modified.is_some_and(|t| now - t > TRASH_RETENTION_MS),
                None => false,
            };
            if expired {
                if let Err(e) = self.release_folder(&entry.path()) {
                    log::warn!("sweep of trash/{name}: {e}");
                    failed += 1;
                    continue;
                }
                let _ = std::fs::remove_dir_all(entry.path());
                trashed += 1;
            }
        }
        Ok(json!({ "ok": true, "workspaces": workspaces, "staged": staged, "history": history, "truncated": truncated, "trash_dropped": trashed, "failed": failed }))
    }

    /// Unbind what a folder that goes for good (trash, a show clone, a failed import) holds under its own key
    /// prefix, except what the live Workspace of the same id still holds.
    pub(crate) fn release_folder(&self, dir: &Path) -> WsResult<()> {
        let folder = match Workspace::open(dir, self.objects.clone(), self.clock.clone()) {
            Ok(folder) => folder,
            Err(e) if e.code == Code::NotFound => return Ok(()),
            Err(e) => {
                log::error!("release bindings of {}: {e}", dir.display());
                return Ok(());
            }
        };
        let held = folder.held_keys()?;
        let live = match self.ws_dir(&folder.workspace_id) {
            path if path != dir && path.exists() => self.workspace(&folder.workspace_id)?.lock().unwrap().held_keys()?,
            _ => Default::default(),
        };
        for (name, key) in held {
            if folder.own_key(&key) && !live.contains(&(name.clone(), key.clone())) {
                self.objects.unbind(&folder.bucket(&name)?, &key)?;
            }
        }
        Ok(())
    }

    pub(crate) fn ws_dir(&self, id: &str) -> PathBuf {
        self.data_dir.join("workspaces").join(id)
    }

    /// Drop a folder that never became a Workspace (a failed import or clone), its bindings with it.
    pub(crate) fn discard(&self, dir: &Path) {
        if let Err(e) = self.release_folder(dir) {
            log::warn!("release bindings of {}: {e}", dir.display());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A fresh Workspace id: `ws_<YYMM><code>` for the current month, the code drawn at random and advanced by one
    /// (wrapping) past every code in use — the folder exists or another creation holds it. A month's 36⁴ codes
    /// exhausted is `ID_CONFLICT`.
    pub fn allocate_workspace_id(&self) -> WsResult<IdLease<'_>> {
        let now = (self.clock)();
        let mut reserved = self.reserved.lock().unwrap();
        let start = rand::random::<u32>() % WORKSPACE_CODE_SPACE;
        for step in 0..WORKSPACE_CODE_SPACE {
            let id = workspace_id(now, (start + step) % WORKSPACE_CODE_SPACE);
            if reserved.contains(&id) || self.ws_dir(&id).exists() {
                continue;
            }
            reserved.insert(id.clone());
            return Ok(IdLease { id, svc: self });
        }
        Err(WsError::sub(Code::InvalidOperation, "ID_CONFLICT", "no workspace id is free this month"))
    }

    pub(crate) fn tmp_dir(&self) -> PathBuf {
        self.data_dir.join("workspaces").join(format!(".tmp-{}", random_id("")))
    }

    fn configure(&self, ws: &mut Workspace) {
        ws.failpoint = self.failpoint.clone();
        ws.show_locks = Some(self.show_locks.clone());
        ws.quota = self.quota;
        ws.traffic_quota = self.traffic_quota;
        ws.history_retention_ms = self.history_retention_ms;
        if let Some(hook) = &self.on_open {
            hook(ws);
        }
    }

    /// The single writer of a Workspace. Opens the folder on first use.
    pub fn workspace(&self, id: &str) -> WsResult<WsHandle> {
        if !is_workspace_id(id) {
            return Err(WsError::not_found("workspace not found"));
        }
        let mut open = self.open.lock().unwrap();
        if let Some(handle) = open.get(id) {
            return Ok(handle.clone());
        }
        let mut ws = Workspace::open(&self.ws_dir(id), self.objects.clone(), self.clock.clone())?;
        self.configure(&mut ws);
        let handle = Arc::new(Mutex::new(ws));
        open.insert(id.to_string(), handle.clone());
        Ok(handle)
    }

    /// A Workspace of a pass over every folder: one that does not open is logged and passed over.
    fn listed_workspace(&self, id: &str) -> Option<WsHandle> {
        self.workspace(id).map_err(|e| log::error!("workspace {id}: {e}")).ok()
    }

    /// Release the writer of an idle Workspace (its WAL is checkpointed on close).
    pub fn close(&self, id: &str) {
        self.open.lock().unwrap().remove(id);
    }

    pub fn is_current_workspace(&self, id: &str, handle: &WsHandle) -> bool {
        self.open.lock().unwrap().get(id).is_some_and(|current| Arc::ptr_eq(current, handle))
    }

    /// `ws.create`: built under a temporary name, renamed into place when complete.
    pub fn create_workspace(&self, caller: &Caller, title: &str, workspace_id: Option<&str>) -> WsResult<Value> {
        self.create_workspace_with(caller, title, workspace_id, None)
    }

    /// `ws.create { name? }`: a name already used by one of the caller's Workspaces is `NAME_CONFLICT`.
    pub fn create_workspace_with(&self, caller: &Caller, title: &str, workspace_id: Option<&str>, name: Option<&str>) -> WsResult<Value> {
        let Some(name) = name else { return self.create_folder(caller, title, workspace_id, None) };
        let key = named_key(caller, name)?;
        let mut names = self.names.lock().unwrap();
        let index = self.name_index(&mut names)?;
        if let Some(info) = self.named_workspace(caller, name, index.get(&key).map(Vec::as_slice))? {
            return Err(WsError::sub(Code::InvalidOperation, "NAME_CONFLICT", format!("a workspace named {name} already exists"))
                .with_data(json!({ "workspace_id": info["workspace_id"] })));
        }
        let info = self.create_folder(caller, title, workspace_id, Some(name))?;
        index.insert(key, vec![info["workspace_id"].as_str().unwrap().to_string()]);
        Ok(info)
    }

    /// Lookup never creates a workspace. Missing, inaccessible and ambiguous names are distinct outcomes.
    pub fn lookup_workspace(&self, caller: &Caller, name: &str) -> WsResult<Value> {
        let key = named_key(caller, name)?;
        let mut names = self.names.lock().unwrap();
        let index = self.name_index(&mut names)?;
        match self.named_workspace(caller, name, index.get(&key).map(Vec::as_slice))? {
            Some(mut info) => {
                info["found"] = json!(true);
                Ok(info)
            }
            None => Ok(json!({ "ok": true, "found": false })),
        }
    }

    /// Concurrent calls from the account and its agents create one workspace under the persisted owner's name.
    pub fn ensure_workspace(&self, caller: &Caller, name: &str, title: Option<&str>) -> WsResult<Value> {
        let key = named_key(caller, name)?;
        let mut names = self.names.lock().unwrap();
        let index = self.name_index(&mut names)?;
        if let Some(mut info) = self.named_workspace(caller, name, index.get(&key).map(Vec::as_slice))? {
            info["created"] = json!(false);
            return Ok(info);
        }
        let mut info = self.create_folder(caller, title.unwrap_or(name), None, Some(name))?;
        index.insert(key, vec![info["workspace_id"].as_str().unwrap().to_string()]);
        info["created"] = json!(true);
        Ok(info)
    }

    fn named_workspace(&self, caller: &Caller, name: &str, ids: Option<&[String]>) -> WsResult<Option<Value>> {
        let Some(ids) = ids else { return Ok(None) };
        if ids.len() != 1 {
            let mut conflict = WsError::sub(Code::InvalidOperation, "NAME_CONFLICT", "multiple workspaces have this name; the owner must select one");
            // Only the actual owner gets identifiers that can be used to resolve the conflict.
            if matches!(caller.class, crate::CallerClass::Account { restricted: false, .. }) {
                conflict = conflict.with_data(json!({ "workspace_ids": ids }));
            }
            return Err(conflict);
        }
        let handle = self.workspace(&ids[0])?;
        let ws = handle.lock().unwrap();
        ws.require_ws(caller, Cap::Read)?;
        Ok(Some(json!({ "ok": true, "workspace_id": ws.workspace_id, "name": name, "title": ws.title(), "epoch": ws.epoch, "head_seq": ws.head_seq })))
    }

    /// The owner keeps one legacy duplicate's name. Each other copy retains its former name as provenance outside the name index.
    /// Holding the name lock until the last delete makes the operation safely resumable after a restart.
    pub fn select_workspace_name(&self, caller: &Caller, name: &str, id: &str) -> WsResult<Value> {
        let key = named_key(caller, name)?;
        if !matches!(caller.class, crate::CallerClass::Account { restricted: false, .. }) {
            return Err(WsError::sub(Code::PermissionDenied, "OWNER_ONLY", "the signed-in owner must select the named workspace"));
        }
        let mut names = self.names.lock().unwrap();
        let index = self.name_index(&mut names)?;
        let ids = index.get(&key).filter(|ids| ids.iter().any(|i| i == id))
            .ok_or_else(|| WsError::not_found("workspace does not have this name for its owner"))?.clone();
        for other in ids.iter().filter(|i| *i != id) {
            let handle = self.workspace(other)?;
            let ws = handle.lock().unwrap();
            ws.local.execute("UPDATE local_meta SET key = 'former_name' WHERE key = 'name' AND value = ?1", [name]).map_err(db_err)?;
            index.get_mut(&key).unwrap().retain(|i| i != other);
        }
        Ok(json!({ "ok": true, "workspace_id": id, "name": name }))
    }

    /// Keep every owner/name match on rebuild. A legacy collision affects only the conflicting key.
    fn name_index<'a>(&self, names: &'a mut Option<NameIndex>) -> WsResult<&'a mut NameIndex> {
        if names.is_none() {
            let mut index = NameIndex::new();
            for id in self.workspace_ids()? {
                let path = self.ws_dir(&id).join("local.sqlite");
                let local = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(db_err)?;
                let key = local.query_row("SELECT o.value, n.value FROM local_meta o, local_meta n WHERE o.key = 'owner' AND n.key = 'name'", [],
                    |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)?;
                if let Some(key) = key {
                    index.entry(key).or_default().push(id);
                }
            }
            for ids in index.values_mut() {
                ids.sort_unstable();
            }
            *names = Some(index);
        }
        Ok(names.as_mut().unwrap())
    }

    fn create_folder(&self, caller: &Caller, title: &str, workspace_id: Option<&str>, name: Option<&str>) -> WsResult<Value> {
        require_may_create(caller)?;
        let lease = match workspace_id {
            Some(id) if is_workspace_id(id) => None,
            Some(_) => return Err(WsError::invalid_op("workspace_id must be ws_ + YYMM + 4 base36 chars")),
            None => Some(self.allocate_workspace_id()?),
        };
        let id = lease.as_ref().map(|l| l.id.clone()).unwrap_or_else(|| workspace_id.unwrap().to_string());
        if title.chars().count() > 256 {
            return Err(WsError::invalid_op("title too long"));
        }
        if self.ws_dir(&id).exists() {
            return Err(WsError::sub(Code::InvalidOperation, "ID_CONFLICT", "workspace already exists"));
        }
        let tmp = self.tmp_dir();
        // an Agent's Workspace belongs to its owner (权限需求 R16)
        let ws = Workspace::create(&tmp, &id, title, caller.owner_principal(), self.objects.clone(), self.clock.clone())?;
        let mut info = json!({ "ok": true, "workspace_id": id, "epoch": ws.epoch, "head_seq": 0, "title": title });
        if let Some(name) = name {
            ws.local.execute("INSERT INTO local_meta (key, value) VALUES ('name', ?1)", [name]).map_err(db_err)?;
            info["name"] = json!(name);
        }
        drop(ws);
        std::fs::rename(&tmp, self.ws_dir(&id)).map_err(io)?;
        Ok(info)
    }

    /// Every Workspace of this service (the timers' list).
    pub fn all_workspace_ids(&self) -> WsResult<Vec<String>> {
        self.workspace_ids()
    }

    fn workspace_ids(&self) -> WsResult<Vec<String>> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(self.data_dir.join("workspaces")).map_err(io)? {
            let name = entry.map_err(io)?.file_name().to_string_lossy().to_string();
            if is_workspace_id(&name) {
                out.push(name);
            }
        }
        Ok(out)
    }

    /// `group:` / `contact:` member specs anywhere in this deployment (what `ws.list` may depend on).
    pub fn dynamic_subjects(&self) -> WsResult<Vec<String>> {
        let mut out = std::collections::BTreeSet::new();
        for name in self.workspace_ids()? {
            let Some(handle) = self.listed_workspace(&name) else { continue };
            out.extend(handle.lock().unwrap().dynamic_subjects()?);
        }
        Ok(out.into_iter().collect())
    }

    /// `ws.list`: the caller's own Workspaces and those naming it or one of its groups (权限需求 R8) — never one it
    /// could only enter anonymously. A guest reaches Workspaces by their links only, never by enumeration.
    pub fn list_workspaces(&self, caller: &Caller) -> WsResult<Value> {
        let mut out = Vec::new();
        if caller.is_guest() {
            return Ok(json!({ "ok": true, "workspaces": out }));
        }
        // the home page's card (UI 框架 PRD §9.2, K6): when the caller last opened each, the live sessions of each
        let opened = self.users.opened(&caller.principal)?;
        let mut live: HashMap<String, usize> = HashMap::new();
        for s in self.sessions.in_states(&[crate::session::registry::LIVE])? {
            *live.entry(s.source_workspace_id).or_default() += 1;
        }
        for name in self.workspace_ids()? {
            let Some(handle) = self.listed_workspace(&name) else { continue };
            let ws = handle.lock().unwrap();
            // a show clone belongs to its stage only (third phase §8.3)
            if ws.purpose().is_some() {
                continue;
            }
            // a membership that cannot be checked leaves the Workspace out of the list (opening it says why)
            let Ok(Some(access)) = ws.listed(caller) else { continue };
            {
                let mut item = json!({ "workspace_id": name, "title": ws.title(), "head_seq": ws.head_seq, "epoch": ws.epoch,
                                       "capabilities": access.ws_caps.names() });
                if access.is_owner() {
                    item["owner"] = json!(true);
                }
                if let Ok(Some(n)) = ws.name() {
                    item["name"] = json!(n);
                }
                // one Workspace that cannot say leaves its fields empty, never the list
                let (anonymous, published) = ws.public_state().unwrap_or_default();
                item["owner_principal"] = json!(ws.owner().ok().flatten());
                item["updated_at"] = json!(ws.changed_at().ok().flatten());
                item["opened_at"] = json!(opened.get(&name).copied().map(format_utc_ms));
                item["public"] = json!(anonymous || published);
                item["anonymous"] = json!(anonymous);
                item["published"] = json!(published);
                item["live_sessions"] = json!(live.get(&name).copied().unwrap_or(0));
                // the picture its managers chose (Q37, `Workspace::cover`): whoever is listed reads the settings
                item["cover"] = ws.cover().unwrap_or(Value::Null);
                let (settings, _) = ws.settings().unwrap_or_default();
                if let Some(tags) = settings["tags"].as_array() {
                    item["tags"] = json!(tags.iter().filter_map(Value::as_str).collect::<Vec<_>>());
                }
                item["share_targets"] = json!(ws.open_share_targets(&access, &settings).unwrap_or_default());
                out.push(item);
            }
        }
        out.sort_by(|a, b| a["workspace_id"].as_str().cmp(&b["workspace_id"].as_str()));
        Ok(json!({ "ok": true, "workspaces": out }))
    }

    fn trash(&self, id: &str) -> WsResult<()> {
        self.close(id);
        let dst = self.data_dir.join("trash").join(format!("{id}-{}", (self.clock)()));
        std::fs::rename(self.ws_dir(id), dst).map_err(io)
    }

    /// `ws.delete` (the owner only, 权限需求 R17): moved to the trash folder; nothing is physically removed in this phase.
    /// Its name is free again.
    pub fn delete_workspace(&self, caller: &Caller, id: &str) -> WsResult<Value> {
        {
            let handle = self.workspace(id)?;
            let ws = handle.lock().unwrap();
            ws.require_owner(caller)?;
            ws.audit(caller, "workspace.delete", &json!({ "workspace_id": id }), None, None)?;
        }
        let mut names = self.names.lock().unwrap();
        self.trash(id)?;
        if let Some(index) = names.as_mut() {
            index.retain(|_, ids| { ids.retain(|i| i != id); !ids.is_empty() });
        }
        Ok(json!({ "ok": true }))
    }

    /// `ws.import`. The semantics must be chosen explicitly:
    /// `new` (as `ws.clone`: fresh id, importer becomes owner, `cloned_from` records the package's snapshot) or `restore` (keeps the
    /// package's id; replacing an existing Workspace needs `replace: true` *and* being its owner (权限需求 R17) —
    /// nothing inside the package grants anything). `design`: the permission design a `new` import starts with (the
    /// service read it from a source the caller manages; R12).
    pub fn import(&self, caller: &Caller, package: &Path, semantics: &str, replace: bool) -> WsResult<Value> {
        require_may_create(caller)?;
        let pkg = open_package(package, &self.objects)?;
        let m = &pkg.manifest;
        let snapshot = m["snapshot"].as_str().ok_or_else(|| WsError::invalid_schema("manifest.snapshot missing"))?;
        let content_root = m["content_root"].as_str().ok_or_else(|| WsError::invalid_schema("manifest.content_root missing"))?;
        use aiworkspace_core::materialize::ObjectSource;
        let snap = aiworkspace_core::canonical::parse_strict(&self.objects.get_object(snapshot)?)?;
        if snap["content"] != json!(content_root) || snap["ws_type"] != json!("buckyos.workspace-snapshot") {
            return Err(WsError::invalid_schema("snapshot root does not match the manifest"));
        }
        let source_id = snap["workspace_id"].as_str().unwrap_or("").to_string();
        let title = m["title"].as_str().unwrap_or("");
        let personal_backup = m["export_mode"] == json!("personal_backup");
        let mut lease = None;
        let (id, cloned_from, existing) = match semantics {
            "new" => {
                let id = lease.insert(self.allocate_workspace_id()?).id.clone();
                (id, Some(json!({ "workspace_id": source_id, "snapshot": snapshot })), false)
            }
            "restore" => {
                if !is_workspace_id(&source_id) {
                    return Err(WsError::invalid_schema("package has no valid workspace_id"));
                }
                let exists = self.ws_dir(&source_id).exists();
                if exists {
                    // judged on the existing folder only; indistinguishable from "cannot create" when denied
                    let denied = || WsError::denied("restore is not permitted");
                    let handle = self.workspace(&source_id).map_err(|_| denied())?;
                    let allowed = handle.lock().unwrap().access(caller)?.is_owner();
                    if !allowed || !replace {
                        return Err(denied());
                    }
                }
                (source_id.clone(), snap.get("lineage").and_then(|l| l.get("cloned_from")).cloned(), exists)
            }
            _ => return Err(WsError::invalid_op("semantics must be \"restore\" or \"new\"")),
        };
        // only a restore of a personal backup continues the original collaboration lineages
        let mut collab = std::collections::BTreeMap::new();
        if personal_backup && semantics == "restore" {
            for (entity_id, bytes) in pkg.collab {
                if let Some(lineage) = m["collab"][&entity_id]["lineage_id"].as_str() {
                    collab.insert(entity_id, (lineage.to_string(), bytes));
                }
            }
        }
        let personal = if personal_backup { pkg.personal } else { vec![] };
        // a restore over an existing Workspace keeps its owner, whose buckets hold its objects
        let owner = match existing {
            true => self.workspace(&id)?.lock().unwrap().owner()?.unwrap_or_else(|| caller.owner_principal().to_string()),
            false => caller.owner_principal().to_string(),
        };
        let tmp = self.tmp_dir();
        let spec = LoadSpec { carried: Some(&pkg.carried), workspace_id: &id, title, content_root, collab, personal, cloned_from };
        let ws = match load_workspace(&tmp, spec, caller, &owner, self.objects.clone(), self.clock.clone()) {
            Ok(ws) => ws,
            Err(e) => {
                self.discard(&tmp);
                return Err(e); // the existing Workspace, if any, is untouched
            }
        };
        // a new Workspace starts with the package's permission design, if a manager exported it (R12); a restore over
        // an existing one keeps that one's permissions (below)
        let mut ws = ws;
        let design = match (existing, m.get("permission_design").filter(|d| d.is_object())) {
            (false, Some(d)) => match ws.load_permission_design(caller, d) {
                Ok(v) => Some(v),
                Err(e) => {
                    drop(ws);
                    self.discard(&tmp);
                    return Err(e);
                }
            },
            _ => None,
        };
        let info = json!({ "ok": true, "workspace_id": id, "epoch": ws.epoch, "head_seq": ws.head_seq, "content_root": content_root,
                           "semantics": semantics, "replaced": existing, "missing": m["missing"], "external_sources": m["external_sources"],
                           "permission_design": design });
        drop(ws);
        let mut names = self.names.lock().unwrap();
        if existing {
            let handle = self.workspace(&id)?;
            let mut active = handle.lock().unwrap();
            if !self.is_current_workspace(&id, &handle) {
                return Err(WsError::new(Code::WriterBusy, "workspace writer was replaced; retry"));
            }
            active.require_owner(caller)?;
            // restoring content does not change who may access it: the permissions (design, members, entries, the
            // operation record) move over, runs and uploads do not; entities keep who created them (R6)
            let old_local = self.ws_dir(&id).join("local.sqlite");
            let conn = rusqlite::Connection::open(tmp.join("local.sqlite")).map_err(crate::docdb::db_err)?;
            conn.execute("ATTACH DATABASE ?1 AS old", [old_local.to_string_lossy().as_ref()]).map_err(crate::docdb::db_err)?;
            conn.execute_batch("DELETE FROM acl_entries; INSERT INTO acl_entries SELECT * FROM old.acl_entries; \
                                DELETE FROM acl_groups; INSERT INTO acl_groups SELECT * FROM old.acl_groups; \
                                DELETE FROM acl_members; INSERT INTO acl_members SELECT * FROM old.acl_members; \
                                DELETE FROM acl_macro_bindings; INSERT INTO acl_macro_bindings SELECT * FROM old.acl_macro_bindings; \
                                DELETE FROM acl_audit; INSERT INTO acl_audit SELECT * FROM old.acl_audit; \
                                INSERT INTO share_entries SELECT * FROM old.share_entries; \
                                INSERT OR REPLACE INTO local_meta SELECT * FROM old.local_meta WHERE key NOT GLOB 'contacts.*' AND key NOT GLOB 'source.*' AND key NOT GLOB 'source_refreshed:*'; DETACH DATABASE old;")
                .map_err(crate::docdb::db_err)?;
            drop(conn);
            let old_doc = self.ws_dir(&id).join("doc.sqlite");
            let doc = rusqlite::Connection::open(tmp.join("doc.sqlite")).map_err(crate::docdb::db_err)?;
            doc.execute("ATTACH DATABASE ?1 AS old", [old_doc.to_string_lossy().as_ref()]).map_err(crate::docdb::db_err)?;
            doc.execute_batch("UPDATE entities SET created_by = (SELECT o.created_by FROM old.entities o WHERE o.entity_id = entities.entity_id) \
                               WHERE entity_id IN (SELECT entity_id FROM old.entities WHERE created_by IS NOT NULL); DETACH DATABASE old;")
                .map_err(crate::docdb::db_err)?;
            drop(doc);
            let backup = random_id("restore_");
            write_atomic(&tmp.join("restore-intent.json"), json!({"workspace_id": id, "backup": backup}).to_string().as_bytes())?;
            let backup_path = self.data_dir.join("trash").join(&backup);
            let doc = rusqlite::Connection::open_in_memory().map_err(crate::docdb::db_err)?;
            let local = rusqlite::Connection::open_in_memory().map_err(crate::docdb::db_err)?;
            drop(std::mem::replace(&mut active.doc, doc));
            drop(std::mem::replace(&mut active.local, local));
            let replaced = (|| {
                std::fs::rename(self.ws_dir(&id), &backup_path).map_err(io)?;
                if let Err(error) = std::fs::rename(&tmp, self.ws_dir(&id)) {
                    let _ = std::fs::rename(&backup_path, self.ws_dir(&id));
                    return Err(io(error));
                }
                let _ = std::fs::remove_file(self.ws_dir(&id).join("restore-intent.json"));
                Ok(())
            })();
            let mut replacement = match Workspace::open(&self.ws_dir(&id), self.objects.clone(), self.clock.clone()) {
                Ok(workspace) => workspace,
                Err(error) => { self.close(&id); return Err(error); }
            };
            self.configure(&mut replacement);
            *active = replacement;
            replaced?;
        } else {
            std::fs::rename(&tmp, self.ws_dir(&id)).map_err(io)?;
        }
        // a restore over a Workspace keeps its name (its `local_meta` moved over); a new or restored folder has none
        *names = None;
        Ok(info)
    }

    /// `ws.clone`: materialize what the caller may read, then load it as a new
    /// Workspace the caller (an Agent: its owner) owns. No members, single callers' entries, entries, runs, uploads or
    /// personal entities are copied; rich texts start new lineages; the caller created every entity (R6). With
    /// `manage` on the source the permission design comes along (R12); entries on entities left out are dropped and
    /// reported. `cloned_from` is provenance only.
    pub fn clone_workspace(&self, caller: &Caller, source_id: &str) -> WsResult<Value> {
        require_may_create(caller)?;
        let (cp, title, design, commands) = {
            let handle = self.workspace(source_id)?;
            let ws = handle.lock().unwrap();
            let access = ws.require_ws(caller, Cap::Export)?;
            let cp = ws.materialize_for(&access, "clone_source", &caller.principal)?;
            let design = if access.ws_caps.has(Cap::Manage) { Some(ws.permission_design(&|id| cp.objects.contains_key(id))?) } else { None };
            (cp, ws.title(), design, ws.command_table()?.commands)
        };
        let lease = self.allocate_workspace_id()?;
        let id = lease.id.clone();
        let tmp = self.tmp_dir();
        let spec = LoadSpec {
            carried: None,
            workspace_id: &id,
            title: &title,
            content_root: &cp.content_root,
            collab: Default::default(),
            personal: vec![],
            cloned_from: Some(json!({ "workspace_id": source_id, "snapshot": cp.snapshot_id })),
        };
        let mut ws = match load_workspace(&tmp, spec, caller, caller.owner_principal(), self.objects.clone(), self.clock.clone()) {
            Ok(ws) => ws,
            Err(e) => {
                self.discard(&tmp);
                return Err(e);
            }
        };
        let loaded = match &design {
            Some((d, dropped)) => match ws.load_permission_design(caller, d) {
                Ok(mut v) => {
                    v["dropped"] = json!(dropped);
                    Some(v)
                }
                Err(e) => {
                    drop(ws);
                    self.discard(&tmp);
                    return Err(e);
                }
            },
            None => None,
        };
        if let Err(e) = ws.bring_commands(caller, &json!(commands)) {
            drop(ws);
            self.discard(&tmp);
            return Err(e);
        }
        let info = json!({ "ok": true, "workspace_id": id, "epoch": ws.epoch, "head_seq": ws.head_seq, "content_root": cp.content_root,
                           "cloned_from": { "workspace_id": source_id, "snapshot": cp.snapshot_id }, "excluded_entities": cp.excluded,
                           "permission_design": loaded });
        drop(ws);
        std::fs::rename(&tmp, self.ws_dir(&id)).map_err(io)?;
        Ok(info)
    }
}

impl Service {
    /// `ext.create_from_template` (扩展控件 P3, Q32): the template's snapshot loaded as a new Workspace the caller owns
    /// (the path of `ws.import new`: fresh id, rich texts as new lineages), then one internal Commit for its parameters
    /// and the tables it starts empty. Two creations are two independent Workspaces.
    /// `origin` (`{ pkg_id, template_id, version }`, M18) is recorded with the Workspace: it does not follow later versions.
    /// A scene template's `data` (场景模板 schema TODO §3.6) is checked against its schema first — nothing is created
    /// when it does not fit — then bound into the Workspace (placeholders, group members, table rows) and kept as a
    /// NamedObject of the schema's type, recorded as `template_data`. No wish runs and no model is asked.
    pub fn create_from_template(&self, caller: &Caller, title: Option<&str>, tf: &crate::template::TemplateFiles, params: &serde_json::Map<String, Value>, data: Option<&Value>, origin: &Value) -> WsResult<Value> {
        require_may_create(caller)?;
        crate::template::check_given(tf.item.get("params").and_then(Value::as_object).unwrap_or(&serde_json::Map::new()), params)?;
        let scene = match (tf.item.get("data"), data) {
            (Some(decl), data) => {
                let data = data.cloned().unwrap_or_else(|| json!({}));
                crate::scene::check_size(&data)?;
                let url = decl["schema"].as_str().unwrap_or("").to_string();
                let schemas = tf.schemas()?;
                let problems = schemas.validate(&url, &data)?;
                if !problems.is_empty() {
                    return Err(crate::scene::refused(problems));
                }
                let obj_type = schemas.obj_type(&url).map_err(WsError::invalid_schema)?;
                let (obj_id, text) = crate::scene::instance(&obj_type, &url, &data)?;
                Some((url, data, obj_id, text))
            }
            (None, Some(_)) => return Err(WsError::invalid_op(format!("template {} takes no data", tf.item["id"].as_str().unwrap_or("")))),
            (None, None) => None,
        };
        let root = tf.content_root()?;
        tf.load_into(&self.objects)?;
        let lease = self.allocate_workspace_id()?;
        let id = lease.id.clone();
        let title = title.filter(|t| !t.trim().is_empty()).or_else(|| tf.item["title"].as_str()).unwrap_or("Workspace").to_string();
        let tmp = self.tmp_dir();
        let spec = LoadSpec { carried: Some(&std::collections::BTreeSet::new()), workspace_id: &id, title: &title, content_root: &root, collab: Default::default(), personal: vec![], cloned_from: None };
        let mut ws = match load_workspace(&tmp, spec, caller, caller.owner_principal(), self.objects.clone(), self.clock.clone()) {
            Ok(ws) => ws,
            Err(e) => {
                self.discard(&tmp);
                return Err(e);
            }
        };
        // the template's permission design (R11): groups without members, anonymous access off
        let made = (|| -> WsResult<(Option<Value>, Vec<Value>, Option<Value>)> {
            let design = match tf.permission_design()? {
                Some(d) => Some(ws.load_permission_design(caller, &d)?),
                None => None,
            };
            let bound = ws.template_finish(caller, &tf.item, origin, params, scene.as_ref().map(|(_, d, ..)| d))?;
            if let Some(commands) = tf.item.pointer("/meta/commands") {
                ws.bring_commands(caller, commands)?;
            }
            let recorded = match &scene {
                Some((url, _, obj_id, text)) => {
                    // kept by a retention set of its own, like a snapshot's objects (a data bucket binds no other type)
                    self.objects.put_verified(obj_id, text)?;
                    let members = std::collections::BTreeMap::from([(obj_id.clone(), text.len() as u64)]);
                    self.objects.retain(&ws.bucket(crate::objects::OBJECTS)?, &crate::workspace::template_data_key(&ws.workspace_id), &members)?;
                    let recorded = json!({ "schema": url, "obj_id": obj_id });
                    crate::docdb::meta_set(&ws.doc, "template_data", &recorded.to_string())?;
                    Some(recorded)
                }
                None => None,
            };
            crate::docdb::meta_set(&ws.doc, "from_template", &origin.to_string())?;
            Ok((design, bound, recorded))
        })();
        let (design, bound, recorded) = match made {
            Ok(m) => m,
            Err(e) => {
                let key = crate::workspace::template_data_key(&ws.workspace_id);
                if let (Some(_), Ok(bucket)) = (&scene, ws.bucket(crate::objects::OBJECTS)) {
                    let _ = self.objects.unbind(&bucket, &key);
                }
                drop(ws);
                self.discard(&tmp);
                return Err(e);
            }
        };
        let mut info = json!({ "ok": true, "workspace_id": id, "title": title, "epoch": ws.epoch, "head_seq": ws.head_seq, "template": tf.item["id"], "version": origin["version"], "permission_design": design });
        if let Some(r) = recorded {
            info["template_data"] = r;
            info["bindings"] = json!(bound);
        }
        drop(ws);
        std::fs::rename(&tmp, self.ws_dir(&id)).map_err(io)?;
        Ok(info)
    }
}

/// Workspaces are created, imported and cloned — and the Zone's principals listed — by unrestricted accounts and
/// services only: a guest, an External DID or a restricted (Limited) account owns nothing (PRE-03).
/// Write-then-rename so a crash never leaves a half-written file under its name.
fn write_atomic(path: &Path, bytes: &[u8]) -> WsResult<()> {
    use std::io::Write;
    let tmp = path.with_extension(format!("tmp-{}", rand::random::<u64>()));
    let mut f = std::fs::File::create(&tmp).map_err(io)?;
    f.write_all(bytes).map_err(io)?;
    f.sync_all().map_err(io)?;
    std::fs::rename(&tmp, path).map_err(io)
}

/// A Workspace name (控件机制 TODO G9): `^[a-z0-9][a-z0-9._-]{0,63}$`.
pub fn is_workspace_name(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-'))
}

fn named_key(caller: &Caller, name: &str) -> WsResult<(String, String)> {
    require_may_own(caller)?;
    check_workspace_name(name)?;
    Ok((caller.owner_principal().to_string(), name.to_string()))
}

fn check_workspace_name(name: &str) -> WsResult<()> {
    if !is_workspace_name(name) {
        return Err(WsError::invalid_op("name must match ^[a-z0-9][a-z0-9._-]{0,63}$"));
    }
    Ok(())
}

pub fn require_may_own(caller: &Caller) -> WsResult<()> {
    if !caller.may_own() {
        return Err(WsError::refused(Code::PermissionDenied, Deny::SessionKindNotAllowed, "this kind of account cannot own workspaces"));
    }
    Ok(())
}


fn require_may_create(caller: &Caller) -> WsResult<()> {
    require_may_own(caller)?;
    if caller.agent_read_only {
        return Err(WsError::denied("a read-only agent cannot create a workspace"));
    }
    Ok(())
}
