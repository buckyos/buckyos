use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use jsonwebtoken::EncodingKey;
use ndn_lib::ObjId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{invalid, FeedError, Result};
use crate::item::{
    build_item, content_obj_id, parse_item, validate_id, validate_kind, validate_name, FeedItem,
    ItemKey,
};
use crate::snapshot::{
    compat_claim, compat_dir_version, decode_snapshot_unverified, default_compat_version,
    is_base_compat_version, item_path, sign_snapshot, stream_path, verify_snapshot,
    SnapshotClaims, SnapshotEntry, UnsignedSnapshot, BASE_COMPAT_VERSION, ITEMS_DIR,
    SNAPSHOT_FILE, UNSIGNED_SNAPSHOT_FILE,
};
use crate::store::{atomic_write, write_json};
use crate::trust::TrustStore;

pub const LAYOUT_FILE: &str = "feed.layout.json";
pub const LOCK_FILE: &str = "feed.lock.json";
pub const DEFAULT_EXP_DAYS: u64 = 30;
const DAY_SECS: u64 = 86400;

fn default_true() -> bool {
    true
}

fn default_suffix() -> String {
    ".json".to_string()
}

/// One kind in `feed.layout.json`: which directory holds it, which top-level
/// field is the id, and whether it is compiled into the binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutKind {
    pub kind: String,
    pub dir: String,
    pub id_field: String,
    #[serde(default = "default_true")]
    pub preinstall: bool,
    #[serde(default = "default_suffix")]
    pub suffix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub namespace: String,
    /// Compatibility version of everything this directory publishes; 1 when left out.
    #[serde(
        default = "default_compat_version",
        skip_serializing_if = "is_base_compat_version"
    )]
    pub compat_version: u32,
    pub kinds: Vec<LayoutKind>,
}

/// The compatibility version a layout file declares.
pub fn layout_compat_version(layout_json: &str) -> Result<u32> {
    Layout::parse(layout_json).map(|layout| layout.compat_version)
}

fn validate_channel(channel: &str) -> Result<()> {
    validate_name("channel", channel)?;
    if channel == ITEMS_DIR {
        return Err(invalid(format!("channel cannot be `{ITEMS_DIR}`")));
    }
    if compat_dir_version(channel).is_some() {
        return Err(invalid(format!(
            "channel cannot be `{channel}`: `v<N>` names a compatibility version"
        )));
    }
    Ok(())
}

fn validate_layout_dir(dir: &str) -> Result<()> {
    let bad = dir.is_empty()
        || dir.starts_with('/')
        || dir.contains('\\')
        || dir
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..");
    if bad {
        Err(invalid(format!(
            "layout dir `{dir}` must be a plain relative path"
        )))
    } else {
        Ok(())
    }
}

impl Layout {
    pub fn parse(text: &str) -> Result<Self> {
        let layout: Layout =
            serde_json::from_str(text).map_err(|e| invalid(format!("{LAYOUT_FILE}: {e}")))?;
        validate_name("namespace", &layout.namespace)?;
        if layout.compat_version < BASE_COMPAT_VERSION {
            return Err(invalid(format!(
                "{LAYOUT_FILE}: compat_version must be at least {BASE_COMPAT_VERSION}"
            )));
        }
        let mut kinds = BTreeSet::new();
        let mut dirs = BTreeSet::new();
        for kind in &layout.kinds {
            validate_kind(&kind.kind)?;
            validate_layout_dir(&kind.dir)?;
            if kind.id_field.is_empty() || kind.suffix.is_empty() || kind.suffix.contains('/') {
                return Err(invalid(format!(
                    "{LAYOUT_FILE}: kind `{}` needs an id_field and a plain suffix",
                    kind.kind
                )));
            }
            if !kinds.insert(kind.kind.as_str()) {
                return Err(invalid(format!(
                    "{LAYOUT_FILE}: kind `{}` twice",
                    kind.kind
                )));
            }
            if !dirs.insert(kind.dir.as_str()) {
                return Err(invalid(format!("{LAYOUT_FILE}: dir `{}` twice", kind.dir)));
            }
        }
        Ok(layout)
    }

    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(LAYOUT_FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| FeedError::Io(format!("read {}: {e}", path.display())))?;
        Self::parse(&text)
    }

    pub fn kind(&self, kind: &str) -> Option<&LayoutKind> {
        self.kinds.iter().find(|k| k.kind == kind)
    }

    /// `rel_path` is `<dir>/<file>` with `/` separators.
    pub fn kind_for_path(&self, rel_path: &str) -> Option<&LayoutKind> {
        let (parent, file) = rel_path.rsplit_once('/')?;
        self.kinds
            .iter()
            .find(|k| k.dir == parent && file.len() > k.suffix.len() && file.ends_with(&k.suffix))
    }
}

