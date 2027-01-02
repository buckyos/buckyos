//! Mounts (implementation extension, `hello` advertises `mount`): a folder of
//! the Zone that is a link to another address — `file://` (a directory of this
//! node) or `smb://` (a share the operating system mounts).
//!
//! In the namespace a mount is a symbolic link the operating system resolves;
//! the table here says which links are mounts, where they lead and how an SMB
//! share is connected again after a restart (product/bucky_file/nfs_server.md §15).

pub mod discover;
pub mod os;
pub mod target;

use crate::access::denied;
use crate::acl::{host_grant, Actor, Level, HOST_ROOT};
use crate::error::*;
use crate::filedb::FileDb;
use crate::fsutil::{check_new_name, file_uri, join_root, r7_siblings, rel_join, unix_now, validate_name};
use crate::namespace::{canonical_path, Node};
use crate::state::{AppState, SharedState};
use crate::types::Locator;
use buckyos_api::nfs_filedb::{NfsMountTable, NFS_KV_MOUNTS};
use os::{Credentials, FailKind, Failure};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use target::{local_dir, SmbTarget, Target};

pub const FEATURE: &str = "mount";
const BROWSE_LIMIT: usize = 2000;
const BROWSE_IDLE: Duration = Duration::from_secs(120);
/// A share that does not answer within this long counts as not connected.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const MAINTAIN_EVERY: Duration = Duration::from_secs(15);
const RETRY_STEPS: [u64; 5] = [0, 60, 120, 300, 600];

pub use buckyos_api::nfs_filedb::NfsMountRecord as MountRecord;

fn credentials(record: &MountRecord) -> Credentials {
    Credentials { username: record.username.clone(), password: record.password.clone() }
}

fn smb_target(record: &MountRecord) -> Option<SmbTarget> {
    match Target::parse(&record.target) {
        Ok((Target::Smb(t), _)) => Some(t),
        _ => None,
    }
}

/// Where the shares of the installation at `root` are attached in service mode. It is outside the
/// installation on purpose: reset, uninstall, a clean reinstall and backups walk `$BUCKYOS_ROOT`, and a
/// mounted share inside it would be emptied or copied along with it. The mounts outlive the service.
pub fn service_mount_dir(root: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let name = format!("mnt-{}", hex::encode(&Sha256::digest(root.to_string_lossy().as_bytes())[..4]));
    if cfg!(target_os = "linux") {
        return PathBuf::from("/run/buckyos").join(name);
    }
    match std::env::var_os("HOME").filter(|home| !home.is_empty()) {
        Some(home) => PathBuf::from(home).join(".buckyos").join(name),
        None => std::env::temp_dir().join("buckyos").join(name),
    }
}

type Key = (String, String);

#[derive(Default)]
struct Retry {
    attempts: usize,
    next: Option<Instant>,
    error: Option<String>,
}

/// What the last look at an SMB mount found. Requests only read this: a stat on a share whose server is
/// gone blocks for the kernel's own timeout, so the looking is left to the maintenance pass.
#[derive(Default)]
struct Health {
    online: bool,
    probing: bool,
    /// The state the folder around it was last listed with.
    announced: Option<bool>,
}

struct BrowseMount {
    key: String,
    target: SmbTarget,
    dir: PathBuf,
    used: Instant,
}

pub struct MountMgr {
    table: RwLock<BTreeMap<Key, Arc<MountRecord>>>,
    /// Where SMB shares are mounted: `<mnt_dir>/<mount id>`, outside the Zone's data.
    mnt_dir: PathBuf,
    retries: Mutex<HashMap<String, Retry>>,
    health: Mutex<HashMap<String, Health>>,
    /// The one share the wizard is looking into.
    browse: Arc<tokio::sync::Mutex<Option<BrowseMount>>>,
}

fn key(root: &str, rel: &str) -> Key {
    (root.to_string(), rel.to_string())
}

fn is_under(path: &str, ancestor: &str) -> bool {
    path.len() > ancestor.len() && path.starts_with(ancestor) && path.as_bytes()[ancestor.len()] == b'/'
}

impl MountMgr {
    pub fn load(db: &FileDb, mnt_dir: PathBuf) -> NfsResult<MountMgr> {
        let records = match db.kv_get(NFS_KV_MOUNTS)? {
            Some(text) => NfsMountTable::parse(&text).map_err(internal)?.mounts,
            None => Vec::new(),
        };
        let table = records.into_iter().map(|r| (key(&r.root, &r.path), Arc::new(r))).collect();
        Ok(MountMgr { table: RwLock::new(table), mnt_dir, retries: Default::default(), health: Default::default(), browse: Default::default() })
    }

    fn save(&self, db: &FileDb, table: &BTreeMap<Key, Arc<MountRecord>>) -> NfsResult<()> {
        let records = NfsMountTable::new(table.values().map(|r| r.as_ref().clone()).collect());
        db.kv_set(NFS_KV_MOUNTS, &serde_json::to_string(&records).map_err(|e| internal(e.to_string()))?)
    }

    pub fn is_empty(&self) -> bool {
        self.table.read().unwrap().is_empty()
    }

    pub fn get(&self, root: &str, rel: &str) -> Option<Arc<MountRecord>> {
        let table = self.table.read().unwrap();
        if table.is_empty() {
            return None;
        }
        table.get(&key(root, rel)).cloned()
    }

    pub fn contains(&self, root: &str, rel: &str) -> bool {
        self.get(root, rel).is_some()
    }

