use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use ndn_lib::ObjId;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::item::{obj_hash_hex, ItemKey};
use crate::merge::{ItemOrigin, MergeConflict, ShadowedCandidate};

pub const STATE_FORMAT: &str = "buckyos.config-feed.state";

/// tmp file + fsync + rename, then a best-effort fsync of the directory.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| crate::error::invalid(format!("{} has no parent", path.display())))?;
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let tmp = parent.join(format!(".{file_name}.{}.tmp", rand::random::<u32>()));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        return Err(err.into());
    }
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Injective file-name form of a DID: `[A-Za-z0-9.-]` stay, every other byte
/// becomes `_XX` (so `did:web:buckyos.org` is `did_3Aweb_3Abuckyos.org`).
pub fn did_file_name(did: &str) -> String {
    let mut out = String::with_capacity(did.len() + 8);
    for b in did.bytes() {
        if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' {
            out.push(b as char);
        } else {
            out.push_str(&format!("_{b:02X}"));
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct FeedPaths {
    pub root: PathBuf,
}

/// Directory name of a namespace's state: `<namespace>` for compatibility
/// version 1, `<namespace>.v<N>` above it.
pub fn store_dir_name(namespace: &str, compat_version: u32) -> String {
    if compat_version == crate::snapshot::BASE_COMPAT_VERSION {
        namespace.to_string()
    } else {
        format!("{namespace}.v{compat_version}")
    }
}

/// The compatibility version whose state of `namespace` a directory named
/// `dir_name` under `<data_dir>/config_feed` holds.
pub fn store_dir_compat_version(dir_name: &str, namespace: &str) -> Option<u32> {
    if dir_name == namespace {
        return Some(crate::snapshot::BASE_COMPAT_VERSION);
    }
    let suffix = dir_name.strip_prefix(namespace)?.strip_prefix('.')?;
    let version = crate::snapshot::compat_dir_version(suffix)?;
    (version > crate::snapshot::BASE_COMPAT_VERSION
        && store_dir_name(namespace, version) == dir_name)
        .then_some(version)
}

impl FeedPaths {
    pub fn new(data_dir: &Path, namespace: &str, compat_version: u32) -> Self {
        Self {
            root: data_dir
                .join("config_feed")
                .join(store_dir_name(namespace, compat_version)),
        }
    }

    pub fn publishers_dir(&self) -> PathBuf {
        self.root.join("publishers")
    }

    pub fn snapshot_file(&self, did: &str) -> PathBuf {
        self.publishers_dir()
            .join(did_file_name(did))
            .join(crate::snapshot::SNAPSHOT_FILE)
    }

    pub fn objects_dir(&self) -> PathBuf {
        self.root.join("objects")
    }

    pub fn object_file(&self, obj_id: &ObjId) -> PathBuf {
        self.objects_dir()
            .join(format!("{}.json", obj_hash_hex(obj_id)))
    }

    pub fn state_file(&self) -> PathBuf {
        self.root.join("merged").join("state.json")
    }

    pub fn sources_file(&self) -> PathBuf {
        self.root.join("sources.json")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredItem {
    pub kind: String,
    pub id: String,
    pub obj_id: ObjId,
    pub iat: u64,
    pub schema_version: u32,
    pub origin: ItemOrigin,
    pub trust: i32,
    pub shadowed: Vec<ShadowedCandidate>,
}

impl StoredItem {
    pub fn key(&self) -> ItemKey {
        ItemKey::new(self.kind.clone(), self.id.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredUnselected {
    pub kind: String,
    pub id: String,
    pub candidates: Vec<ShadowedCandidate>,
}

/// `merged/state.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredState {
    pub format: String,
    pub namespace: String,
    pub generation: u64,
    pub digest: String,
    pub preinstalled_fingerprint: String,
    pub local_revisions: BTreeMap<String, String>,
    /// Layer id -> digest of the items the layer returned with that revision.
    pub local_digests: BTreeMap<String, String>,
    /// Publisher DID -> ObjId of the snapshot the composition used.
    pub snapshots: BTreeMap<String, ObjId>,
    /// Publisher DID -> trust in this namespace at the last pull's compose.
    /// Recompositions between pulls reuse it, so trust edits wait for a pull.
    pub trust: BTreeMap<String, i32>,
    pub items: Vec<StoredItem>,
    #[serde(default)]
    pub unselected: Vec<StoredUnselected>,
    #[serde(default)]
    pub conflicts: Vec<MergeConflict>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StoredSourceState {
    pub last_success_at: Option<u64>,
    pub last_failure_at: Option<u64>,
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    pub last_result: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    pub at: u64,
    pub url: Option<String>,
    pub snapshot_iat: Option<u64>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StoredPublisherState {
    pub accepted_at: Option<u64>,
    pub fetched_from: Option<String>,
    pub last_rejection: Option<Rejection>,
}

/// `sources.json`: per-address and per-publisher bookkeeping for status.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StoredSources {
    #[serde(default)]
    pub sources: BTreeMap<String, StoredSourceState>,
    #[serde(default)]
    pub publishers: BTreeMap<String, StoredPublisherState>,
}

pub fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(value) => Some(value),
        Err(err) => {
            log::warn!("config_feed: ignore unreadable {}: {err}", path.display());
            None
        }
    }
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut text =
        serde_json::to_string_pretty(value).map_err(|e| crate::error::invalid(e.to_string()))?;
    text.push('\n');
    atomic_write(path, text.as_bytes())
}

/// Checks that a namespace directory (`<data_dir>/config_feed/<namespace>`,
/// or `<namespace>.v<N>` above compatibility version 1) holds state this
/// binary can read (node_updater's format check).
pub fn check_store(namespace_dir: &Path) -> std::result::Result<(), String> {
    let state = namespace_dir.join("merged").join("state.json");
    if state.is_file() {
        let bytes = fs::read(&state).map_err(|e| format!("{}: {e}", state.display()))?;
        let stored: StoredState =
            serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", state.display()))?;
        if stored.format != STATE_FORMAT {
            return Err(format!("{}: format {}", state.display(), stored.format));
        }
    }
    let sources = namespace_dir.join("sources.json");
    if sources.is_file() {
        let bytes = fs::read(&sources).map_err(|e| format!("{}: {e}", sources.display()))?;
        serde_json::from_slice::<StoredSources>(&bytes)
            .map_err(|e| format!("{}: {e}", sources.display()))?;
    }
    Ok(())
}