/// A content file in the source directory.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceFile {
    pub path: String,
    pub kind: String,
    pub id: String,
    pub schema_version: u32,
    pub preinstall: bool,
    pub content: Value,
    pub content_obj_id: ObjId,
}

impl SourceFile {
    pub fn key(&self) -> ItemKey {
        ItemKey::new(self.kind.clone(), self.id.clone())
    }
}

pub fn parse_source_file(layout: &Layout, rel_path: &str, bytes: &[u8]) -> Result<SourceFile> {
    let kind = layout
        .kind_for_path(rel_path)
        .ok_or_else(|| invalid(format!("{rel_path}: not covered by {LAYOUT_FILE}")))?;
    let content: Value =
        serde_json::from_slice(bytes).map_err(|e| invalid(format!("{rel_path}: {e}")))?;
    let id = content
        .get(&kind.id_field)
        .and_then(Value::as_str)
        .ok_or_else(|| {
            invalid(format!(
                "{rel_path}: missing string field `{}`",
                kind.id_field
            ))
        })?
        .to_string();
    validate_id(&id)?;
    let schema_version = content
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| {
            invalid(format!(
                "{rel_path}: missing integer field `schema_version`"
            ))
        })?;
    let content_obj_id = content_obj_id(&content)?;
    Ok(SourceFile {
        path: rel_path.to_string(),
        kind: kind.kind.clone(),
        id,
        schema_version,
        preinstall: kind.preinstall,
        content,
        content_obj_id,
    })
}

/// Reads the layout and every content file it covers. A kind whose
/// directory does not exist simply has no files.
pub fn scan_dir(dir: &Path) -> Result<(Layout, Vec<SourceFile>)> {
    let layout = Layout::load(dir)?;
    let mut files = Vec::new();
    let mut keys = BTreeMap::new();
    for kind in &layout.kinds {
        let kind_dir = dir.join(&kind.dir);
        let entries = match std::fs::read_dir(&kind_dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(FeedError::Io(format!("read {}: {e}", kind_dir.display()))),
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.len() > kind.suffix.len() && n.ends_with(&kind.suffix))
            .collect();
        names.sort();
        for name in names {
            let rel = format!("{}/{name}", kind.dir);
            let bytes = std::fs::read(dir.join(&rel))
                .map_err(|e| FeedError::Io(format!("read {rel}: {e}")))?;
            let file = parse_source_file(&layout, &rel, &bytes)?;
            if let Some(other) = keys.insert(file.key(), rel.clone()) {
                return Err(invalid(format!(
                    "{} is defined by both {other} and {rel}",
                    file.key()
                )));
            }
            files.push(file);
        }
    }
    files.sort_by_key(|a| a.key());
    Ok((layout, files))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockEntry {
    pub kind: String,
    pub id: String,
    pub content_obj_id: ObjId,
    pub iat: u64,
}

impl LockEntry {
    pub fn key(&self) -> ItemKey {
        ItemKey::new(self.kind.clone(), self.id.clone())
    }
}

/// `feed.lock.json`: the `iat` of every item, advanced only when its content changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockFile {
    pub namespace: String,
    pub items: Vec<LockEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LockChanges {
    pub added: Vec<ItemKey>,
    pub changed: Vec<ItemKey>,
    pub removed: Vec<ItemKey>,
}

impl LockChanges {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }
}

impl LockFile {
    pub fn parse(text: &str) -> Result<Self> {
        let mut lock: LockFile =
            serde_json::from_str(text).map_err(|e| invalid(format!("{LOCK_FILE}: {e}")))?;
        validate_name("namespace", &lock.namespace)?;
        lock.items.sort_by_key(|a| a.key());
        for pair in lock.items.windows(2) {
            if pair[0].key() == pair[1].key() {
                return Err(invalid(format!("{LOCK_FILE}: {} twice", pair[0].key())));
            }
        }
        Ok(lock)
    }