    /// The mount `rel` is, or lies inside.
    pub fn covering(&self, root: &str, rel: &str) -> Option<Arc<MountRecord>> {
        let table = self.table.read().unwrap();
        if table.is_empty() {
            return None;
        }
        let mut cur = Some(rel);
        while let Some(path) = cur.filter(|p| !p.is_empty()) {
            if let Some(found) = table.get(&key(root, path)) {
                return Some(found.clone());
            }
            cur = path.rsplit_once('/').map(|(parent, _)| parent);
        }
        None
    }

    /// A DFS path (`/home/alice/photo/...`) that is a mount.
    pub fn is_mount_path(&self, path: &str) -> bool {
        let trimmed = path.trim_matches('/');
        let (root, rel) = trimmed.split_once('/').unwrap_or((trimmed, ""));
        !rel.is_empty() && self.contains(root, rel)
    }

    /// Whether a mount is at this path or anywhere below it.
    pub fn holds_under(&self, root: &str, rel: &str) -> bool {
        self.table.read().unwrap().keys().any(|(r, p)| r == root && (p == rel || is_under(p, rel)))
    }

    pub fn all(&self) -> Vec<Arc<MountRecord>> {
        self.table.read().unwrap().values().cloned().collect()
    }

    fn by_id(&self, id: &str) -> Option<Arc<MountRecord>> {
        self.table.read().unwrap().values().find(|r| r.id == id).cloned()
    }

    pub(crate) fn insert(&self, db: &FileDb, record: MountRecord) -> NfsResult<Arc<MountRecord>> {
        let record = Arc::new(record);
        let mut table = self.table.write().unwrap();
        table.insert(key(&record.root, &record.path), record.clone());
        self.save(db, &table)?;
        Ok(record)
    }

    fn remove(&self, db: &FileDb, root: &str, rel: &str) -> NfsResult<Option<Arc<MountRecord>>> {
        let mut table = self.table.write().unwrap();
        let removed = table.remove(&key(root, rel));
        if removed.is_some() {
            self.save(db, &table)?;
        }
        Ok(removed)
    }

    /// Records follow a rename or move of the link or of a folder above it.
    pub fn move_prefix(&self, db: &FileDb, root: &str, old_rel: &str, new_root: &str, new_rel: &str) -> NfsResult<()> {
        let mut table = self.table.write().unwrap();
        let moved: Vec<Key> = table.keys().filter(|(r, p)| r == root && (p == old_rel || is_under(p, old_rel))).cloned().collect();
        if moved.is_empty() {
            return Ok(());
        }
        for old in moved {
            let record = table.remove(&old).unwrap();
            let path = format!("{}{}", new_rel, &old.1[old_rel.len()..]);
            let next = MountRecord { root: new_root.to_string(), path, ..(*record).clone() };
            table.insert(key(&next.root, &next.path), Arc::new(next));
        }
        self.save(db, &table)
    }

    /// Takes the records at and below a path that was deleted.
    fn take_subtree(&self, db: &FileDb, root: &str, rel: &str) -> NfsResult<Vec<Arc<MountRecord>>> {
        let mut table = self.table.write().unwrap();
        let gone: Vec<Key> = table.keys().filter(|(r, p)| r == root && (p == rel || is_under(p, rel))).cloned().collect();
        if gone.is_empty() {
            return Ok(Vec::new());
        }
        let removed = gone.iter().filter_map(|k| table.remove(k)).collect();
        self.save(db, &table)?;
        Ok(removed)
    }

    fn dir_of(&self, id: &str) -> PathBuf {
        self.mnt_dir.join(id)
    }

    /// Whether the mount's target can be entered right now: a device folder is looked at, a share is what
    /// the last probe found.
    fn online(&self, record: &MountRecord, link: &Path) -> bool {
        if record.target.starts_with("smb://") {
            return self.health.lock().unwrap().get(&record.id).is_some_and(|h| h.online);
        }
        std::fs::metadata(link).is_ok_and(|m| m.is_dir())
    }

    pub(crate) fn set_online(&self, id: &str, online: bool) {
        self.health.lock().unwrap().entry(id.to_string()).or_default().online = online;
    }

    /// The mount's state when it differs from what it was at the last call.
    fn take_change(&self, id: &str) -> Option<bool> {
        let mut health = self.health.lock().unwrap();
        let entry = health.get_mut(id)?;
        (entry.announced != Some(entry.online)).then(|| {
            entry.announced = Some(entry.online);
            entry.online
        })
    }

    /// False when the previous probe of this mount is still waiting for its share.
    fn begin_probe(&self, id: &str) -> bool {
        let mut health = self.health.lock().unwrap();
        let entry = health.entry(id.to_string()).or_default();
        !std::mem::replace(&mut entry.probing, true)
    }

    fn end_probe(&self, id: &str) {
        if let Some(entry) = self.health.lock().unwrap().get_mut(id) {
            entry.probing = false;
        }
    }

    fn note_failure(&self, id: &str, error: &Failure) {
        let mut retries = self.retries.lock().unwrap();
        let retry = retries.entry(id.to_string()).or_default();
        retry.attempts += 1;
        retry.error = Some(error.message.clone());
        let step = RETRY_STEPS[retry.attempts.min(RETRY_STEPS.len() - 1)];
        retry.next = Some(Instant::now() + Duration::from_secs(step));
    }

    fn last_error(&self, id: &str) -> Option<String> {
        self.retries.lock().unwrap().get(id).and_then(|r| r.error.clone())
    }

