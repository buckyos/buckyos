//! Export, inspection, import and reset of a single-OOD Desktop node
//! (notepads/buckyos-app-backup-restore-todo.md). A backup is a plain directory:
//! `backup.json` (written last), `index/files.jsonl`, `payload/` keyed by the
//! original `<root>` relative path, and `verify/checklist.json`.
pub mod convert;
pub mod device_doc;
pub mod export;
pub mod import;
pub mod inspect;
pub mod live;
pub mod reset;
pub mod scope;
pub mod status;
pub mod verify;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const SCHEMA: &str = "buckyos.backup.v1";
pub const MANIFEST: &str = "backup.json";
pub const INDEX: &str = "index/files.jsonl";
pub const PAYLOAD: &str = "payload";
pub const CHECKLIST: &str = "verify/checklist.json";
pub const RESTORE_RECORD: &str = "etc/.last-buckyos-restore.json";
pub const RESTORE_SCHEMA: &str = "buckyos.completed_restore.v1";
pub const NODE_IDENTITY: &str = "etc/node_identity.json";

/// A refusal with one of the result statuses of the contract.
#[derive(Debug)]
pub struct Refusal {
    pub status: &'static str,
    pub reason: String,
    pub extra: Map<String, Value>,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for Refusal {}

pub fn refuse(status: &'static str, reason: impl Into<String>) -> anyhow::Error {
    Refusal {
        status,
        reason: reason.into(),
        extra: Map::new(),
    }
    .into()
}

pub fn refuse_with(status: &'static str, reason: impl Into<String>, extra: Value) -> anyhow::Error {
    Refusal {
        status,
        reason: reason.into(),
        extra: extra.as_object().cloned().unwrap_or_default(),
    }
    .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Full,
    Identity,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Owner {
    pub did: String,
    pub public_key: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zone {
    pub did: String,
    pub hostname: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub did: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Source {
    pub build: Option<String>,
    pub updater_build: String,
    pub schemas: Value,
    pub platform: String,
    pub edition: String,
    pub root: String,
    pub network: Value,
    /// The account that ran the services, owning most data files (Unix).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_user: Option<String>,
    /// `etc/host_account.json`: the OS account host-runtime Agents ran as (Linux).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_account: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Area {
    pub path: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Content {
    pub files: u64,
    pub bytes: u64,
    pub index_sha256: String,
    pub areas: Vec<Area>,
}

/// A store `storage/named_store.json` named outside `<root>`, exported under `payload`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Relocated {
    pub original: String,
    pub payload: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: String,
    pub backup_id: String,
    pub level: Level,
    pub state: String,
    pub created_at: u64,
    pub finished_at: u64,
    pub owner: Owner,
    pub zone: Zone,
    pub device: Device,
    #[serde(default)]
    pub exported_by: Option<String>,
    pub source: Source,
    pub validated: bool,
    pub content: Content,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub checklist: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relocated: Vec<Relocated>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Dir,
    Link,
}

/// One line of `index/files.jsonl`. Paths always use `/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    pub path: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ns: Option<i128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

pub fn read_index(backup: &Path) -> Result<Vec<IndexEntry>> {
    let file = File::open(backup.join(INDEX)).context("open backup index")?;
    let mut entries = Vec::new();
    for (n, line) in io::BufReader::new(file).lines().enumerate() {
        let line = line?;
        let entry: IndexEntry =
            serde_json::from_str(&line).with_context(|| format!("index line {}", n + 1))?;
        anyhow::ensure!(
            scope::safe_relative(&entry.path),
            "index line {} has an unsafe path {:?}",
            n + 1,
            entry.path
        );
        entries.push(entry);
    }
    Ok(entries)
}

pub fn sha256_file(path: &Path) -> io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        hash.update(&buf[..n]);
    }
    Ok((size, format!("{:x}", hash.finalize())))
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn mtime_ns(meta: &fs::Metadata) -> Option<i128> {
    let t = meta.modified().ok()?;
    Some(match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    })
}

pub fn system_time(ns: i128) -> std::time::SystemTime {
    let base = std::time::UNIX_EPOCH;
    if ns >= 0 {
        base + std::time::Duration::from_nanos(ns as u64)
    } else {
        base - std::time::Duration::from_nanos((-ns) as u64)
    }
}

pub fn platform() -> String {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        a => a,
    };
    format!("{arch}-{}", std::env::consts::OS)
}

pub fn platform_os(platform: &str) -> &str {
    platform.rsplit('-').next().unwrap_or(platform)
}

pub fn reader_schemas() -> Value {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/schemas.json"))).unwrap()
}

pub fn read_json(path: &Path) -> Result<Value> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
}

/// The installation's Desktop edition from `etc/product.json`.
pub fn installed_edition(root: &Path) -> Option<String> {
    read_json(&root.join(buckyos_api::PRODUCT_PROFILE_PATH))
        .ok()?
        .get("edition")?
        .as_str()
        .map(str::to_string)
}

pub fn network(root: &Path) -> Value {
    let machine = read_json(&root.join("etc/machine.json")).unwrap_or(Value::Null);
    json!({"web3_bridge": machine["web3_bridge"], "bns_host": machine["bns_host"]})
}