    pub fn load(dir: &Path) -> Result<Option<Self>> {
        match std::fs::read_to_string(dir.join(LOCK_FILE)) {
            Ok(text) => Self::parse(&text).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(FeedError::Io(format!("read {LOCK_FILE}: {e}"))),
        }
    }

    pub fn get(&self, kind: &str, id: &str) -> Option<&LockEntry> {
        self.items.iter().find(|e| e.kind == kind && e.id == id)
    }

    /// Stable text form: sorted entries, pretty JSON, trailing newline.
    pub fn to_json_string(&self) -> String {
        let mut sorted = self.clone();
        sorted.items.sort_by_key(|a| a.key());
        let mut text = serde_json::to_string_pretty(&sorted).expect("lock file serializes");
        text.push('\n');
        text
    }

    /// New lock for `files`: unchanged content keeps its `iat`, changed or
    /// new content gets `now` (strictly above the previous `iat`).
    pub fn compute(
        namespace: &str,
        files: &[SourceFile],
        previous: Option<&LockFile>,
        now: u64,
    ) -> (LockFile, LockChanges) {
        let previous = previous.filter(|p| p.namespace == namespace);
        let mut changes = LockChanges::default();
        let mut items = Vec::with_capacity(files.len());
        for file in files {
            let old = previous.and_then(|p| p.get(&file.kind, &file.id));
            let iat = match old {
                Some(old) if old.content_obj_id == file.content_obj_id => old.iat,
                Some(old) => {
                    changes.changed.push(file.key());
                    now.max(old.iat + 1)
                }
                None => {
                    changes.added.push(file.key());
                    now
                }
            };
            items.push(LockEntry {
                kind: file.kind.clone(),
                id: file.id.clone(),
                content_obj_id: file.content_obj_id.clone(),
                iat,
            });
        }
        if let Some(previous) = previous {
            let present: BTreeSet<ItemKey> = files.iter().map(SourceFile::key).collect();
            changes.removed = previous
                .items
                .iter()
                .map(LockEntry::key)
                .filter(|k| !present.contains(k))
                .collect();
        }
        items.sort_by_key(|a| a.key());
        (
            LockFile {
                namespace: namespace.to_string(),
                items,
            },
            changes,
        )
    }
}

/// `config-feed lock <dir>`.
pub fn update_lock(dir: &Path, now: u64) -> Result<LockChanges> {
    let (layout, files) = scan_dir(dir)?;
    let previous = LockFile::load(dir)?;
    let (lock, changes) = LockFile::compute(&layout.namespace, &files, previous.as_ref(), now);
    let text = lock.to_json_string();
    let path = dir.join(LOCK_FILE);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        atomic_write(&path, text.as_bytes())?;
    }
    Ok(changes)
}

pub fn lock_problems(
    layout: &Layout,
    files: &[SourceFile],
    lock: Option<&LockFile>,
) -> Vec<String> {
    let Some(lock) = lock else {
        return vec![format!("{LOCK_FILE} is missing; run `config-feed lock`")];
    };
    let mut problems = Vec::new();
    if lock.namespace != layout.namespace {
        problems.push(format!(
            "{LOCK_FILE} is for namespace `{}`, the layout says `{}`",
            lock.namespace, layout.namespace
        ));
    }
    for file in files {
        match lock.get(&file.kind, &file.id) {
            None => problems.push(format!(
                "{} ({}): not in {LOCK_FILE}; run `config-feed lock`",
                file.key(),
                file.path
            )),
            Some(entry) if entry.content_obj_id != file.content_obj_id => problems.push(format!(
                "{} ({}): content changed since the lock; run `config-feed lock`",
                file.key(),
                file.path
            )),
            Some(_) => {}
        }
    }
    let present: BTreeSet<ItemKey> = files.iter().map(SourceFile::key).collect();
    for entry in &lock.items {
        if !present.contains(&entry.key()) {
            problems.push(format!(
                "{}: in {LOCK_FILE} but no such file; run `config-feed lock`",
                entry.key()
            ));
        }
    }
    problems
}