    fn retry_due(&self, id: &str) -> bool {
        self.retries.lock().unwrap().get(id).and_then(|r| r.next).is_none_or(|next| next <= Instant::now())
    }

    fn forget_retry(&self, id: &str) {
        self.retries.lock().unwrap().remove(id);
    }

    fn forget(&self, id: &str) {
        self.forget_retry(id);
        self.health.lock().unwrap().remove(id);
    }
}

fn failure(e: Failure) -> NfsError {
    match e.kind {
        FailKind::Auth => NfsError::new(ErrorCode::PermissionDenied, e.message).with("reason", json!("smb_auth")),
        FailKind::NoShare => NfsError::new(ErrorCode::NotFound, e.message).with("reason", json!("smb_share")),
        FailKind::Unreachable => NfsError::new(ErrorCode::NotFound, e.message).with("reason", json!("smb_host")),
        FailKind::Unavailable => NfsError::new(ErrorCode::Unsupported, e.message).with("reason", json!("smb_unavailable")),
        FailKind::Other => internal(e.message),
    }
}

fn audit(actor: &Actor, op: &str, detail: std::fmt::Arguments) {
    log::info!("mount-audit user={} op={} {}", actor.label(), op, detail);
}

/// Mounts `target` on a fresh `dir`; the directory only exists while the share is mounted on it.
fn mount_share(target: &SmbTarget, creds: &Credentials, dir: &Path, owner: (u32, u32)) -> Result<(), Failure> {
    if os::USES_MOUNT_DIR {
        // Whatever was mounted here before (a share whose server went away) is detached first.
        let _ = os::smb_unmount(dir);
        let _ = std::fs::remove_dir(dir);
        std::fs::create_dir_all(dir).map_err(|e| Failure::new(FailKind::Other, format!("cannot prepare the mount directory: {}", e)))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let result = os::smb_mount(target, creds, dir, owner);
    if result.is_err() && os::USES_MOUNT_DIR {
        let _ = std::fs::remove_dir(dir);
    }
    result
}

fn unmount_share(dir: &Path) {
    if !os::USES_MOUNT_DIR {
        return;
    }
    if let Err(e) = os::smb_unmount(dir) {
        log::warn!("mount: {}: {}", dir.display(), e.message);
    }
    let _ = std::fs::remove_dir(dir);
}

#[cfg(unix)]
fn owner_of(dir: &Path) -> (u32, u32) {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(dir).map(|m| (m.uid(), m.gid())).unwrap_or((0, 0))
}

#[cfg(not(unix))]
fn owner_of(_dir: &Path) -> (u32, u32) {
    (0, 0)
}

impl AppState {
    /// Mounting a directory of this node shows files the file service can read but the Zone does not hold:
    /// the Zone owner only, through a BuckyOS sudo session (as for the host realm).
    fn require_file_mount(&self, actor: &Actor) -> NfsResult<()> {
        match actor {
            Actor::Admin(None) => Ok(()),
            Actor::Admin(Some(_)) if host_grant().is_some() => Ok(()),
            Actor::Admin(Some(_)) => Err(sudo_required("mounting a folder of this device needs a BuckyOS sudo session")),
            _ => Err(denied("mount", actor).with("reason", json!("mount_owner_only"))),
        }
    }

    fn mount_link(&self, record: &MountRecord) -> Option<PathBuf> {
        self.config.root(&record.root).map(|root| join_root(&root.path, &record.path))
    }

    pub(crate) fn mount_online(&self, record: &MountRecord) -> bool {
        self.mount_link(record).is_some_and(|link| self.mounts.online(record, &link))
    }

    /// The error for a path that is, or lies inside, a mount that is not connected: its content is out of
    /// reach, not deleted. The message names no path, a ref can be tried by someone who may not see it.
    pub(crate) fn mount_offline(&self, root: &str, rel: &str) -> Option<NfsError> {
        let record = self.mounts.covering(root, rel)?;
        let link = self.mount_link(&record)?;
        // A link removed behind the service's back is a mount that is gone, not one that is offline.
        if !std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
            return None;
        }
        if self.mounts.online(&record, &link) {
            // For a share this is the last probe's answer; it may have gone away since.
            if std::fs::metadata(&link).is_ok_and(|m| m.is_dir()) {
                return None;
            }
            self.mounts.set_online(&record.id, false);
        }
        Some(NfsError::new(ErrorCode::Unavailable, "the mounted folder is not connected").with("reason", json!("mount_offline")))
    }

    pub(crate) fn mount_json(&self, record: &MountRecord) -> Value {
        let online = self.mount_online(record);
        let mut out = json!({
            "id": record.id,
            "path": canonical_path(&record.root, &record.path),
            "target": record.target,
            "scheme": if record.target.starts_with("smb://") { "smb" } else { "file" },
            "state": if online { "online" } else { "offline" },
            "created_by": record.created_by,
            "created_at": record.created_at,
        });
        if let Some(user) = record.username.as_deref().filter(|u| !u.is_empty()) {
            out["username"] = json!(user);
        }
        if !online {
            if let Some(error) = self.mounts.last_error(&record.id) {
                out["error"] = json!(error);
            }
        }
        out
    }

    fn mount_schemes(&self, actor: &Actor) -> Value {
        let file = match self.require_file_mount(actor) {
            Ok(()) => json!({"available": true}),
            Err(e) if e.code == ErrorCode::SudoRequired => json!({"available": true, "sudo": true}),
            Err(_) => json!({"available": false, "reason": "mount_owner_only"}),
        };
        let smb = match os::smb_unavailable() {
            None => json!({"available": true, "discover": true, "list_shares": os::share_lister().is_some()}),
            Some(detail) => json!({"available": false, "reason": "smb_unavailable", "detail": detail}),
        };
        json!({"file": file, "smb": smb})
    }

    fn require_mount_caller(&self, actor: &Actor) -> NfsResult<()> {
        match actor {
            Actor::Admin(_) | Actor::User(_) => Ok(()),
            _ => Err(denied("mount", actor)),
        }
    }

    fn mount_by_args(&self, actor: &Actor, args: &Value) -> NfsResult<Arc<MountRecord>> {
        let id = args["id"].as_str().ok_or_else(|| invalid("a mount id is required"))?;
        let record = self.mounts.by_id(id).ok_or_else(|| not_found("this mount no longer exists"))?;
        if self.acls.level(actor, &record.root, &record.path) < Level::Read {
            return Err(not_found("this mount no longer exists"));
        }
        Ok(record)
    }

    fn require_mount_write(&self, actor: &Actor, record: &MountRecord) -> NfsResult<()> {
        let parent = record.path.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
        if self.acls.level(actor, &record.root, parent) < Level::Write || self.acls.level(actor, &record.root, &record.path) < Level::Write {
            return Err(denied("write", actor));
        }
        Ok(())
    }

    /// Removes the link, disconnects the share and forgets the record. The target's content is never touched.
    pub(crate) fn mount_detach(&self, record: &MountRecord, remove_link: bool) -> NfsResult<()> {
        if remove_link {
            if let Some(link) = self.mount_link(record) {
                if std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
                    os::unlink_dir(&link)?;
                }
            }
        }
        if record.target.starts_with("smb://") {
            unmount_share(&self.mounts.dir_of(&record.id));
        }
        self.mounts.forget(&record.id);
        self.mounts.remove(&self.db, &record.root, &record.path)?;
        Ok(())
    }

    /// After a folder was deleted: the mounts that were inside it are disconnected.
    pub(crate) fn mounts_deleted_under(&self, root: &str, rel: &str) -> NfsResult<()> {
        for record in self.mounts.take_subtree(&self.db, root, rel)? {
            if record.target.starts_with("smb://") {
                unmount_share(&self.mounts.dir_of(&record.id));
            }
            self.mounts.forget(&record.id);
            log::info!("mount-audit op=remove path=/{}/{} target={} (its folder was deleted)", record.root, record.path, record.target);
        }
        Ok(())
    }

    fn mount_parent(&self, actor: &Actor, args: &Value) -> NfsResult<Node> {
        let at: Locator = serde_json::from_value(args["parent"].clone()).map_err(|_| invalid("mount.add requires parent"))?;
        let node = self.resolve_for(actor, &at, Level::Traverse, "write")?;
        match &node {
            Node::Native { root, meta, .. } if meta.kind == "dir" && root != HOST_ROOT => {
                self.require(actor, &node, Level::Write, "write")?;
                Ok(node)
            }
            _ => Err(NfsError::new(ErrorCode::Unsupported, "a mount can only be added to a folder of the Zone").with("reason", json!("mount_parent"))),
        }
    }

    /// Checks a `file://` target and returns the directory the link will point to.
    fn file_mount_dir(&self, rel: &str) -> NfsResult<PathBuf> {
        let dir = local_dir(rel).ok_or_else(|| invalid("choose a folder, not the list of drives"))?;
        let real = std::fs::canonicalize(&dir).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => not_found(format!("'{}' does not exist on this device", dir.display())).with("reason", json!("mount_target")),
            _ => NfsError::from(e),
        })?;
        if !real.is_dir() {
            return Err(invalid(format!("'{}' is not a folder", dir.display())).with("reason", json!("mount_target")));
        }
        let bases: Vec<PathBuf> = self.config.exports.iter().filter_map(|e| std::fs::canonicalize(&e.path).ok()).collect();
        if bases.iter().any(|b| real.starts_with(b)) {
            return Err(invalid("this folder is already part of the Zone's files").with("reason", json!("mount_inside_zone")));
        }
        if bases.iter().any(|b| b.starts_with(&real)) {
            return Err(invalid("this folder holds the Zone's own files; choose a folder beside them").with("reason", json!("mount_inside_zone")));
        }
        Ok(dir)
    }
}