/// The Zone host name, resolving a BNS Zone through the node's web3 bridge.
pub fn zone_host(zone_did: &str, network: &Value) -> String {
    match name_lib::DID::from_str(zone_did) {
        Ok(did) if did.method == "web" => did.to_host_name(),
        Ok(did) => match network["web3_bridge"][did.method.as_str()].as_str() {
            Some(bridge) => did.to_host_name_by_bridge(bridge),
            None => did.to_host_name(),
        },
        Err(_) => zone_did.to_string(),
    }
}

/// The account the services of this installation run as.
pub fn service_user() -> Option<String> {
    #[cfg(unix)]
    {
        let uid = rustix::process::geteuid().as_raw();
        return buckyos_api::node_control::current_os_user()
            .filter(|u| u.uid == uid)
            .map(|u| u.name);
    }
    #[allow(unreachable_code)]
    None
}

/// Progress lines on stdout and `cancel` from stdin.
pub struct Ui {
    cancel: Arc<AtomicBool>,
    cancellable: Arc<AtomicBool>,
    last: std::sync::Mutex<&'static str>,
}

impl Ui {
    pub fn new(listen: bool) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let cancellable = Arc::new(AtomicBool::new(listen));
        if listen {
            let flag = cancel.clone();
            let allowed = cancellable.clone();
            std::thread::spawn(move || {
                for line in io::stdin().lock().lines() {
                    match line {
                        Ok(l) if l.trim() == "cancel" => {
                            if allowed.load(Ordering::SeqCst) {
                                flag.store(true, Ordering::SeqCst);
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            });
        }
        Self {
            cancel,
            cancellable,
            last: std::sync::Mutex::new("validate"),
        }
    }

    pub fn last_phase(&self) -> &'static str {
        *self.last.lock().unwrap()
    }

    /// Report `phase` as where the operation ended, after a cleanup step.
    pub fn keep_phase(&self, phase: &'static str) {
        *self.last.lock().unwrap() = phase;
    }

    #[cfg(test)]
    pub fn cancelled_now() -> Self {
        let ui = Self::new(false);
        ui.cancellable.store(true, Ordering::SeqCst);
        ui.cancel.store(true, Ordering::SeqCst);
        ui
    }

    pub fn allow_cancel(&self, allowed: bool) {
        self.cancellable.store(allowed, Ordering::SeqCst);
        if !allowed {
            self.cancel.store(false, Ordering::SeqCst);
        }
    }

    pub fn check(&self) -> Result<()> {
        if self.cancellable.load(Ordering::SeqCst) && self.cancel.load(Ordering::SeqCst) {
            return Err(refuse("cancelled", "cancelled by the caller"));
        }
        Ok(())
    }

    pub fn phase(&self, phase: &'static str) {
        *self.last.lock().unwrap() = phase;
        self.emit(json!({ "phase": phase }));
    }

    pub fn progress(&self, phase: &'static str, area: &str, done: (u64, u64), total: (u64, u64)) {
        self.emit(json!({
            "phase": phase, "area": area,
            "files_done": done.0, "files_total": total.0,
            "bytes_done": done.1, "bytes_total": total.1,
        }));
    }

    fn emit(&self, value: Value) {
        // A caller that went away must not stop the operation.
        let mut out = io::stdout().lock();
        let _ = writeln!(out, "{value}");
        let _ = out.flush();
    }
}

/// Write a file that only exists complete: temporary sibling, fsync, rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("no parent directory")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    sync_dir(parent);
    Ok(())
}

pub fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = File::open(path) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// The directory the caller (not sudo's root) owns, for files we create for them.
pub struct Caller {
    #[cfg(unix)]
    ids: Option<(u32, u32)>,
}

impl Caller {
    #[cfg(unix)]
    pub fn detect() -> Self {
        let parse = |k: &str| std::env::var(k).ok()?.parse::<u32>().ok();
        let ids = if rustix::process::geteuid().is_root() {
            parse("SUDO_UID").zip(parse("SUDO_GID"))
        } else {
            None
        };
        Self { ids }
    }

    #[cfg(not(unix))]
    pub fn detect() -> Self {
        Self {}
    }

    /// Private to the caller: 0700 directories and 0600 files, owned by them.
    pub fn private(&self, path: &Path, dir: bool) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(if dir { 0o700 } else { 0o600 }))?;
            if let Some((uid, gid)) = self.ids {
                std::os::unix::fs::chown(path, Some(uid), Some(gid))?;
            }
        }
        #[cfg(not(unix))]
        let _ = (path, dir);
        Ok(())
    }

    pub fn home(&self) -> Option<PathBuf> {
        #[cfg(unix)]
        if self.ids.is_some() {
            if let Ok(user) = std::env::var("SUDO_USER") {
                if let Some(u) = buckyos_api::node_control::lookup_os_user(&user) {
                    return Some(u.home);
                }
            }
        }
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
    }
}

pub fn identity_summary(identity: &Value) -> Result<(Owner, Zone, Device)> {
    let text = |k: &str| -> Result<String> {
        identity[k]
            .as_str()
            .map(str::to_string)
            .with_context(|| format!("node identity has no {k}"))
    };
    anyhow::ensure!(
        identity["schema"] == "buckyos.node_identity.v2",
        "unknown node identity schema {}",
        identity["schema"]
    );
    anyhow::ensure!(identity["owner_public_key"].is_object(), "node identity has no owner key");
    Ok((
        Owner {
            did: text("owner_did")?,
            public_key: identity["owner_public_key"].clone(),
        },
        Zone {
            did: text("zone_did")?,
            hostname: String::new(),
        },
        Device {
            name: text("device_name")?,
            did: text("device_did")?,
        },
    ))
}