/// CI check: every content file is locked with its current content.
pub fn check_lock(dir: &Path) -> std::result::Result<(), Vec<String>> {
    let (layout, files) = scan_dir(dir).map_err(|e| vec![e.to_string()])?;
    let lock = LockFile::load(dir).map_err(|e| vec![e.to_string()])?;
    let problems = lock_problems(&layout, &files, lock.as_ref());
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Preinstalled items from files compiled into the binary. Kinds with
/// `preinstall: false` are skipped; a file that is not locked, or whose
/// content differs from the lock, is an error.
pub fn build_preinstalled(
    layout_json: &str,
    lock_json: &str,
    files: &[(&str, &[u8])],
) -> Result<Vec<FeedItem>> {
    let layout = Layout::parse(layout_json)?;
    let lock = LockFile::parse(lock_json)?;
    if lock.namespace != layout.namespace {
        return Err(invalid(format!(
            "{LOCK_FILE} is for namespace `{}`, the layout says `{}`",
            lock.namespace, layout.namespace
        )));
    }
    let mut keys = BTreeSet::new();
    let mut items = Vec::new();
    for (path, bytes) in files {
        let kind = layout
            .kind_for_path(path)
            .ok_or_else(|| invalid(format!("{path}: not covered by {LAYOUT_FILE}")))?;
        if !kind.preinstall {
            continue;
        }
        let file = parse_source_file(&layout, path, bytes)?;
        let entry = lock
            .get(&file.kind, &file.id)
            .ok_or_else(|| invalid(format!("{} ({path}): not in {LOCK_FILE}", file.key())))?;
        if entry.content_obj_id != file.content_obj_id {
            return Err(invalid(format!(
                "{} ({path}): content differs from {LOCK_FILE}",
                file.key()
            )));
        }
        if !keys.insert(file.key()) {
            return Err(invalid(format!("{} is given twice", file.key())));
        }
        items.push(build_item(
            &layout.namespace,
            &file.kind,
            &file.id,
            entry.iat,
            file.schema_version,
            file.content,
        )?);
    }
    items.sort_by_key(|a| a.key());
    Ok(items)
}

/// All items of a source directory (every kind), refusing a stale lock.
pub fn items_from_dir(dir: &Path) -> Result<(Layout, Vec<FeedItem>)> {
    let (layout, files) = scan_dir(dir)?;
    let lock = LockFile::load(dir)?;
    let problems = lock_problems(&layout, &files, lock.as_ref());
    if !problems.is_empty() {
        return Err(invalid(problems.join("\n")));
    }
    let lock = lock.expect("checked above");
    let mut items = Vec::with_capacity(files.len());
    for file in files {
        let iat = lock.get(&file.kind, &file.id).expect("checked above").iat;
        items.push(build_item(
            &layout.namespace,
            &file.kind,
            &file.id,
            iat,
            file.schema_version,
            file.content,
        )?);
    }
    Ok((layout, items))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildReport {
    pub namespace: String,
    pub compat_version: u32,
    pub channel: String,
    pub items: usize,
    pub written: usize,
    pub unsigned_snapshot: PathBuf,
}

/// `config-feed build`: writes `<feed_root>/<namespace>/items/<hash>.json`
/// and an unsigned `snapshot.unsigned.json` in the stream's directory
/// (`<namespace>/<channel>/`, or `<namespace>/v<N>/<channel>/` above
/// compatibility version 1).
pub fn build_folder(dir: &Path, channel: &str, feed_root: &Path) -> Result<BuildReport> {
    validate_channel(channel)?;
    let (layout, items) = items_from_dir(dir)?;
    let ns_root = feed_root.join(&layout.namespace);
    let mut written = 0;
    for item in &items {
        let path = ns_root.join(item_path(&item.obj_id));
        let text = item.canonical_json()?;
        match std::fs::read(&path) {
            Ok(existing) if existing == text.as_bytes() => continue,
            Ok(_) => {
                return Err(invalid(format!(
                    "{} exists with different content",
                    path.display()
                )))
            }
            Err(_) => {
                atomic_write(&path, text.as_bytes())?;
                written += 1;
            }
        }
    }
    let mut entries: Vec<SnapshotEntry> = items.iter().map(SnapshotEntry::for_item).collect();
    entries.sort_by_key(|a| a.key());
    let unsigned = UnsignedSnapshot {
        namespace: layout.namespace.clone(),
        channel: channel.to_string(),
        items: entries,
        compat: compat_claim(layout.compat_version),
    };
    let unsigned_path = ns_root
        .join(stream_path(layout.compat_version, channel))
        .join(UNSIGNED_SNAPSHOT_FILE);
    write_json(&unsigned_path, &unsigned)?;
    Ok(BuildReport {
        namespace: layout.namespace,
        compat_version: layout.compat_version,
        channel: channel.to_string(),
        items: items.len(),
        written,
        unsigned_snapshot: unsigned_path,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignReport {
    pub snapshot: PathBuf,
    pub iat: u64,
    pub exp: u64,
    pub items: usize,
}

fn check_folder_item(
    ns_root: &Path,
    namespace: &str,
    entry: &SnapshotEntry,
) -> std::result::Result<(), String> {
    let path = ns_root.join(&entry.path);
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let item = parse_item(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if item.obj_id != entry.obj_id {
        return Err(format!(
            "{}: ObjId is {}, the snapshot says {}",
            path.display(),
            item.obj_id,
            entry.obj_id
        ));
    }
    if item.header.namespace != namespace || !entry.matches_header(&item.header) {
        return Err(format!(
            "{}: header does not match the snapshot",
            path.display()
        ));
    }
    Ok(())
}

/// `config-feed sign`: signs the unsigned snapshot of one stream, replaces
/// its `snapshot.jwt` by rename and removes the unsigned file.
#[allow(clippy::too_many_arguments)]
pub fn sign_folder(
    feed_root: &Path,
    namespace: &str,
    channel: &str,
    compat_version: u32,
    key: &EncodingKey,
    kid: &str,
    publisher: &str,
    exp_days: u64,
    now: u64,
) -> Result<SignReport> {
    validate_name("namespace", namespace)?;
    validate_channel(channel)?;
    if compat_version < BASE_COMPAT_VERSION {
        return Err(invalid(format!(
            "compat version must be at least {BASE_COMPAT_VERSION}"
        )));
    }
    let ns_root = feed_root.join(namespace);
    let channel_dir = ns_root.join(stream_path(compat_version, channel));
    let unsigned_path = channel_dir.join(UNSIGNED_SNAPSHOT_FILE);
    let text = std::fs::read_to_string(&unsigned_path)
        .map_err(|e| FeedError::Io(format!("read {}: {e}", unsigned_path.display())))?;
    let unsigned: UnsignedSnapshot = serde_json::from_str(&text)
        .map_err(|e| invalid(format!("{}: {e}", unsigned_path.display())))?;
    unsigned
        .validate_compat()
        .map_err(|e| invalid(format!("{}: {e}", unsigned_path.display())))?;
    if unsigned.namespace != namespace
        || unsigned.channel != channel
        || unsigned.compat_version() != compat_version
    {
        return Err(invalid(format!(
            "{} is for {}/{} (compat version {})",
            unsigned_path.display(),
            unsigned.namespace,
            unsigned.channel,
            unsigned.compat_version()
        )));
    }
    for entry in &unsigned.items {
        check_folder_item(&ns_root, namespace, entry).map_err(invalid)?;
    }
    let snapshot_path = channel_dir.join(SNAPSHOT_FILE);
    let mut iat = unsigned
        .items
        .iter()
        .map(|e| e.iat)
        .max()
        .unwrap_or(0)
        .max(now);
    if let Ok(existing) = std::fs::read_to_string(&snapshot_path) {
        if let Ok((old, _)) = decode_snapshot_unverified(&existing) {
            if old.publisher == publisher && iat <= old.iat {
                iat = old.iat + 1;
            }
        }
    }
    let exp = iat + exp_days.max(1) * DAY_SECS;
    let claims = SnapshotClaims {
        publisher: publisher.to_string(),
        namespace: namespace.to_string(),
        channel: channel.to_string(),
        iat,
        exp,
        items: unsigned.items,
        compat: compat_claim(compat_version),
    };
    let jwt = sign_snapshot(&claims, key, kid)?;
    atomic_write(&snapshot_path, jwt.as_bytes())?;
    std::fs::remove_file(&unsigned_path)?;
    Ok(SignReport {
        snapshot: snapshot_path,
        iat,
        exp,
        items: claims.items.len(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FolderSnapshotReport {
    pub namespace: String,
    pub compat_version: u32,
    pub channel: String,
    pub publisher: String,
    pub iat: u64,
    pub exp: u64,
    pub expired: bool,
    pub items: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FolderReport {
    pub snapshots: Vec<FolderSnapshotReport>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

impl FolderReport {
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty() && !self.snapshots.is_empty()
    }
}

fn sorted_dirs(path: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn verify_stream(
    report: &mut FolderReport,
    ns_root: &Path,
    namespace: &str,
    compat_version: u32,
    channel: String,
    channel_dir: &Path,
    trust: &dyn TrustStore,
    now: u64,
) {
    let where_ = format!("{namespace}/{}", stream_path(compat_version, &channel));
    if channel_dir.join(UNSIGNED_SNAPSHOT_FILE).exists() {
        report.warnings.push(format!(
            "{where_}: {UNSIGNED_SNAPSHOT_FILE} is not signed yet"
        ));
    }
    let Ok(jwt) = std::fs::read_to_string(channel_dir.join(SNAPSHOT_FILE)) else {
        return;
    };
    let verified = match verify_snapshot(
        &jwt,
        trust,
        namespace,
        Some(&channel),
        compat_version,
        now,
    ) {
        Ok(v) => v,
        Err(rejection) => {
            report.errors.push(format!("{where_}: {rejection}"));
            return;
        }
    };
    let mut ok = true;
    for entry in &verified.claims.items {
        if let Err(e) = check_folder_item(ns_root, namespace, entry) {
            report.errors.push(format!("{where_}: {} {e}", entry.key()));
            ok = false;
        }
    }
    let expired = verified.claims.is_expired(now);
    if expired {
        report.warnings.push(format!(
            "{where_}: snapshot expired at {}",
            verified.claims.exp
        ));
    }
    if ok {
        report.snapshots.push(FolderSnapshotReport {
            namespace: namespace.to_string(),
            compat_version,
            channel,
            publisher: verified.claims.publisher.clone(),
            iat: verified.claims.iat,
            exp: verified.claims.exp,
            expired,
            items: verified.claims.items.len(),
        });
    }
}

/// `config-feed verify`: applies the client rules to every
/// `<namespace>/<channel>/snapshot.jwt` (compatibility version 1) and
/// `<namespace>/v<N>/<channel>/snapshot.jwt` under `feed_root`.
pub fn verify_folder(feed_root: &Path, trust: &dyn TrustStore, now: u64) -> FolderReport {
    let mut report = FolderReport::default();
    for (namespace, ns_root) in sorted_dirs(feed_root) {
        if validate_name("namespace", &namespace).is_err() {
            continue;
        }
        for (name, dir) in sorted_dirs(&ns_root) {
            if name == ITEMS_DIR {
                continue;
            }
            match compat_dir_version(&name) {
                Some(version) if version > BASE_COMPAT_VERSION => {
                    for (channel, channel_dir) in sorted_dirs(&dir) {
                        if validate_channel(&channel).is_ok() {
                            verify_stream(
                                &mut report,
                                &ns_root,
                                &namespace,
                                version,
                                channel,
                                &channel_dir,
                                trust,
                                now,
                            );
                        }
                    }
                }
                Some(_) => report.errors.push(format!(
                    "{namespace}/{name}: compatibility version {BASE_COMPAT_VERSION} is published at {namespace}/<channel>/"
                )),
                None if validate_name("channel", &name).is_ok() => verify_stream(
                    &mut report,
                    &ns_root,
                    &namespace,
                    BASE_COMPAT_VERSION,
                    name,
                    &dir,
                    trust,
                    now,
                ),
                None => {}
            }
        }
    }
    if report.snapshots.is_empty() && report.errors.is_empty() {
        report.errors.push(format!(
            "no {SNAPSHOT_FILE} found under {}",
            feed_root.display()
        ));
    }
    report
}