#[derive(Deserialize)]
struct AddArgs {
    name: String,
    target: String,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
}

pub async fn dispatch(state: &SharedState, actor: &Actor, method: &str, args: &Value) -> NfsResult<Value> {
    state.require_mount_caller(actor)?;
    match method {
        "mount.list" => op_list(state, actor),
        "mount.add" => op_add(state, actor, args).await,
        "mount.remove" => op_remove(state, actor, args),
        "mount.reconnect" => op_reconnect(state, actor, args).await,
        "mount.discover" => op_discover(state).await,
        "mount.browse" => op_browse(state, actor, args).await,
        other => Err(NfsError::new(ErrorCode::Unsupported, format!("unknown method '{}'", other))),
    }
}

fn op_list(state: &SharedState, actor: &Actor) -> NfsResult<Value> {
    let mounts: Vec<Value> = state
        .mounts
        .all()
        .iter()
        .filter(|r| state.acls.level(actor, &r.root, &r.path) >= Level::Read)
        .map(|r| state.mount_json(r))
        .collect();
    Ok(json!({"mounts": mounts, "schemes": state.mount_schemes(actor)}))
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> NfsResult<T> {
    tokio::task::spawn_blocking(work).await.map_err(|e| internal(format!("mount worker failed: {}", e)))
}

fn windows_link_privilege_error(e: &std::io::Error) -> bool {
    const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;
    e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD)
}

#[cfg(any(target_os = "macos", test))]
fn release_browse_for_add(slot: &mut Option<BrowseMount>, target: &SmbTarget, unmount: impl FnOnce(&Path) -> os::OsResult<()>) -> os::OsResult<()> {
    let Some(held) = slot else { return Ok(()) };
    if held.target.host == target.host && held.target.port == target.port && held.target.share.eq_ignore_ascii_case(&target.share) {
        unmount(&held.dir)?;
        let _ = std::fs::remove_dir(&held.dir);
        *slot = None;
    }
    Ok(())
}

async fn op_add(state: &SharedState, actor: &Actor, args: &Value) -> NfsResult<Value> {
    let parsed: AddArgs = serde_json::from_value(args.clone()).map_err(|_| invalid("bad mount.add args"))?;
    let (target, in_url) = Target::parse(&parsed.target)?;
    let parent = state.mount_parent(actor, args)?;
    let Node::Native { root, rel, .. } = &parent else { unreachable!() };
    let name = parsed.name.trim();
    validate_name(name)?;
    if state.mounts.covering(root, rel).is_some() {
        return Err(NfsError::new(ErrorCode::Unsupported, "a mount cannot be added inside a mounted folder").with("reason", json!("mount_nested")));
    }
    let full = join_root(&state.config.root(root).ok_or_else(|| stale("root gone"))?.path, rel);
    check_new_name(name, &r7_siblings(&full)?, None)?;
    let link = full.join(name);
    let child_rel = rel_join(rel, name);
    let exists = || NfsError::new(ErrorCode::NamespaceConflict, format!("'{}' already exists here", name)).with("reason", json!("mount_name"));
    if std::fs::symlink_metadata(&link).is_ok() {
        return Err(exists());
    }
    state.check_no_binding(&parent, name)?;

    let id = hex::encode(rand::random::<[u8; 6]>());
    let mut record = MountRecord {
        id: id.clone(),
        root: root.clone(),
        path: child_rel.clone(),
        target: target.url(),
        username: None,
        password: None,
        created_by: actor.label(),
        created_at: unix_now(),
    };
    let link_target = match &target {
        Target::File { rel } => {
            state.require_file_mount(actor)?;
            state.file_mount_dir(rel)?
        }
        Target::Smb(smb) => {
            if smb.share.is_empty() {
                return Err(invalid("choose a share of the server: smb://<server>/<share>").with("reason", json!("mount_target")));
            }
            if let Some(detail) = os::smb_unavailable() {
                return Err(failure(Failure::new(FailKind::Unavailable, detail)));
            }
            record.username = parsed.username.filter(|u| !u.trim().is_empty()).or(in_url.username);
            record.password = record.username.as_ref().and(parsed.password.or(in_url.password));
            let (smb, creds, dir, owner) = (smb.clone(), credentials(&record), state.mounts.dir_of(&id), owner_of(&full));
            let link_target = os::link_target(&smb, &dir);
            let probe = link_target.clone();
            #[cfg(target_os = "macos")]
            let mut browse = state.mounts.browse.clone().lock_owned().await;
            blocking(move || {
                #[cfg(target_os = "macos")]
                release_browse_for_add(&mut browse, &smb, os::smb_unmount)?;
                mount_share(&smb, &creds, &dir, owner)?;
                std::fs::read_dir(&probe).map(|_| ()).map_err(|e| {
                    unmount_share(&dir);
                    os::smb_read_error(&smb, &e)
                })
            })
            .await?
            .map_err(failure)?;
            link_target
        }
    };
    let undo = |state: &SharedState| {
        if matches!(target, Target::Smb(_)) {
            unmount_share(&state.mounts.dir_of(&id));
        }
    };
    if let Err(e) = os::link_dir(&link_target, &link) {
        undo(state);
        return Err(if e.kind() == std::io::ErrorKind::AlreadyExists {
            exists()
        } else if cfg!(windows) && windows_link_privilege_error(&e) {
            NfsError::new(ErrorCode::Unsupported, "Windows only lets administrators (or Developer Mode) create links to network shares").with("reason", json!("link_privilege"))
        } else {
            NfsError::from(e).ctx("create mount link")
        });
    }
    state.acls.delete_subtree(&state.db, root, &child_rel)?;
    let record = match state.mounts.insert(&state.db, record) {
        Ok(record) => record,
        Err(e) => {
            let _ = os::unlink_dir(&link);
            undo(state);
            return Err(e);
        }
    };
    state.mounts.set_online(&record.id, true);
    audit(actor, "add", format_args!("path=/{}/{} target={}", root, child_rel, record.target));
    let revision = state.bump_dir(&parent);
    let node = state.resolve_native(root, &child_rel)?;
    Ok(json!({"mount": state.mount_json(&record), "ref": state.node_ref(&node), "revision": revision}))
}

fn op_remove(state: &SharedState, actor: &Actor, args: &Value) -> NfsResult<Value> {
    let record = state.mount_by_args(actor, args)?;
    state.require_mount_write(actor, &record)?;
    state.mount_detach(&record, true)?;
    audit(actor, "remove", format_args!("path=/{}/{} target={}", record.root, record.path, record.target));
    let (parent_rel, _) = crate::fsutil::rel_split(&record.path).unwrap_or_default();
    let revision = match state.resolve_native(&record.root, &parent_rel) {
        Ok(parent) => state.bump_dir(&parent),
        Err(_) => String::new(),
    };
    Ok(json!({"removed": record.id, "revision": revision}))
}

/// Connects an SMB mount again (optionally with a new account) and puts the link back on it.
async fn connect(state: &SharedState, record: Arc<MountRecord>) -> Result<(), Failure> {
    let Some(smb) = smb_target(&record) else { return Ok(()) };
    let Some(link) = state.mount_link(&record) else { return Ok(()) };
    let dir = state.mounts.dir_of(&record.id);
    let (creds, owner) = (credentials(&record), link.parent().map(owner_of).unwrap_or((0, 0)));
    let want = os::link_target(&smb, &dir);
    let result = tokio::task::spawn_blocking(move || {
        mount_share(&smb, &creds, &dir, owner)?;
        // A restored Zone may carry a link into another installation's mount directory.
        if std::fs::read_link(&link).is_ok_and(|current| current != want) {
            os::unlink_dir(&link).and_then(|_| os::link_dir(&want, &link)).map_err(|e| Failure::new(FailKind::Other, format!("cannot repoint the mount link: {}", e)))?;
        }
        Ok(())
    })
    .await
    .unwrap_or_else(|e| Err(Failure::new(FailKind::Other, format!("mount worker failed: {}", e))));
    match &result {
        Ok(()) => state.mounts.forget_retry(&record.id),
        Err(e) => state.mounts.note_failure(&record.id, e),
    }
    state.mounts.set_online(&record.id, result.is_ok());
    result
}

/// Looks at a share from a worker thread and gives up waiting after `PROBE_TIMEOUT`; the thread itself
/// returns when the kernel does.
async fn probe(state: &SharedState, record: &MountRecord, link: PathBuf) -> bool {
    if !state.mounts.begin_probe(&record.id) {
        return false;
    }
    let (worker, id, dir) = (state.clone(), record.id.clone(), state.mounts.dir_of(&record.id));
    let look = tokio::task::spawn_blocking(move || {
        let ok = (!os::USES_MOUNT_DIR || os::is_mount_point(&dir)) && std::fs::read_dir(&link).is_ok();
        worker.mounts.end_probe(&id);
        ok
    });
    matches!(tokio::time::timeout(PROBE_TIMEOUT, look).await, Ok(Ok(true)))
}

async fn op_reconnect(state: &SharedState, actor: &Actor, args: &Value) -> NfsResult<Value> {
    let mut record = state.mount_by_args(actor, args)?;
    state.require_mount_write(actor, &record)?;
    if let Some(username) = args["username"].as_str() {
        let username = Some(username.trim().to_string()).filter(|u| !u.is_empty());
        let password = username.as_ref().and(args["password"].as_str().map(String::from));
        if record.target.starts_with("smb://") {
            record = state.mounts.insert(&state.db, MountRecord { username, password, ..(*record).clone() })?;
        }
    }
    connect(state, record.clone()).await.map_err(failure)?;
    let (parent_rel, _) = crate::fsutil::rel_split(&record.path).unwrap_or_default();
    if let Ok(parent) = state.resolve_native(&record.root, &parent_rel) {
        state.bump_dir(&parent);
    }
    Ok(json!({"mount": state.mount_json(&record)}))
}

async fn op_discover(_state: &SharedState) -> NfsResult<Value> {
    let found = discover::discover().await;
    Ok(json!({
        "hosts": found.found.iter().map(|h| json!({"address": h.address.to_string(), "name": h.name, "url": format!("smb://{}", h.address)})).collect::<Vec<_>>(),
        "networks": found.networks.iter().map(discover::Network::cidr).collect::<Vec<_>>(),
        "scanned": found.scanned,
    }))
}

fn dir_names(dir: &Path) -> std::io::Result<(Vec<String>, bool)> {
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter(|e| std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && validate_name(n).is_ok())
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    let truncated = names.len() > BROWSE_LIMIT;
    names.truncate(BROWSE_LIMIT);
    Ok((names, truncated))
}

/// What the wizard shows under an address: shares of a server, folders of a share, folders of this device.
async fn op_browse(state: &SharedState, actor: &Actor, args: &Value) -> NfsResult<Value> {
    let (target, in_url) = Target::parse(args["target"].as_str().ok_or_else(|| invalid("mount.browse requires target"))?)?;
    match target {
        Target::File { rel } => {
            state.require_file_mount(actor)?;
            let (names, truncated) = match local_dir(&rel) {
                None => (crate::fsutil::windows_drives(), false),
                Some(dir) => blocking(move || dir_names(&dir)).await??,
            };
            let parent = (!rel.is_empty()).then(|| file_uri(rel.rsplit_once('/').map(|(p, _)| p).unwrap_or("")));
            Ok(json!({
                "target": file_uri(&rel),
                "parent": parent,
                "mountable": local_dir(&rel).is_some(),
                "truncated": truncated,
                "entries": names.iter().map(|n| json!({"name": n, "kind": "dir", "url": file_uri(&rel_join(&rel, n))})).collect::<Vec<_>>(),
            }))
        }
        Target::Smb(smb) => {
            if let Some(detail) = os::smb_unavailable() {
                return Err(failure(Failure::new(FailKind::Unavailable, detail)));
            }
            let username = args["username"].as_str().map(String::from).filter(|u| !u.trim().is_empty()).or(in_url.username);
            let password = username.as_ref().and(args["password"].as_str().map(String::from).or(in_url.password));
            let creds = Credentials { username, password };
            let parent = smb.parent().map(|p| p.url());
            if smb.share.is_empty() {
                let (server, account) = (smb.clone(), creds.clone());
                let shares = blocking(move || os::list_shares(&server, &account)).await?.map_err(failure)?;
                return Ok(json!({
                    "target": smb.url(),
                    "parent": parent,
                    "mountable": false,
                    "truncated": false,
                    "entries": shares.iter().map(|s| json!({"name": s.name, "kind": "share", "comment": s.comment, "url": smb.child(&s.name).url()})).collect::<Vec<_>>(),
                }));
            }
            let (names, truncated) = browse_share(state, &smb, creds).await?;
            Ok(json!({
                "target": smb.url(),
                "parent": parent,
                "mountable": true,
                "truncated": truncated,
                "entries": names.iter().map(|n| json!({"name": n, "kind": "dir", "url": smb.child(n).url()})).collect::<Vec<_>>(),
            }))
        }
    }
}

/// The share the wizard looks into stays mounted while it is being browsed.
async fn browse_share(state: &SharedState, smb: &SmbTarget, creds: Credentials) -> NfsResult<(Vec<String>, bool)> {
    use sha2::{Digest, Sha256};
    let share = smb.with_share(&smb.share);
    let dirs = smb.dirs.clone();
    let digest = Sha256::digest(format!("{}\n{}\n{}", share.url(), creds.username.as_deref().unwrap_or(""), creds.password.as_deref().unwrap_or("")).as_bytes());
    let browse_key = hex::encode(&digest[..8]);
    let mut slot = state.mounts.browse.clone().lock_owned().await;
    let dir = state.mounts.mnt_dir.join(format!(".browse-{}", browse_key));
    let data_dir = state.config.data_dir.clone();
    blocking(move || {
        let held = match slot.as_mut() {
            Some(held) if held.key == browse_key => held,
            _ => {
                if let Some(old) = slot.take() {
                    unmount_share(&old.dir);
                }
                mount_share(&share, &creds, &dir, owner_of(&data_dir)).map_err(failure)?;
                slot.insert(BrowseMount { key: browse_key, target: share, dir, used: Instant::now() })
            }
        };
        let root = os::link_target(&held.target, &held.dir);
        let path = dirs.iter().fold(root, |p, seg| p.join(seg));
        match dir_names(&path) {
            Ok(listed) => {
                held.used = Instant::now();
                Ok(listed)
            }
            Err(e) => {
                let error = if cfg!(windows) || e.kind() == std::io::ErrorKind::NotFound {
                    failure(os::smb_read_error(&held.target, &e))
                } else {
                    NfsError::from(e)
                };
                unmount_share(&held.dir);
                *slot = None;
                Err(error)
            }
        }
    })
    .await?
}

/// One maintenance pass: forget mounts whose link is gone, connect the shares that are not, drop what the wizard left.
pub async fn maintain(state: &SharedState) {
    for record in state.mounts.all() {
        let Some(link) = state.mount_link(&record) else { continue };
        // Only a link that is gone from a folder that is still there means the mount was removed.
        let parent_there = link.parent().is_some_and(|p| p.is_dir());
        if parent_there && !std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
            log::info!("mount: the link of {} ({}) is gone, dropping the mount", record.id, record.target);
            let _ = state.mount_detach(&record, false);
            continue;
        }
        if !record.target.starts_with("smb://") {
            continue;
        }
        if probe(state, &record, link).await {
            state.mounts.set_online(&record.id, true);
            state.mounts.forget_retry(&record.id);
            continue;
        }
        if !state.mounts.contains(&record.root, &record.path) {
            continue;
        }
        if state.mounts.online(&record, Path::new("")) {
            log::warn!("mount: {} at /{}/{} stopped answering", record.target, record.root, record.path);
        }
        state.mounts.set_online(&record.id, false);
        if state.mounts.retry_due(&record.id) {
            match connect(state, record.clone()).await {
                Ok(()) => log::info!("mount: {} connected at /{}/{}", record.target, record.root, record.path),
                Err(e) => log::warn!("mount: {} is not connected: {}", record.target, e.message),
            }
        }
    }
    // A share that came or went changes how its folder lists: that folder gets a new revision.
    for record in state.mounts.all() {
        if state.mounts.take_change(&record.id).is_some() {
            let (parent_rel, _) = crate::fsutil::rel_split(&record.path).unwrap_or_default();
            if let Ok(parent) = state.resolve_native(&record.root, &parent_rel) {
                state.bump_dir(&parent);
            }
        }
    }
    if let Ok(mut slot) = state.mounts.browse.clone().try_lock_owned() {
        if slot.as_ref().is_some_and(|b| b.used.elapsed() > BROWSE_IDLE) {
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(old) = slot.take() {
                    unmount_share(&old.dir);
                }
            }).await;
        }
    }
}

/// Mount directories nothing refers to (a crash mid-wizard, a record dropped while the share was busy).
fn sweep_orphans(state: &SharedState) {
    if !os::USES_MOUNT_DIR {
        return;
    }
    let known: Vec<String> = state.mounts.all().iter().map(|r| r.id.clone()).collect();
    let Ok(entries) = std::fs::read_dir(&state.mounts.mnt_dir) else { return };
    for entry in entries.filter_map(|e| e.ok()) {
        if entry.file_name().to_str().is_some_and(|name| !known.iter().any(|id| id == name)) {
            unmount_share(&entry.path());
        }
    }
}

pub async fn maintenance_loop(state: SharedState) {
    let sweep = state.clone();
    let _ = tokio::task::spawn_blocking(move || sweep_orphans(&sweep)).await;
    loop {
        maintain(&state).await;
        tokio::time::sleep(MAINTAIN_EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(root: &str, path: &str) -> MountRecord {
        MountRecord { id: path.replace('/', "-"), root: root.into(), path: path.into(), target: "file:///srv/x".into(), username: None, password: None, created_by: "system".into(), created_at: 0 }
    }

    #[test]
    fn windows_link_privilege_includes_privilege_not_held() {
        use std::io::{Error, ErrorKind};
        assert!(windows_link_privilege_error(&Error::from_raw_os_error(1314)));
        assert!(windows_link_privilege_error(&Error::from(ErrorKind::PermissionDenied)));
        assert!(!windows_link_privilege_error(&Error::from(ErrorKind::AlreadyExists)));
    }

    #[test]
    fn adding_a_subfolder_releases_only_its_browsed_share() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".browse-test");
        std::fs::create_dir(&dir).unwrap();
        let share = SmbTarget { host: "nas".into(), port: None, share: "照片".into(), dirs: vec![] };
        let mut slot = Some(BrowseMount { key: "test".into(), target: share.clone(), dir: dir.clone(), used: Instant::now() });
        for other in [
            share.with_share("media"),
            SmbTarget { port: Some(1445), ..share.clone() },
            SmbTarget { host: "other".into(), ..share.clone() },
        ] {
            release_browse_for_add(&mut slot, &other, |_| panic!("unrelated share")).unwrap();
        }
        assert!(release_browse_for_add(&mut slot, &share, |_| Err(Failure::new(FailKind::Other, "busy"))).is_err());
        assert!(slot.is_some() && dir.exists());
        release_browse_for_add(&mut slot, &share.child("旅行"), |path| {
            assert_eq!(path, dir);
            Ok(())
        })
        .unwrap();
        assert!(slot.is_none() && !dir.exists());
        release_browse_for_add(&mut slot, &share, |_| panic!("already unmounted")).unwrap();
    }

    #[test]
    fn table_follows_moves_and_deletes() {
        let db = FileDb::open_memory().unwrap();
        let mgr = MountMgr::load(&db, PathBuf::from("/nonexistent")).unwrap();
        assert!(mgr.is_empty() && mgr.covering("home", "a/b").is_none());
        mgr.insert(&db, record("home", "alice/photo")).unwrap();
        mgr.insert(&db, record("home", "alice/docs/nas")).unwrap();
        mgr.insert(&db, record("home", "alice/photos")).unwrap();

        assert!(mgr.contains("home", "alice/photo"));
        assert!(mgr.is_mount_path("/home/alice/photo") && !mgr.is_mount_path("/home/alice/photo/2024") && !mgr.is_mount_path("/home"));
        assert_eq!(mgr.covering("home", "alice/photo/2024/a.jpg").unwrap().path, "alice/photo");
        assert!(mgr.covering("home", "alice/phot").is_none());
        assert!(mgr.covering("srv", "alice/photo").is_none());

        mgr.move_prefix(&db, "home", "alice/docs", "home", "alice/papers").unwrap();
        assert!(mgr.contains("home", "alice/papers/nas") && !mgr.contains("home", "alice/docs/nas"));
        mgr.move_prefix(&db, "home", "alice/photo", "srv", "library/pictures").unwrap();
        assert!(mgr.contains("srv", "library/pictures") && mgr.contains("home", "alice/photos"));

        let reloaded = MountMgr::load(&db, PathBuf::from("/nonexistent")).unwrap();
        assert_eq!(reloaded.all().len(), 3);
        let gone = mgr.take_subtree(&db, "home", "alice").unwrap();
        assert_eq!(gone.len(), 2);
        assert_eq!(MountMgr::load(&db, PathBuf::from("/nonexistent")).unwrap().all().len(), 1);
    }

    #[test]
    fn a_pre_release_mount_table_is_refused_and_kept() {
        let db = FileDb::open_memory().unwrap();
        let old = serde_json::to_string(&[record("home", "alice/photo")]).unwrap();
        db.kv_set(NFS_KV_MOUNTS, &old).unwrap();
        let err = MountMgr::load(&db, PathBuf::from("/nonexistent")).err().unwrap();
        assert!(err.message.contains(buckyos_api::completed_install::PRE_RELEASE_DATA_HINT), "{}", err.message);
        assert_eq!(db.kv_get(NFS_KV_MOUNTS).unwrap().as_deref(), Some(old.as_str()));
    }

    #[test]
    fn shares_are_attached_outside_the_installation() {
        let root = Path::new("/opt/buckyos");
        let dir = service_mount_dir(root);
        assert!(!dir.starts_with(root));
        assert_eq!(dir, service_mount_dir(root));
        assert_ne!(dir, service_mount_dir(Path::new("/opt/buckyos2")));
        if cfg!(target_os = "linux") {
            assert!(dir.starts_with("/run/buckyos"));
        }
    }

    #[test]
    fn failures_back_off() {
        let db = FileDb::open_memory().unwrap();
        let mgr = MountMgr::load(&db, PathBuf::from("/nonexistent")).unwrap();
        assert!(mgr.retry_due("m1"));
        mgr.note_failure("m1", &Failure::new(FailKind::Unreachable, "no answer"));
        assert!(!mgr.retry_due("m1"));
        assert_eq!(mgr.last_error("m1").as_deref(), Some("no answer"));
        mgr.forget_retry("m1");
        assert!(mgr.retry_due("m1") && mgr.last_error("m1").is_none());
    }
}
