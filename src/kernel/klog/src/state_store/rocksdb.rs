use super::KLogQueryBudget;
use super::store::{
    KLOG_STATE_SCHEMA_VERSION, KLogQuery, KLogQueryOrder, KLogRequestDedup, KLogSnapshotBuild,
    KLogStateMachineMeta, KLogStateSnapshot, KLogStateSnapshotData, KLogStateStore,
    KLogStateUpdate, REQUEST_DEDUP_WINDOW_MS, validate_snapshot_meta,
};
use crate::snapshot_io::{
    Reservation, SnapshotLimits, SnapshotPath, SnapshotPayload, SnapshotResources, directory_bytes,
};
use crate::{KLogEntry, KLogError, KLogLevel, KLogMetaEntry, KResult};
use rocksdb::backup::{BackupEngine, BackupEngineOptions, RestoreOptions};
use rocksdb::checkpoint::Checkpoint;
use rocksdb::{
    ColumnFamilyDescriptor, DB, Direction, Env, IteratorMode, Options, WriteBatch, WriteOptions,
};
use std::io::{Read, Write};
mod generation;
pub use generation::RocksDbStateStore;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::Ordering;

const KEY_PREFIX_ENTRY: u8 = b'e';
const KEY_SCHEMA_VERSION: &[u8] = b"m:schema_version";
const KEY_NEXT_LOG_ID_META: &[u8] = b"m:next_log_id";
const KEY_STATE_MACHINE_META: &[u8] = b"m:state_machine_meta";
const KEY_REQUEST_DEDUP_PREFIX: &[u8] = b"m:req:";
const KEY_DATA_META_PREFIX: &[u8] = b"d:";
const CF_LOGS: &str = "logs";
const CF_META: &str = "meta";
const CF_INDEX_LEVEL: &str = "idx_level";
const CF_INDEX_SOURCE: &str = "idx_source";

const CHECKPOINT_SNAPSHOT_PREFIX: &[u8] = b"KLOG_RDB_CP5";

const BACKUP_ENGINE_SNAPSHOT_PREFIX: &[u8] = b"KLOG_RDB_BK5";

type RequestDedupMeta = KLogRequestDedup;

fn entry_key(id: u64) -> [u8; 9] {
    let mut key = [0u8; 9];
    key[0] = KEY_PREFIX_ENTRY;
    key[1..].copy_from_slice(&id.to_be_bytes());
    key
}

fn decode_entry_key(key: &[u8]) -> Option<u64> {
    if key.len() != 9 || key[0] != KEY_PREFIX_ENTRY {
        return None;
    }

    let mut id = [0u8; 8];
    id.copy_from_slice(&key[1..]);
    Some(u64::from_be_bytes(id))
}

fn klog_err(msg: impl Into<String>) -> KLogError {
    KLogError::InvalidFormat(msg.into())
}

fn klog_err_with_context<E: std::fmt::Display>(context: impl Into<String>, err: E) -> KLogError {
    let msg = format!("{}: {}", context.into(), err);
    error!("{}", msg);
    klog_err(msg)
}

fn decode_u64_be(bytes: &[u8]) -> KResult<u64> {
    if bytes.len() != 8 {
        let msg = format!("Invalid u64 bytes length: {}", bytes.len());
        error!("{}", msg);
        return Err(klog_err(msg));
    }
    let mut v = [0u8; 8];
    v.copy_from_slice(bytes);
    Ok(u64::from_be_bytes(v))
}

fn summarize_entry_ids(entries: &[KLogEntry]) -> String {
    let Some(first) = entries.first() else {
        return "none".to_string();
    };
    let Some(last) = entries.last() else {
        return "none".to_string();
    };

    format!("{}..={} ({} entries)", first.id, last.id, entries.len())
}

const KEY_EXPIRY_PREFIX: &[u8] = b"m:exp:";

fn expiry_key(seen_at_ms: u64, key: &str) -> Vec<u8> {
    [KEY_EXPIRY_PREFIX, &seen_at_ms.to_be_bytes(), key.as_bytes()].concat()
}

fn request_dedup_meta_key(request_id: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(KEY_REQUEST_DEDUP_PREFIX.len() + request_id.len());
    key.extend_from_slice(KEY_REQUEST_DEDUP_PREFIX);
    key.extend_from_slice(request_id.as_bytes());
    key
}

fn data_meta_key(key: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(KEY_DATA_META_PREFIX.len() + key.len());
    out.extend_from_slice(KEY_DATA_META_PREFIX);
    out.extend_from_slice(key.as_bytes());
    out
}

fn decode_data_meta_key(raw: &[u8]) -> Option<&str> {
    if !raw.starts_with(KEY_DATA_META_PREFIX) {
        return None;
    }
    std::str::from_utf8(&raw[KEY_DATA_META_PREFIX.len()..]).ok()
}

fn normalize_request_id(request_id: Option<&str>) -> Option<&str> {
    request_id.map(|v| v.trim()).filter(|v| !v.is_empty())
}

fn normalize_source(source: Option<&str>) -> Option<&str> {
    source.map(|v| v.trim()).filter(|v| !v.is_empty())
}

fn level_index_code(level: KLogLevel) -> u8 {
    match level {
        KLogLevel::Trace => 1,
        KLogLevel::Debug => 2,
        KLogLevel::Info => 3,
        KLogLevel::Warn => 4,
        KLogLevel::Error => 5,
        KLogLevel::Fatal => 6,
    }
}

fn level_index_key(level: KLogLevel, id: u64) -> [u8; 9] {
    let mut key = [0u8; 9];
    key[0] = level_index_code(level);
    key[1..].copy_from_slice(&id.to_be_bytes());
    key
}

fn decode_level_index_id(key: &[u8], level: KLogLevel) -> Option<u64> {
    if key.len() != 9 || key[0] != level_index_code(level) {
        return None;
    }
    let mut id = [0u8; 8];
    id.copy_from_slice(&key[1..]);
    Some(u64::from_be_bytes(id))
}

fn source_index_prefix(source: &str) -> Vec<u8> {
    let source_bytes = source.as_bytes();
    let mut key = Vec::with_capacity(4 + source_bytes.len());
    key.extend_from_slice(&(source_bytes.len() as u32).to_be_bytes());
    key.extend_from_slice(source_bytes);
    key
}

fn source_index_key(source: &str, id: u64) -> Vec<u8> {
    let mut key = source_index_prefix(source);
    key.extend_from_slice(&id.to_be_bytes());
    key
}

fn decode_source_index_id(key: &[u8], source: &str) -> Option<u64> {
    let prefix = source_index_prefix(source);
    if key.len() != prefix.len() + 8 || !key.starts_with(&prefix) {
        return None;
    }
    let mut id = [0u8; 8];
    id.copy_from_slice(&key[prefix.len()..]);
    Some(u64::from_be_bytes(id))
}

fn entry_matches_query(entry: &KLogEntry, query: &KLogQuery) -> bool {
    if let Some(level) = query.level
        && entry.level != level
    {
        return false;
    }
    if let Some(source) = query
        .source
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        let entry_source = normalize_source(entry.source.as_deref());
        if entry_source != Some(source) {
            return false;
        }
    }

    let attr_key = query
        .attr_key
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let attr_value = query
        .attr_value
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if attr_key.is_none() && attr_value.is_some() {
        return false;
    }
    if let Some(attr_key) = attr_key {
        let Some(actual) = entry.attrs.get(attr_key) else {
            return false;
        };
        if let Some(expected) = attr_value
            && actual != expected
        {
            return false;
        }
    }

    true
}

fn decode_meta_entry(raw: &[u8]) -> KResult<KLogMetaEntry> {
    let (item, _): (KLogMetaEntry, usize) =
        bincode::serde::decode_from_slice(raw, bincode::config::legacy())
            .map_err(|e| klog_err_with_context("Failed to decode rocksdb data meta entry", e))?;
    Ok(item)
}

struct SnapshotScratch {
    root: PathBuf,
    reservation: Option<Reservation>,
    _root_lock: Option<Arc<fs::File>>,
}

impl SnapshotScratch {
    fn payload(&self) -> PathBuf {
        self.root.join("payload")
    }
}

impl Drop for SnapshotScratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.root) {
            if let Some(reservation) = self.reservation.take() {
                std::mem::forget(reservation);
            }
            warn!(
                "Failed to remove snapshot scratch {}: {error}",
                self.root.display()
            );
        }
    }
}

fn prepare_snapshot_workspace(db_path: &Path) -> Result<PathBuf, String> {
    let root = db_path.join(".snapshot-work");
    match fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(format!(
                "Snapshot workspace must be a directory, not a link: {}",
                root.display()
            ));
        }
        Ok(_) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&root).map_err(|e| format!("Create snapshot workspace: {e}"))?;
        }
        Err(error) => return Err(format!("Inspect snapshot workspace: {error}")),
    }
    for entry in fs::read_dir(&root).map_err(|e| format!("Read snapshot workspace: {e}"))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|s| s.strip_prefix("stage-")) else {
            continue;
        };
        if uuid::Uuid::parse_str(id).is_err() {
            continue;
        }
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let result = if kind.is_dir() {
            fs::remove_dir_all(entry.path())
        } else {
            fs::remove_file(entry.path())
        };
        result.map_err(|e| {
            format!(
                "Clean abandoned snapshot workspace {}: {e}",
                entry.path().display()
            )
        })?;
    }
    Ok(root)
}

fn open_rocksdb_with_cfs(path: &Path, create_if_missing: bool) -> Result<DB, String> {
    if create_if_missing {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                let msg = format!(
                    "Failed to create rocksdb parent dir {}: {}",
                    parent.display(),
                    e
                );
                error!("{}", msg);
                msg
            })?;
        }
    }

    let mut opts = Options::default();
    opts.create_if_missing(create_if_missing);
    opts.create_missing_column_families(create_if_missing);
    opts.set_atomic_flush(true);
    opts.set_max_open_files(crate::util::ROCKSDB_MAX_OPEN_FILES);

    let mut logs_cf_opts = Options::default();
    logs_cf_opts.set_write_buffer_size(64 * 1024 * 1024);
    let mut meta_cf_opts = Options::default();
    meta_cf_opts.set_write_buffer_size(4 * 1024 * 1024);
    let mut idx_cf_opts = Options::default();
    idx_cf_opts.set_write_buffer_size(8 * 1024 * 1024);

    let cfs = vec![
        ColumnFamilyDescriptor::new(CF_LOGS, logs_cf_opts),
        ColumnFamilyDescriptor::new(CF_META, meta_cf_opts),
        ColumnFamilyDescriptor::new(CF_INDEX_LEVEL, idx_cf_opts.clone()),
        ColumnFamilyDescriptor::new(CF_INDEX_SOURCE, idx_cf_opts),
    ];

    DB::open_cf_descriptors(&opts, path, cfs).map_err(|e| {
        let msg = format!(
            "Failed to open rocksdb at {} with cfs: {}",
            path.display(),
            e
        );
        error!("{}", msg);
        msg
    })
}

fn build_write_options(sync_write: bool) -> WriteOptions {
    let mut opts = WriteOptions::default();
    opts.set_sync(sync_write);
    opts
}

fn validate_state_schema(db: &DB, allow_empty: bool) -> Result<(), String> {
    let cf = db.cf_handle(CF_META).ok_or("Missing meta column family")?;
    match db
        .get_cf(&cf, KEY_SCHEMA_VERSION)
        .map_err(|e| e.to_string())?
    {
        Some(raw) if raw.as_slice() == KLOG_STATE_SCHEMA_VERSION.to_be_bytes() => Ok(()),
        Some(_) => Err("Unsupported klog state schema: expected version 4".into()),
        None => {
            if !allow_empty {
                return Err("Missing klog state schema version".into());
            }
            for name in ["default", CF_LOGS, CF_META, CF_INDEX_LEVEL, CF_INDEX_SOURCE] {
                let cf = db.cf_handle(name).ok_or("Missing state column family")?;
                if db.iterator_cf(&cf, IteratorMode::Start).next().is_some() {
                    return Err("Missing klog state schema version in non-empty store".into());
                }
            }
            db.put_cf_opt(
                &cf,
                KEY_SCHEMA_VERSION,
                KLOG_STATE_SCHEMA_VERSION.to_be_bytes(),
                &build_write_options(true),
            )
            .map_err(|e| e.to_string())
        }
    }
}

fn create_rocksdb(path: &Path) -> Result<DB, String> {
    let db = open_rocksdb_with_cfs(path, true)?;
    validate_state_schema(&db, true)?;
    Ok(db)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RocksDbSnapshotMode {
    Enumerate,
    Checkpoint,
    BackupEngine,
}

trait RocksDbSnapshotStrategy: Send + Sync {
    fn mode(&self) -> RocksDbSnapshotMode;

    fn build_snapshot(&self, store: &RocksDbGeneration) -> KResult<KLogStateSnapshot>;

    fn try_install_snapshot(
        &self,
        store: &RocksDbGeneration,
        snapshot: &KLogStateSnapshot,
        expected: Option<&KLogStateMachineMeta>,
    ) -> KResult<bool>;
}

#[derive(Debug, Default)]
struct EnumerateSnapshotStrategy;

#[derive(Debug, Default)]
struct CheckpointSnapshotStrategy;

/// RocksDB-backed state store for high-write kernel logs.
#[derive(Clone)]
struct RocksDbGeneration {
    db: Arc<DB>,
    lifetime: Option<Arc<SnapshotPath>>,
    root_lock: Option<Arc<fs::File>>,
    resources: Arc<SnapshotResources>,
    workspace: PathBuf,
    snapshot_mode: RocksDbSnapshotMode,
    sync_write: bool,
    snapshot_builder: Arc<dyn RocksDbSnapshotStrategy>,
    snapshot_installers: Vec<Arc<dyn RocksDbSnapshotStrategy>>,
    #[cfg(test)]
    fail_next_state_write: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    fail_dedup_read: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    fail_after_state_write: Arc<std::sync::atomic::AtomicBool>,
}

impl std::fmt::Debug for RocksDbGeneration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RocksDbGeneration")
            .field("snapshot_mode", &self.snapshot_mode)
            .field("sync_write", &self.sync_write)
            .finish()
    }
}

impl RocksDbGeneration {
    #[cfg(test)]
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        Self::open_with_mode_and_sync(path, RocksDbSnapshotMode::Checkpoint, true)
    }

    #[cfg(test)]
    pub fn open_with_mode_and_sync<P: AsRef<Path>>(
        path: P,
        snapshot_mode: RocksDbSnapshotMode,
        sync_write: bool,
    ) -> Result<Self, String> {
        info!(
            "RocksDbGeneration open_with_mode: path={}, snapshot_mode={:?}, sync_write={}",
            path.as_ref().display(),
            snapshot_mode,
            sync_write
        );
        let db = create_rocksdb(path.as_ref())?;
        let workspace = prepare_snapshot_workspace(path.as_ref())?;

        let snapshot_builder = strategy_for_mode(snapshot_mode);
        let mut snapshot_installers = Vec::new();
        snapshot_installers.push(snapshot_builder.clone());

        for mode in [
            RocksDbSnapshotMode::Enumerate,
            RocksDbSnapshotMode::Checkpoint,
            RocksDbSnapshotMode::BackupEngine,
        ] {
            if mode != snapshot_mode {
                snapshot_installers.push(strategy_for_mode(mode));
            }
        }

        Ok(Self {
            db: Arc::new(db),
            lifetime: None,
            root_lock: None,
            resources: SnapshotResources::new(SnapshotLimits::default()).unwrap(),
            workspace,
            snapshot_mode,
            sync_write,
            snapshot_builder,
            snapshot_installers,
            #[cfg(test)]
            fail_next_state_write: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(test)]
            fail_dedup_read: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(test)]
            fail_after_state_write: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    #[cfg(test)]
    pub(crate) fn test_index_counts(&self) -> KResult<(usize, usize, usize)> {
        let count = |name, prefix: &[u8]| -> KResult<usize> {
            let cf = self.db.cf_handle(name).unwrap();
            let mut count = 0;
            for item in self
                .db
                .iterator_cf(&cf, IteratorMode::From(prefix, Direction::Forward))
            {
                let (key, _) = item.map_err(|e| klog_err_with_context("Count index", e))?;
                if !key.starts_with(prefix) {
                    break;
                }
                count += 1;
            }
            Ok(count)
        };
        Ok((
            count(CF_INDEX_LEVEL, b"")?,
            count(CF_INDEX_SOURCE, b"")?,
            count(CF_META, KEY_EXPIRY_PREFIX)?,
        ))
    }

    #[cfg(test)]
    pub(crate) fn fail_next_state_write(&self) {
        self.fail_next_state_write.store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn fail_next_dedup_read(&self) {
        self.fail_dedup_read.store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn fail_after_state_write(&self) {
        self.fail_after_state_write.store(true, Ordering::SeqCst);
    }

    fn write_state_batch(&self, batch: WriteBatch) -> KResult<()> {
        #[cfg(test)]
        if self.fail_next_state_write.swap(false, Ordering::SeqCst) {
            return Err(klog_err(
                "Injected state batch failure before atomic commit",
            ));
        }
        self.db
            .write_opt(batch, &self.write_options())
            .map_err(|e| klog_err_with_context("Failed to commit state batch", e))?;
        #[cfg(test)]
        if self.fail_after_state_write.swap(false, Ordering::SeqCst) {
            return Err(klog_err("Injected failure after atomic state commit"));
        }
        Ok(())
    }

    fn stage_entry(&self, batch: &mut WriteBatch, entry: &KLogEntry) -> KResult<()> {
        let logs = self
            .db
            .cf_handle(CF_LOGS)
            .ok_or_else(|| klog_err("Missing logs cf"))?;
        let level = self
            .db
            .cf_handle(CF_INDEX_LEVEL)
            .ok_or_else(|| klog_err("Missing level cf"))?;
        let source = self
            .db
            .cf_handle(CF_INDEX_SOURCE)
            .ok_or_else(|| klog_err("Missing source cf"))?;
        let value = bincode::serde::encode_to_vec(entry, bincode::config::legacy())
            .map_err(|e| klog_err_with_context("Encode state entry", e))?;
        batch.put_cf(&logs, entry_key(entry.id), value);
        batch.put_cf(&level, level_index_key(entry.level, entry.id), []);
        if let Some(value) = normalize_source(entry.source.as_deref()) {
            batch.put_cf(&source, source_index_key(value, entry.id), []);
        }
        Ok(())
    }

    fn stage_dedup(
        &self,
        batch: &mut WriteBatch,
        key: &str,
        record: &KLogRequestDedup,
    ) -> KResult<()> {
        let cf = self
            .db
            .cf_handle(CF_META)
            .ok_or_else(|| klog_err("Missing meta cf"))?;
        self.stage_delete_dedup(batch, key)?;
        let bytes = bincode::serde::encode_to_vec(record, bincode::config::legacy())
            .map_err(|e| klog_err_with_context("Encode dedup", e))?;
        batch.put_cf(&cf, request_dedup_meta_key(key), bytes);
        batch.put_cf(&cf, expiry_key(record.seen_at_ms, key), []);
        Ok(())
    }

    fn stage_delete_dedup(&self, batch: &mut WriteBatch, key: &str) -> KResult<()> {
        let cf = self
            .db
            .cf_handle(CF_META)
            .ok_or_else(|| klog_err("Missing meta cf"))?;
        if let Some(raw) = self
            .db
            .get_cf(&cf, request_dedup_meta_key(key))
            .map_err(|e| klog_err_with_context("Read dedup before removal", e))?
        {
            let (record, _): (KLogRequestDedup, usize) =
                bincode::serde::decode_from_slice(&raw, bincode::config::legacy())
                    .map_err(|e| klog_err_with_context("Decode dedup before removal", e))?;
            batch.delete_cf(&cf, expiry_key(record.seen_at_ms, key));
        }
        batch.delete_cf(&cf, request_dedup_meta_key(key));
        Ok(())
    }

    fn stage_delete_entry(&self, batch: &mut WriteBatch, entry: &KLogEntry) -> KResult<()> {
        for (name, key) in [
            (CF_LOGS, entry_key(entry.id).to_vec()),
            (
                CF_INDEX_LEVEL,
                level_index_key(entry.level, entry.id).to_vec(),
            ),
        ] {
            let cf = self
                .db
                .cf_handle(name)
                .ok_or_else(|| klog_err("Missing log index cf"))?;
            batch.delete_cf(&cf, key);
        }
        if let Some(source) = normalize_source(entry.source.as_deref()) {
            let cf = self
                .db
                .cf_handle(CF_INDEX_SOURCE)
                .ok_or_else(|| klog_err("Missing source cf"))?;
            batch.delete_cf(&cf, source_index_key(source, entry.id));
        }
        Ok(())
    }

    fn read_request_dedup(&self) -> KResult<std::collections::BTreeMap<String, KLogRequestDedup>> {
        let cf = self
            .db
            .cf_handle(CF_META)
            .ok_or_else(|| klog_err("Missing meta cf"))?;
        let mut records = std::collections::BTreeMap::new();
        for item in self.db.iterator_cf(
            &cf,
            IteratorMode::From(KEY_REQUEST_DEDUP_PREFIX, Direction::Forward),
        ) {
            let (key, value) = item.map_err(|e| klog_err_with_context("Read dedup records", e))?;
            if !key.starts_with(KEY_REQUEST_DEDUP_PREFIX) {
                break;
            }
            let id = std::str::from_utf8(&key[KEY_REQUEST_DEDUP_PREFIX.len()..])
                .map_err(|e| klog_err_with_context("Decode dedup key", e))?;
            let (record, _): (KLogRequestDedup, usize) =
                bincode::serde::decode_from_slice(&value, bincode::config::legacy())
                    .map_err(|e| klog_err_with_context("Decode dedup record", e))?;
            records.insert(id.to_string(), record);
        }
        Ok(records)
    }

    fn write_options(&self) -> WriteOptions {
        build_write_options(self.sync_write)
    }

    fn read_persisted_next_log_id(&self) -> KResult<Option<u64>> {
        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let value = self
            .db
            .get_cf(&meta_cf, KEY_NEXT_LOG_ID_META)
            .map_err(|e| klog_err_with_context("Failed to read rocksdb next_log_id metadata", e))?;
        let Some(raw) = value else {
            return Ok(None);
        };
        let next_log_id = decode_u64_be(raw.as_ref())?;
        Ok(Some(next_log_id))
    }

    fn scan_next_log_id_from_entries(&self) -> KResult<u64> {
        let logs_cf = self.db.cf_handle(CF_LOGS).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_LOGS);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let mut max_id = 0u64;
        for item in self.db.iterator_cf(&logs_cf, IteratorMode::Start) {
            let (k, _) = item.map_err(|e| {
                klog_err_with_context("Failed to iterate rocksdb while scanning next_log_id", e)
            })?;
            if let Some(id) = decode_entry_key(&k) {
                if id > max_id {
                    max_id = id;
                }
            }
        }

        Ok(max_id.saturating_add(1).max(1))
    }

    fn persist_next_log_id(&self, next_log_id: u64) -> KResult<()> {
        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let write_opts = self.write_options();
        self.db
            .put_cf_opt(
                &meta_cf,
                KEY_NEXT_LOG_ID_META,
                next_log_id.to_be_bytes(),
                &write_opts,
            )
            .map_err(|e| klog_err_with_context("Failed to persist rocksdb next_log_id metadata", e))
    }

    fn read_persisted_state_machine_meta(&self) -> KResult<Option<KLogStateMachineMeta>> {
        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;

        let value = self
            .db
            .get_cf(&meta_cf, KEY_STATE_MACHINE_META)
            .map_err(|e| {
                klog_err_with_context("Failed to read rocksdb state-machine metadata", e)
            })?;
        let Some(raw) = value else {
            return Ok(None);
        };

        let (meta, _): (KLogStateMachineMeta, usize) = bincode::serde::decode_from_slice(
            raw.as_ref(),
            bincode::config::legacy().with_limit::<1048576>(),
        )
        .map_err(|e| klog_err_with_context("Failed to decode rocksdb state-machine metadata", e))?;
        Ok(Some(meta))
    }

    fn persist_state_machine_meta(&self, meta: &KLogStateMachineMeta) -> KResult<()> {
        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;

        let bytes =
            bincode::serde::encode_to_vec(meta, bincode::config::legacy()).map_err(|e| {
                klog_err_with_context("Failed to encode rocksdb state-machine metadata", e)
            })?;
        let write_opts = self.write_options();
        self.db
            .put_cf_opt(&meta_cf, KEY_STATE_MACHINE_META, bytes, &write_opts)
            .map_err(|e| {
                klog_err_with_context("Failed to persist rocksdb state-machine metadata", e)
            })
    }

    fn resolve_next_log_id(&self) -> KResult<u64> {
        let from_entries = self.scan_next_log_id_from_entries()?;
        let from_meta = self.read_persisted_next_log_id()?.unwrap_or(1);
        let resolved = from_entries.max(from_meta).max(1);

        if resolved != from_meta {
            self.persist_next_log_id(resolved)?;
            info!(
                "RocksDbGeneration next_log_id metadata reconciled: meta={}, entries={}, resolved={}",
                from_meta, from_entries, resolved
            );
        } else {
            debug!(
                "RocksDbGeneration next_log_id metadata loaded: {}",
                resolved
            );
        }

        Ok(resolved)
    }

    fn read_all_entries(&self) -> KResult<Vec<KLogEntry>> {
        debug!(
            "RocksDbGeneration read_all_entries start: snapshot_mode={:?}",
            self.snapshot_mode
        );
        let logs_cf = self.db.cf_handle(CF_LOGS).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_LOGS);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let mut entries = Vec::new();
        for item in self.db.iterator_cf(&logs_cf, IteratorMode::Start) {
            let (k, v) =
                item.map_err(|e| klog_err_with_context("Failed to iterate rocksdb entry", e))?;

            if decode_entry_key(&k).is_none() {
                continue;
            }

            let (entry, _): (KLogEntry, usize) =
                bincode::serde::decode_from_slice(v.as_ref(), bincode::config::legacy()).map_err(
                    |e| klog_err_with_context("Failed to deserialize state entry from rocksdb", e),
                )?;
            entries.push(entry);
        }
        debug!(
            "RocksDbGeneration read_all_entries done: snapshot_mode={:?}, entries={}",
            self.snapshot_mode,
            summarize_entry_ids(&entries)
        );

        Ok(entries)
    }

    fn read_all_meta_entries(&self) -> KResult<Vec<KLogMetaEntry>> {
        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;

        let mut out = Vec::new();
        let iter = self.db.iterator_cf(
            &meta_cf,
            IteratorMode::From(KEY_DATA_META_PREFIX, Direction::Forward),
        );
        for item in iter {
            let (k, v) =
                item.map_err(|e| klog_err_with_context("Failed to iterate rocksdb meta entry", e))?;
            if !k.as_ref().starts_with(KEY_DATA_META_PREFIX) {
                break;
            }

            let Some(key) = decode_data_meta_key(k.as_ref()) else {
                continue;
            };
            let entry = decode_meta_entry(v.as_ref())?;
            if entry.key != key {
                warn!(
                    "RocksDbGeneration meta key mismatch, key_from_index='{}', key_in_value='{}'",
                    key, entry.key
                );
            }
            out.push(entry);
        }
        out.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(out)
    }

    fn clear_entries_in_batch(&self, batch: &mut WriteBatch) -> KResult<()> {
        debug!(
            "RocksDbGeneration clear_entries_in_batch start: snapshot_mode={:?}",
            self.snapshot_mode
        );
        let logs_cf = self.db.cf_handle(CF_LOGS).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_LOGS);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let mut deleted = 0usize;
        for item in self.db.iterator_cf(&logs_cf, IteratorMode::Start) {
            let (k, _) = item.map_err(|e| {
                klog_err_with_context("Failed to iterate rocksdb while clearing entries", e)
            })?;
            if decode_entry_key(&k).is_some() {
                batch.delete_cf(&logs_cf, k);
                deleted += 1;
            }
        }
        debug!(
            "RocksDbGeneration clear_entries_in_batch done: deleted_entries={}",
            deleted
        );
        Ok(())
    }

    fn clear_request_dedup_in_batch(&self, batch: &mut WriteBatch) -> KResult<()> {
        let cf = self
            .db
            .cf_handle(CF_META)
            .ok_or_else(|| klog_err("Missing meta cf"))?;
        for item in self.db.iterator_cf(
            &cf,
            IteratorMode::From(KEY_EXPIRY_PREFIX, Direction::Forward),
        ) {
            let (key, _) = item.map_err(|e| klog_err_with_context("Clear expiry index", e))?;
            if !key.starts_with(KEY_EXPIRY_PREFIX) {
                break;
            }
            batch.delete_cf(&cf, key);
        }

        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let mut deleted = 0usize;
        let iter = self.db.iterator_cf(
            &meta_cf,
            IteratorMode::From(KEY_REQUEST_DEDUP_PREFIX, Direction::Forward),
        );
        for item in iter {
            let (k, _) = item.map_err(|e| {
                klog_err_with_context("Failed to iterate rocksdb while clearing request dedup", e)
            })?;
            if !k.as_ref().starts_with(KEY_REQUEST_DEDUP_PREFIX) {
                break;
            }
            batch.delete_cf(&meta_cf, k.as_ref());
            deleted += 1;
        }
        debug!(
            "RocksDbGeneration clear_request_dedup_in_batch done: deleted={}",
            deleted
        );
        Ok(())
    }

    fn clear_data_meta_in_batch(&self, batch: &mut WriteBatch) -> KResult<()> {
        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let mut deleted = 0usize;
        let iter = self.db.iterator_cf(
            &meta_cf,
            IteratorMode::From(KEY_DATA_META_PREFIX, Direction::Forward),
        );
        for item in iter {
            let (k, _) = item.map_err(|e| {
                klog_err_with_context("Failed to iterate rocksdb while clearing data meta", e)
            })?;
            if !k.as_ref().starts_with(KEY_DATA_META_PREFIX) {
                break;
            }
            batch.delete_cf(&meta_cf, k.as_ref());
            deleted += 1;
        }
        debug!(
            "RocksDbGeneration clear_data_meta_in_batch done: deleted={}",
            deleted
        );
        Ok(())
    }

    fn clear_indexes_in_batch(&self, batch: &mut WriteBatch) -> KResult<()> {
        let level_cf = self.db.cf_handle(CF_INDEX_LEVEL).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_INDEX_LEVEL);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let source_cf = self.db.cf_handle(CF_INDEX_SOURCE).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_INDEX_SOURCE);
            error!("{}", msg);
            klog_err(msg)
        })?;

        let mut deleted_level = 0usize;
        for item in self.db.iterator_cf(&level_cf, IteratorMode::Start) {
            let (k, _) = item.map_err(|e| {
                klog_err_with_context("Failed to iterate rocksdb while clearing level index", e)
            })?;
            batch.delete_cf(&level_cf, k.as_ref());
            deleted_level += 1;
        }

        let mut deleted_source = 0usize;
        for item in self.db.iterator_cf(&source_cf, IteratorMode::Start) {
            let (k, _) = item.map_err(|e| {
                klog_err_with_context("Failed to iterate rocksdb while clearing source index", e)
            })?;
            batch.delete_cf(&source_cf, k.as_ref());
            deleted_source += 1;
        }

        debug!(
            "RocksDbGeneration clear_indexes_in_batch done: deleted_level={}, deleted_source={}",
            deleted_level, deleted_source
        );
        Ok(())
    }

    fn replace_with_entries(
        &self,
        snapshot: KLogStateSnapshotData,
        expected: Option<&KLogStateMachineMeta>,
    ) -> KResult<()> {
        validate_snapshot_meta(snapshot.state_machine_meta.as_ref(), expected)?;
        let KLogStateSnapshotData {
            entries,
            meta_entries,
            request_dedup,
            state_machine_meta,
            next_log_id: saved_next,
            ..
        } = snapshot;
        info!(
            "RocksDbGeneration replace_with_entries start: snapshot_mode={:?}, incoming_entries={}, incoming_meta_entries={}",
            self.snapshot_mode,
            summarize_entry_ids(&entries),
            meta_entries.len()
        );
        let mut batch = WriteBatch::default();
        self.clear_entries_in_batch(&mut batch)?;
        self.clear_request_dedup_in_batch(&mut batch)?;
        self.clear_data_meta_in_batch(&mut batch)?;
        self.clear_indexes_in_batch(&mut batch)?;
        let logs_cf = self.db.cf_handle(CF_LOGS).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_LOGS);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let idx_level_cf = self.db.cf_handle(CF_INDEX_LEVEL).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_INDEX_LEVEL);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let idx_source_cf = self.db.cf_handle(CF_INDEX_SOURCE).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_INDEX_SOURCE);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;

        let mut max_id = 0u64;
        for entry in entries {
            if entry.id > max_id {
                max_id = entry.id;
            }
            let key = entry_key(entry.id);
            let value =
                bincode::serde::encode_to_vec(&entry, bincode::config::legacy()).map_err(|e| {
                    klog_err_with_context("Failed to serialize state entry for rocksdb install", e)
                })?;
            batch.put_cf(&logs_cf, key, value);
            batch.put_cf(&idx_level_cf, level_index_key(entry.level, entry.id), []);
            if let Some(source) = normalize_source(entry.source.as_deref()) {
                batch.put_cf(&idx_source_cf, source_index_key(source, entry.id), []);
            }
        }
        let next_log_id = max_id.saturating_add(1).max(saved_next).max(1);
        batch.put_cf(&meta_cf, KEY_NEXT_LOG_ID_META, next_log_id.to_be_bytes());
        for item in meta_entries {
            let encoded = bincode::serde::encode_to_vec(&item, bincode::config::legacy())
                .map_err(|e| klog_err_with_context("Failed to encode data meta entry", e))?;
            let key = data_meta_key(item.key.as_str());
            batch.put_cf(&meta_cf, key, encoded);
        }

        for (key, record) in request_dedup {
            let bytes = bincode::serde::encode_to_vec(&record, bincode::config::legacy())
                .map_err(|e| klog_err_with_context("Encode snapshot dedup record", e))?;
            batch.put_cf(&meta_cf, request_dedup_meta_key(&key), bytes);
            batch.put_cf(&meta_cf, expiry_key(record.seen_at_ms, &key), []);
        }
        match state_machine_meta {
            Some(meta) => {
                let bytes = bincode::serde::encode_to_vec(&meta, bincode::config::legacy())
                    .map_err(|e| klog_err_with_context("Encode snapshot state metadata", e))?;
                batch.put_cf(&meta_cf, KEY_STATE_MACHINE_META, bytes);
            }
            None => batch.delete_cf(&meta_cf, KEY_STATE_MACHINE_META),
        }
        self.write_state_batch(batch)?;
        info!(
            "RocksDbGeneration replace_with_entries completed: snapshot_mode={:?}, next_log_id={}",
            self.snapshot_mode, next_log_id
        );

        Ok(())
    }

    fn prepare_file_archive(&self, backup: bool) -> KResult<KLogSnapshotBuild> {
        let started = std::time::Instant::now();
        self.resolve_next_log_id()?;
        let limit = self.resources.limits.max_snapshot_bytes;
        let estimate = self.estimate_snapshot_bytes()?;
        if estimate > limit {
            return Err(klog_err("Snapshot source exceeds byte limit"));
        }
        let native_budget = estimate.saturating_add(16 * 1024 * 1024).min(limit);
        let mut frozen = self.snapshot_scratch(native_budget)?;
        let result =
            Checkpoint::new(&self.db).and_then(|cp| cp.create_checkpoint(frozen.payload()));
        info!(
            "Snapshot build checkpoint: path={}, mode={:?}, elapsed_ms={}, success={}",
            frozen.root.display(),
            self.snapshot_mode,
            started.elapsed().as_millis(),
            result.is_ok()
        );
        result.map_err(klog_err_io)?;
        let bytes = directory_bytes(&frozen.payload()).map_err(klog_err_io)?;
        frozen
            .reservation
            .as_mut()
            .unwrap()
            .shrink(bytes)
            .map_err(klog_err_io)?;
        let store = self.clone();
        Ok(Box::new(move || {
            store.build_prepared_archive(frozen, backup)
        }))
    }

    fn build_file_archive(&self, backup: bool) -> KResult<KLogStateSnapshot> {
        self.prepare_file_archive(backup)?()
    }

    fn build_prepared_archive(
        &self,
        frozen: SnapshotScratch,
        backup: bool,
    ) -> KResult<KLogStateSnapshot> {
        let limit = self.resources.limits.max_snapshot_bytes;
        let scratch = if backup {
            let started = std::time::Instant::now();
            let native_budget = directory_bytes(&frozen.payload())
                .map_err(klog_err_io)?
                .saturating_add(16 * 1024 * 1024)
                .min(limit);
            let mut scratch = self.snapshot_scratch(native_budget)?;
            let source = scratch.payload();
            fs::create_dir(&source).map_err(klog_err_io)?;
            let mut opts = Options::default();
            opts.set_max_open_files(crate::util::ROCKSDB_MAX_OPEN_FILES);
            let db = DB::open_cf_for_read_only(
                &opts,
                frozen.payload(),
                [CF_LOGS, CF_META, CF_INDEX_LEVEL, CF_INDEX_SOURCE],
                false,
            )
            .map_err(klog_err_io)?;
            let env = Env::new().map_err(klog_err_io)?;
            let opts = BackupEngineOptions::new(&source).map_err(klog_err_io)?;
            let mut engine = BackupEngine::open(&opts, &env).map_err(klog_err_io)?;
            let result = engine.create_new_backup_flush(&db, false);
            info!(
                "Snapshot build backup: path={}, elapsed_ms={}, success={}",
                frozen.root.display(),
                started.elapsed().as_millis(),
                result.is_ok()
            );
            result.map_err(klog_err_io)?;
            drop(engine);
            drop(db);
            let bytes = directory_bytes(&source).map_err(klog_err_io)?;
            scratch
                .reservation
                .as_mut()
                .unwrap()
                .shrink(bytes)
                .map_err(klog_err_io)?;
            drop(frozen);
            scratch
        } else {
            frozen
        };
        let source = scratch.payload();
        let archive_budget = directory_bytes(&source)
            .map_err(klog_err_io)?
            .saturating_add(4096 * 1068 + 64)
            .min(limit);
        let reservation = self
            .resources
            .reserve(archive_budget, &self.workspace)
            .map_err(klog_err_io)?;
        let path = self
            .workspace
            .join(format!("stage-{}", uuid::Uuid::now_v7()));
        let guard = SnapshotPath::new(path.clone(), reservation, true);
        if let Some(lock) = &self.root_lock {
            guard.hold_root_lock(lock.clone());
        }
        let mut output = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(klog_err_io)?;
        let started = std::time::Instant::now();
        let result = {
            #[cfg(test)]
            let mut output = self.resources.fault_writer(&mut output, "archive-write");
            write_file_archive(&source, &mut output, backup, limit)
        };
        info!(
            "Snapshot build archive: path={}, elapsed_ms={}, success={}",
            path.display(),
            started.elapsed().as_millis(),
            result.is_ok()
        );
        let length = result?;
        let started = std::time::Instant::now();
        #[cfg(test)]
        self.resources
            .sync_io("archive-sync", length)
            .map_err(klog_err_io)?;
        let result = output.sync_all();
        info!(
            "Snapshot build sync: path={}, bytes={}, elapsed_ms={}, success={}",
            path.display(),
            length,
            started.elapsed().as_millis(),
            result.is_ok()
        );
        result.map_err(klog_err_io)?;
        guard.shrink(length).map_err(klog_err_io)?;
        Ok(KLogStateSnapshot {
            data: SnapshotPayload::File {
                file: guard,
                offset: 0,
                length,
            },
        })
    }

    fn estimate_snapshot_bytes(&self) -> KResult<u64> {
        let db_path = self.db.path();
        let entries = fs::read_dir(db_path)
            .map_err(|e| klog_err_with_context("Inspect database files", e))?;
        let mut size = estimate_database_files(entries, fs::DirEntry::metadata)?;
        for name in [CF_LOGS, CF_META, CF_INDEX_LEVEL, CF_INDEX_SOURCE] {
            let cf = self
                .db
                .cf_handle(name)
                .ok_or_else(|| klog_err("Missing snapshot column family"))?;
            let memory = self
                .db
                .property_int_value_cf(&cf, "rocksdb.size-all-mem-tables")
                .map_err(|e| klog_err_with_context("Estimate snapshot memtables", e))?
                .unwrap_or(0);
            size = size
                .checked_add(memory)
                .ok_or_else(|| klog_err("Snapshot size overflow"))?;
        }
        Ok(size)
    }

    fn snapshot_scratch(&self, required_bytes: u64) -> KResult<SnapshotScratch> {
        let reservation = self
            .resources
            .reserve(required_bytes, &self.workspace)
            .map_err(klog_err_io)?;
        let available = fs2::available_space(&self.workspace)
            .map_err(|e| klog_err_with_context("Inspect snapshot workspace free space", e))?;
        if available < required_bytes {
            return Err(klog_err(format!(
                "Insufficient snapshot scratch space: required={required_bytes}, available={available}"
            )));
        }
        let root = self
            .workspace
            .join(format!("stage-{}", uuid::Uuid::now_v7()));
        fs::create_dir(&root).map_err(|e| klog_err_with_context("Create snapshot scratch", e))?;
        Ok(SnapshotScratch {
            root,
            reservation: Some(reservation),
            _root_lock: self.root_lock.clone(),
        })
    }
}

fn strategy_for_mode(mode: RocksDbSnapshotMode) -> Arc<dyn RocksDbSnapshotStrategy> {
    match mode {
        RocksDbSnapshotMode::Enumerate => Arc::new(EnumerateSnapshotStrategy),
        RocksDbSnapshotMode::Checkpoint => Arc::new(CheckpointSnapshotStrategy),
        RocksDbSnapshotMode::BackupEngine => Arc::new(CheckpointSnapshotStrategy),
    }
}

fn klog_err_io(error: impl std::fmt::Display) -> KLogError {
    klog_err(error.to_string())
}

fn archive_paths(root: &Path, directory: &Path, files: &mut Vec<(String, u64)>) -> KResult<()> {
    for entry in fs::read_dir(directory).map_err(klog_err_io)? {
        let entry = entry.map_err(klog_err_io)?;
        let kind = entry.file_type().map_err(klog_err_io)?;
        if kind.is_dir() {
            archive_paths(root, &entry.path(), files)?;
        } else if kind.is_file() {
            let path = entry
                .path()
                .strip_prefix(root)
                .map_err(klog_err_io)?
                .to_string_lossy()
                .replace('\\', "/");
            validate_archive_path(&path)?;
            if files.len() >= 4096 {
                return Err(klog_err("Snapshot file count exceeds 4096"));
            }
            files.push((path, entry.metadata().map_err(klog_err_io)?.len()));
        } else {
            return Err(klog_err("Snapshot archive contains a non-regular file"));
        }
    }
    Ok(())
}

fn validate_archive_path(path: &str) -> KResult<()> {
    if path.is_empty()
        || path.len() > 1024
        || path.contains(['\\', ':', '\0'])
        || path.split('/').count() > 16
        || path
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
        || Path::new(path)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(klog_err("Invalid snapshot archive path"));
    }
    Ok(())
}

fn copy_digest(reader: &mut dyn Read, writer: &mut dyn Write, length: u64) -> KResult<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut buffer = [0; crate::snapshot_io::COPY_BUFFER_BYTES];
    let mut remaining = length;
    while remaining != 0 {
        let count = remaining.min(buffer.len() as u64) as usize;
        reader
            .read_exact(&mut buffer[..count])
            .map_err(klog_err_io)?;
        writer.write_all(&buffer[..count]).map_err(klog_err_io)?;
        hash.update(&buffer[..count]);
        remaining -= count as u64;
    }
    Ok(hash.finalize().into())
}

fn write_file_archive(
    root: &Path,
    output: &mut dyn Write,
    backup: bool,
    limit: u64,
) -> KResult<u64> {
    let mut files = Vec::new();
    archive_paths(root, root, &mut files)?;
    files.sort();
    let prefix = if backup {
        BACKUP_ENGINE_SNAPSHOT_PREFIX
    } else {
        CHECKPOINT_SNAPSHOT_PREFIX
    };
    let size = files
        .iter()
        .try_fold(prefix.len() as u64 + 4, |size, (path, len)| {
            size.checked_add(path.len() as u64 + 4 + 8 + 32)
                .and_then(|s| s.checked_add(*len))
                .ok_or_else(|| klog_err("Snapshot size overflow"))
        })?;
    if size > limit {
        return Err(klog_err("Snapshot archive exceeds byte limit"));
    }
    output.write_all(prefix).map_err(klog_err_io)?;
    output
        .write_all(&(files.len() as u32).to_be_bytes())
        .map_err(klog_err_io)?;
    for (path, length) in files {
        output
            .write_all(&(path.len() as u32).to_be_bytes())
            .map_err(klog_err_io)?;
        output.write_all(path.as_bytes()).map_err(klog_err_io)?;
        output
            .write_all(&length.to_be_bytes())
            .map_err(klog_err_io)?;
        let digest = copy_digest(
            &mut fs::File::open(root.join(&path)).map_err(klog_err_io)?,
            output,
            length,
        )?;
        output.write_all(&digest).map_err(klog_err_io)?;
    }
    Ok(size)
}

fn read_file_archive(
    snapshot: &SnapshotPayload,
    directory: &Path,
    limit: u64,
    _resources: &SnapshotResources,
) -> KResult<Option<bool>> {
    if snapshot.len() > limit {
        return Err(klog_err("Snapshot archive exceeds byte limit"));
    }
    let mut reader = snapshot.reader().map_err(klog_err_io)?;
    let mut prefix = vec![0; CHECKPOINT_SNAPSHOT_PREFIX.len()];
    if reader.read_exact(&mut prefix).is_err() {
        return Ok(None);
    }
    let backup = if prefix == CHECKPOINT_SNAPSHOT_PREFIX {
        false
    } else if prefix == BACKUP_ENGINE_SNAPSHOT_PREFIX {
        true
    } else {
        return Ok(None);
    };
    let mut count = [0; 4];
    reader.read_exact(&mut count).map_err(klog_err_io)?;
    let count = u32::from_be_bytes(count);
    if count == 0 || count > 4096 {
        return Err(klog_err("Invalid snapshot file count"));
    }
    let mut remaining = snapshot
        .len()
        .checked_sub(prefix.len() as u64 + 4)
        .ok_or_else(|| klog_err("Truncated snapshot"))?;
    for _ in 0..count {
        let mut path_len = [0; 4];
        reader.read_exact(&mut path_len).map_err(klog_err_io)?;
        let path_len = u32::from_be_bytes(path_len) as usize;
        if path_len == 0 || path_len > 1024 {
            return Err(klog_err("Invalid snapshot path length"));
        }
        let mut path = vec![0; path_len];
        reader.read_exact(&mut path).map_err(klog_err_io)?;
        let path = String::from_utf8(path).map_err(klog_err_io)?;
        validate_archive_path(&path)?;
        let mut length = [0; 8];
        reader.read_exact(&mut length).map_err(klog_err_io)?;
        let length = u64::from_be_bytes(length);
        remaining = remaining
            .checked_sub(path_len as u64 + 4 + 8 + 32)
            .and_then(|s| s.checked_sub(length))
            .ok_or_else(|| klog_err("Snapshot file exceeds archive length"))?;
        let path = directory.join(path);
        fs::create_dir_all(path.parent().unwrap()).map_err(klog_err_io)?;
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(klog_err_io)?;
        let actual = {
            #[cfg(test)]
            let mut file = _resources.fault_writer(&mut file, "extract-write");
            copy_digest(&mut reader, &mut file, length)?
        };
        let mut expected = [0; 32];
        reader.read_exact(&mut expected).map_err(klog_err_io)?;
        if actual != expected {
            return Err(klog_err("Snapshot file checksum mismatch"));
        }
        #[cfg(test)]
        _resources
            .sync_io("extract-sync", length)
            .map_err(klog_err_io)?;
        file.sync_all().map_err(klog_err_io)?;
    }
    if remaining != 0 || reader.read(&mut [0]).map_err(klog_err_io)? != 0 {
        return Err(klog_err("Trailing snapshot archive bytes"));
    }
    Ok(Some(backup))
}

fn decode_snapshot_data(data: &[u8]) -> KResult<KLogStateSnapshotData> {
    let (snapshot_data, used): (KLogStateSnapshotData, usize) =
        bincode::serde::decode_from_slice(data, bincode::config::legacy().with_limit::<16777216>())
            .map_err(|e| {
                klog_err_with_context("Failed to decode rocksdb enumerate snapshot payload", e)
            })?;
    if snapshot_data.schema_version != KLOG_STATE_SCHEMA_VERSION || used != data.len() {
        return Err(klog_err("Unsupported enumerate snapshot schema"));
    }
    Ok(snapshot_data)
}

impl RocksDbSnapshotStrategy for EnumerateSnapshotStrategy {
    fn mode(&self) -> RocksDbSnapshotMode {
        RocksDbSnapshotMode::Enumerate
    }

    fn build_snapshot(&self, store: &RocksDbGeneration) -> KResult<KLogStateSnapshot> {
        info!(
            "RocksDb enumerate build_snapshot start: mode={:?}",
            store.snapshot_mode
        );
        let mut total = 0u64;
        for name in [CF_LOGS, CF_META] {
            for item in store
                .db
                .iterator_cf(&store.db.cf_handle(name).unwrap(), IteratorMode::Start)
            {
                let (key, value) = item.map_err(klog_err_io)?;
                total = total.saturating_add((key.len() + value.len()) as u64);
                if total > crate::snapshot_io::MAX_INLINE_BYTES {
                    return Err(klog_err(
                        "Enumerate snapshot exceeds 16 MiB; use file snapshots",
                    ));
                }
            }
        }
        let entries = store.read_all_entries()?;
        let meta_entries = store.read_all_meta_entries()?;
        let snapshot_data = KLogStateSnapshotData {
            schema_version: KLOG_STATE_SCHEMA_VERSION,
            entries,
            meta_entries,
            request_dedup: store.read_request_dedup()?,
            state_machine_meta: store.read_persisted_state_machine_meta()?,
            next_log_id: store.resolve_next_log_id()?,
        };
        let data = bincode::serde::encode_to_vec(&snapshot_data, bincode::config::legacy())
            .map_err(|e| {
                klog_err_with_context("Failed to serialize rocksdb enumerate snapshot", e)
            })?;
        info!(
            "RocksDb enumerate build_snapshot done: entries={}, meta_entries={}, payload_bytes={}",
            snapshot_data.entries.len(),
            snapshot_data.meta_entries.len(),
            data.len()
        );
        if data.len() as u64 > crate::snapshot_io::MAX_INLINE_BYTES {
            return Err(klog_err(
                "Enumerate snapshot exceeds 16 MiB; use file snapshots",
            ));
        }
        Ok(KLogStateSnapshot { data: data.into() })
    }

    fn try_install_snapshot(
        &self,
        store: &RocksDbGeneration,
        snapshot: &KLogStateSnapshot,
        expected: Option<&KLogStateMachineMeta>,
    ) -> KResult<bool> {
        let data = snapshot.data.read_small().map_err(klog_err_io)?;
        let snapshot_data = match decode_snapshot_data(&data) {
            Ok(v) => v,
            Err(_) => {
                warn!(
                    "RocksDb enumerate install_snapshot decode failed: payload_bytes={}",
                    snapshot.data.len()
                );
                return Ok(false);
            }
        };

        info!(
            "RocksDb enumerate install_snapshot apply: entries={}, meta_entries={}",
            summarize_entry_ids(&snapshot_data.entries),
            snapshot_data.meta_entries.len()
        );
        store.replace_with_entries(snapshot_data, expected)?;
        Ok(true)
    }
}

impl RocksDbSnapshotStrategy for CheckpointSnapshotStrategy {
    fn mode(&self) -> RocksDbSnapshotMode {
        RocksDbSnapshotMode::Checkpoint
    }
    fn build_snapshot(&self, store: &RocksDbGeneration) -> KResult<KLogStateSnapshot> {
        store.build_file_archive(store.snapshot_mode == RocksDbSnapshotMode::BackupEngine)
    }
    fn try_install_snapshot(
        &self,
        _: &RocksDbGeneration,
        _: &KLogStateSnapshot,
        _: Option<&KLogStateMachineMeta>,
    ) -> KResult<bool> {
        Ok(false)
    }
}

#[async_trait::async_trait]
impl KLogStateStore for RocksDbGeneration {
    async fn expired_requests(&self, clock_ms: u64, limit: usize) -> KResult<Vec<String>> {
        let cf = self
            .db
            .cf_handle(CF_META)
            .ok_or_else(|| klog_err("Missing meta cf"))?;
        let mut keys = Vec::new();
        for item in self
            .db
            .iterator_cf(
                &cf,
                IteratorMode::From(KEY_EXPIRY_PREFIX, Direction::Forward),
            )
            .take(limit)
        {
            let (key, _) = item.map_err(|e| klog_err_with_context("Read expiry index", e))?;
            if !key.starts_with(KEY_EXPIRY_PREFIX) {
                break;
            }
            let payload = &key[KEY_EXPIRY_PREFIX.len()..];
            if payload.len() < 8 {
                return Err(klog_err("Invalid expiry index key"));
            }
            let seen = decode_u64_be(&payload[..8])?;
            if clock_ms.saturating_sub(seen) <= super::REQUEST_DEDUP_WINDOW_MS {
                break;
            }
            keys.push(
                std::str::from_utf8(&payload[8..])
                    .map_err(|e| klog_err_with_context("Decode expiry scope", e))?
                    .to_owned(),
            );
        }
        Ok(keys)
    }

    async fn commit_apply(&self, update: KLogStateUpdate) -> KResult<()> {
        let cf = self
            .db
            .cf_handle(CF_META)
            .ok_or_else(|| klog_err("Missing meta cf"))?;
        let mut batch = WriteBatch::default();
        if let Some(item) = update.append {
            self.stage_entry(&mut batch, &item)?;
            let next = self
                .read_persisted_next_log_id()?
                .unwrap_or(1)
                .max(item.id.saturating_add(1));
            batch.put_cf(&cf, KEY_NEXT_LOG_ID_META, next.to_be_bytes());
        }
        if let Some(item) = update.put_meta {
            let bytes = bincode::serde::encode_to_vec(&item, bincode::config::legacy())
                .map_err(|e| klog_err_with_context("Encode applied meta", e))?;
            batch.put_cf(&cf, data_meta_key(&item.key), bytes);
        }
        if let Some(key) = update.delete_meta {
            batch.delete_cf(&cf, data_meta_key(&key));
        }
        if let Some((key, record)) = update.request_dedup {
            self.stage_dedup(&mut batch, &key, &record)?;
        }
        for key in update.delete_requests {
            self.stage_delete_dedup(&mut batch, &key)?;
        }
        for entry in update.delete_logs {
            self.stage_delete_entry(&mut batch, &entry)?;
        }
        let bytes =
            bincode::serde::encode_to_vec(&update.state_machine_meta, bincode::config::legacy())
                .map_err(|e| klog_err_with_context("Encode applied state metadata", e))?;
        batch.put_cf(&cf, KEY_STATE_MACHINE_META, bytes);
        self.write_state_batch(batch)
    }

    async fn append(&self, entries: Vec<KLogEntry>) -> KResult<()> {
        debug!(
            "RocksDbGeneration append start: mode={:?}, entries={}",
            self.snapshot_mode,
            summarize_entry_ids(&entries)
        );
        let logs_cf = self.db.cf_handle(CF_LOGS).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_LOGS);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let idx_level_cf = self.db.cf_handle(CF_INDEX_LEVEL).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_INDEX_LEVEL);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let idx_source_cf = self.db.cf_handle(CF_INDEX_SOURCE).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_INDEX_SOURCE);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let mut batch = WriteBatch::default();
        for entry in entries {
            let key = entry_key(entry.id);
            let value =
                bincode::serde::encode_to_vec(&entry, bincode::config::legacy()).map_err(|e| {
                    klog_err_with_context("Failed to serialize state entry for rocksdb", e)
                })?;
            batch.put_cf(&logs_cf, key, value);
            batch.put_cf(&idx_level_cf, level_index_key(entry.level, entry.id), []);
            if let Some(source) = normalize_source(entry.source.as_deref()) {
                batch.put_cf(&idx_source_cf, source_index_key(source, entry.id), []);
            }
        }

        let write_opts = self.write_options();
        self.db
            .write_opt(batch, &write_opts)
            .map_err(|e| klog_err_with_context("Failed to write state entries to rocksdb", e))?;
        debug!(
            "RocksDbGeneration append done: mode={:?}",
            self.snapshot_mode
        );
        Ok(())
    }

    async fn query(
        &self,
        query: KLogQuery,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Vec<KLogEntry>> {
        budget.check()?;
        let logs_cf = self.db.cf_handle(CF_LOGS).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_LOGS);
            error!("{}", msg);
            klog_err(msg)
        })?;

        if query.limit == 0 {
            return Ok(Vec::new());
        }

        let mut out = Vec::with_capacity(query.limit.min(1024));
        let source_filter = query
            .source
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| v.to_string());

        if let Some(source) = source_filter.as_deref() {
            let idx_source_cf = self.db.cf_handle(CF_INDEX_SOURCE).ok_or_else(|| {
                let msg = format!("Missing column family '{}'", CF_INDEX_SOURCE);
                error!("{}", msg);
                klog_err(msg)
            })?;
            let source_prefix = source_index_prefix(source);
            match query.order {
                KLogQueryOrder::Asc => {
                    let start_id = query.start_id.unwrap_or(0);
                    let start_key = source_index_key(source, start_id);
                    let iter = self.db.iterator_cf(
                        &idx_source_cf,
                        IteratorMode::From(&start_key, Direction::Forward),
                    );
                    for item in iter {
                        budget.check()?;
                        let (k, v) = item.map_err(|e| {
                            klog_err_with_context("Failed to iterate rocksdb source index", e)
                        })?;
                        budget.scan_row(k.len() + v.len())?;
                        if !k.as_ref().starts_with(&source_prefix) {
                            break;
                        }
                        let Some(id) = decode_source_index_id(k.as_ref(), source) else {
                            continue;
                        };
                        if query.start_id.map(|start| id < start).unwrap_or(false) {
                            continue;
                        }
                        if query.end_id.map(|end| id > end).unwrap_or(false) {
                            break;
                        }
                        let Some(raw) = self.db.get_cf(&logs_cf, entry_key(id)).map_err(|e| {
                            klog_err_with_context(
                                "Failed to read state entry by source index from rocksdb",
                                e,
                            )
                        })?
                        else {
                            continue;
                        };
                        budget.scan_bytes(raw.len())?;
                        let (entry, _): (KLogEntry, usize) = bincode::serde::decode_from_slice(
                            raw.as_ref(),
                            bincode::config::legacy(),
                        )
                        .map_err(|e| {
                            klog_err_with_context(
                                "Failed to deserialize state entry from rocksdb",
                                e,
                            )
                        })?;
                        if !entry_matches_query(&entry, &query) {
                            continue;
                        }
                        budget.emit(&entry)?;
                        out.push(entry);
                        if out.len() >= query.limit {
                            break;
                        }
                    }
                }
                KLogQueryOrder::Desc => {
                    let end_id = query.end_id.unwrap_or(u64::MAX);
                    let start_key = source_index_key(source, end_id);
                    let iter = self.db.iterator_cf(
                        &idx_source_cf,
                        IteratorMode::From(&start_key, Direction::Reverse),
                    );
                    for item in iter {
                        budget.check()?;
                        let (k, v) = item.map_err(|e| {
                            klog_err_with_context("Failed to iterate rocksdb source index", e)
                        })?;
                        budget.scan_row(k.len() + v.len())?;
                        if !k.as_ref().starts_with(&source_prefix) {
                            break;
                        }
                        let Some(id) = decode_source_index_id(k.as_ref(), source) else {
                            continue;
                        };
                        if query.end_id.map(|end| id > end).unwrap_or(false) {
                            continue;
                        }
                        if query.start_id.map(|start| id < start).unwrap_or(false) {
                            break;
                        }
                        let Some(raw) = self.db.get_cf(&logs_cf, entry_key(id)).map_err(|e| {
                            klog_err_with_context(
                                "Failed to read state entry by source index from rocksdb",
                                e,
                            )
                        })?
                        else {
                            continue;
                        };
                        budget.scan_bytes(raw.len())?;
                        let (entry, _): (KLogEntry, usize) = bincode::serde::decode_from_slice(
                            raw.as_ref(),
                            bincode::config::legacy(),
                        )
                        .map_err(|e| {
                            klog_err_with_context(
                                "Failed to deserialize state entry from rocksdb",
                                e,
                            )
                        })?;
                        if !entry_matches_query(&entry, &query) {
                            continue;
                        }
                        budget.emit(&entry)?;
                        out.push(entry);
                        if out.len() >= query.limit {
                            break;
                        }
                    }
                }
            }
            return Ok(out);
        }

        if let Some(level) = query.level {
            let idx_level_cf = self.db.cf_handle(CF_INDEX_LEVEL).ok_or_else(|| {
                let msg = format!("Missing column family '{}'", CF_INDEX_LEVEL);
                error!("{}", msg);
                klog_err(msg)
            })?;
            match query.order {
                KLogQueryOrder::Asc => {
                    let start_id = query.start_id.unwrap_or(0);
                    let start_key = level_index_key(level, start_id);
                    let iter = self.db.iterator_cf(
                        &idx_level_cf,
                        IteratorMode::From(&start_key, Direction::Forward),
                    );
                    for item in iter {
                        budget.check()?;
                        let (k, v) = item.map_err(|e| {
                            klog_err_with_context("Failed to iterate rocksdb level index", e)
                        })?;
                        budget.scan_row(k.len() + v.len())?;
                        let Some(id) = decode_level_index_id(k.as_ref(), level) else {
                            break;
                        };
                        if query.start_id.map(|start| id < start).unwrap_or(false) {
                            continue;
                        }
                        if query.end_id.map(|end| id > end).unwrap_or(false) {
                            break;
                        }
                        let Some(raw) = self.db.get_cf(&logs_cf, entry_key(id)).map_err(|e| {
                            klog_err_with_context(
                                "Failed to read state entry by level index from rocksdb",
                                e,
                            )
                        })?
                        else {
                            continue;
                        };
                        budget.scan_bytes(raw.len())?;
                        let (entry, _): (KLogEntry, usize) = bincode::serde::decode_from_slice(
                            raw.as_ref(),
                            bincode::config::legacy(),
                        )
                        .map_err(|e| {
                            klog_err_with_context(
                                "Failed to deserialize state entry from rocksdb",
                                e,
                            )
                        })?;
                        if !entry_matches_query(&entry, &query) {
                            continue;
                        }
                        budget.emit(&entry)?;
                        out.push(entry);
                        if out.len() >= query.limit {
                            break;
                        }
                    }
                }
                KLogQueryOrder::Desc => {
                    let end_id = query.end_id.unwrap_or(u64::MAX);
                    let start_key = level_index_key(level, end_id);
                    let iter = self.db.iterator_cf(
                        &idx_level_cf,
                        IteratorMode::From(&start_key, Direction::Reverse),
                    );
                    for item in iter {
                        budget.check()?;
                        let (k, v) = item.map_err(|e| {
                            klog_err_with_context("Failed to iterate rocksdb level index", e)
                        })?;
                        budget.scan_row(k.len() + v.len())?;
                        let Some(id) = decode_level_index_id(k.as_ref(), level) else {
                            break;
                        };
                        if query.end_id.map(|end| id > end).unwrap_or(false) {
                            continue;
                        }
                        if query.start_id.map(|start| id < start).unwrap_or(false) {
                            break;
                        }
                        let Some(raw) = self.db.get_cf(&logs_cf, entry_key(id)).map_err(|e| {
                            klog_err_with_context(
                                "Failed to read state entry by level index from rocksdb",
                                e,
                            )
                        })?
                        else {
                            continue;
                        };
                        budget.scan_bytes(raw.len())?;
                        let (entry, _): (KLogEntry, usize) = bincode::serde::decode_from_slice(
                            raw.as_ref(),
                            bincode::config::legacy(),
                        )
                        .map_err(|e| {
                            klog_err_with_context(
                                "Failed to deserialize state entry from rocksdb",
                                e,
                            )
                        })?;
                        if !entry_matches_query(&entry, &query) {
                            continue;
                        }
                        budget.emit(&entry)?;
                        out.push(entry);
                        if out.len() >= query.limit {
                            break;
                        }
                    }
                }
            }
            return Ok(out);
        }

        match query.order {
            KLogQueryOrder::Asc => {
                let iter = if let Some(start_id) = query.start_id {
                    let start_key = entry_key(start_id);
                    self.db
                        .iterator_cf(&logs_cf, IteratorMode::From(&start_key, Direction::Forward))
                } else {
                    self.db.iterator_cf(&logs_cf, IteratorMode::Start)
                };

                for item in iter {
                    budget.check()?;
                    let (k, v) = item
                        .map_err(|e| klog_err_with_context("Failed to iterate rocksdb entry", e))?;
                    budget.scan_row(k.len() + v.len())?;
                    let Some(id) = decode_entry_key(&k) else {
                        continue;
                    };
                    if query.start_id.map(|start| id < start).unwrap_or(false) {
                        continue;
                    }
                    if query.end_id.map(|end| id > end).unwrap_or(false) {
                        break;
                    }

                    let (entry, _): (KLogEntry, usize) =
                        bincode::serde::decode_from_slice(v.as_ref(), bincode::config::legacy())
                            .map_err(|e| {
                                klog_err_with_context(
                                    "Failed to deserialize state entry from rocksdb",
                                    e,
                                )
                            })?;
                    if !entry_matches_query(&entry, &query) {
                        continue;
                    }
                    budget.emit(&entry)?;
                    out.push(entry);
                    if out.len() >= query.limit {
                        break;
                    }
                }
            }
            KLogQueryOrder::Desc => {
                let iter = if let Some(end_id) = query.end_id {
                    let end_key = entry_key(end_id);
                    self.db
                        .iterator_cf(&logs_cf, IteratorMode::From(&end_key, Direction::Reverse))
                } else {
                    self.db.iterator_cf(&logs_cf, IteratorMode::End)
                };

                for item in iter {
                    budget.check()?;
                    let (k, v) = item
                        .map_err(|e| klog_err_with_context("Failed to iterate rocksdb entry", e))?;
                    budget.scan_row(k.len() + v.len())?;
                    let Some(id) = decode_entry_key(&k) else {
                        continue;
                    };
                    if query.end_id.map(|end| id > end).unwrap_or(false) {
                        continue;
                    }
                    if query.start_id.map(|start| id < start).unwrap_or(false) {
                        break;
                    }

                    let (entry, _): (KLogEntry, usize) =
                        bincode::serde::decode_from_slice(v.as_ref(), bincode::config::legacy())
                            .map_err(|e| {
                                klog_err_with_context(
                                    "Failed to deserialize state entry from rocksdb",
                                    e,
                                )
                            })?;
                    if !entry_matches_query(&entry, &query) {
                        continue;
                    }
                    budget.emit(&entry)?;
                    out.push(entry);
                    if out.len() >= query.limit {
                        break;
                    }
                }
            }
        }

        Ok(out)
    }

    async fn get_meta(
        &self,
        key: &str,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Option<KLogMetaEntry>> {
        budget.check()?;
        let key = key.trim();
        if key.is_empty() {
            return Ok(None);
        }

        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let meta_key = data_meta_key(key);
        let Some(raw) = self
            .db
            .get_cf(&meta_cf, meta_key.as_slice())
            .map_err(|e| klog_err_with_context("Failed to read rocksdb data meta entry", e))?
        else {
            return Ok(None);
        };
        budget.scan_row(meta_key.len() + raw.len())?;
        let item = decode_meta_entry(raw.as_ref())?;
        budget.emit(&item)?;
        Ok(Some(item))
    }

    async fn list_meta(
        &self,
        prefix: Option<&str>,
        after: Option<&str>,
        limit: usize,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Vec<KLogMetaEntry>> {
        budget.check()?;
        if limit == 0 {
            return Ok(Vec::new());
        }

        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let normalized_prefix = prefix.map(str::trim).filter(|v| !v.is_empty());
        let seek_key = after
            .or(normalized_prefix)
            .map(data_meta_key)
            .unwrap_or_else(|| KEY_DATA_META_PREFIX.to_vec());

        let mut out = Vec::with_capacity(limit.min(1024));
        let iter = self.db.iterator_cf(
            &meta_cf,
            IteratorMode::From(seek_key.as_slice(), Direction::Forward),
        );
        for item in iter {
            budget.check()?;
            let (k, v) =
                item.map_err(|e| klog_err_with_context("Failed to iterate rocksdb data meta", e))?;
            budget.scan_row(k.len() + v.len())?;
            if !k.as_ref().starts_with(KEY_DATA_META_PREFIX) {
                break;
            }
            let Some(key) = decode_data_meta_key(k.as_ref()) else {
                continue;
            };
            if let Some(prefix) = normalized_prefix
                && !key.starts_with(prefix)
            {
                break;
            }
            if after.is_some_and(|after| key <= after) {
                continue;
            }
            let item = decode_meta_entry(v.as_ref())?;
            budget.emit(&item)?;
            out.push(item);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    async fn build_snapshot(&self) -> KResult<KLogStateSnapshot> {
        info!(
            "RocksDbGeneration build_snapshot dispatch: mode={:?}",
            self.snapshot_mode
        );
        self.snapshot_builder.build_snapshot(self)
    }

    async fn install_snapshot(
        &self,
        snapshot: KLogStateSnapshot,
        expected: Option<KLogStateMachineMeta>,
    ) -> KResult<()> {
        info!(
            "RocksDbGeneration install_snapshot start: mode={:?}, payload_bytes={}, installers={}",
            self.snapshot_mode,
            snapshot.data.len(),
            self.snapshot_installers.len()
        );
        for installer in &self.snapshot_installers {
            if installer.try_install_snapshot(self, &snapshot, expected.as_ref())? {
                info!(
                    "RocksDbGeneration install_snapshot handled by mode={:?}",
                    installer.mode()
                );
                return Ok(());
            }
        }

        let msg = format!(
            "Unsupported rocksdb snapshot payload for mode {:?}, payload_bytes={}",
            self.snapshot_mode,
            snapshot.data.len()
        );
        error!("{}", msg);
        Err(klog_err(msg))
    }

    async fn load_next_log_id(&self) -> KResult<Option<u64>> {
        let next_log_id = self.resolve_next_log_id()?;
        Ok(Some(next_log_id))
    }

    async fn save_next_log_id(&self, next_log_id: u64) -> KResult<()> {
        let current = self.read_persisted_next_log_id()?.unwrap_or(1);
        let target = next_log_id.max(current).max(1);
        if target != current {
            self.persist_next_log_id(target)?;
            debug!(
                "RocksDbGeneration save_next_log_id updated: {} -> {}",
                current, target
            );
        }
        Ok(())
    }

    async fn load_state_machine_meta(&self) -> KResult<Option<KLogStateMachineMeta>> {
        self.read_persisted_state_machine_meta()
    }

    async fn save_state_machine_meta(&self, meta: KLogStateMachineMeta) -> KResult<()> {
        self.persist_state_machine_meta(&meta)
    }

    async fn lookup_recent_request_id(
        &self,
        request_id: &str,
        now_ms: u64,
    ) -> KResult<Option<KLogRequestDedup>> {
        #[cfg(test)]
        if self.fail_dedup_read.swap(false, Ordering::SeqCst) {
            return Err(klog_err("Injected dedup read failure"));
        }
        let Some(request_id) = normalize_request_id(Some(request_id)) else {
            return Ok(None);
        };

        let meta_cf = self.db.cf_handle(CF_META).ok_or_else(|| {
            let msg = format!("Missing column family '{}'", CF_META);
            error!("{}", msg);
            klog_err(msg)
        })?;
        let key = request_dedup_meta_key(request_id);
        let Some(raw) = self
            .db
            .get_cf(&meta_cf, key.as_slice())
            .map_err(|e| klog_err_with_context("Failed to read request dedup index", e))?
        else {
            return Ok(None);
        };
        let (record, _): (RequestDedupMeta, usize) =
            bincode::serde::decode_from_slice(raw.as_ref(), bincode::config::legacy())
                .map_err(|e| klog_err_with_context("Failed to decode request dedup index", e))?;

        if now_ms.saturating_sub(record.seen_at_ms) > REQUEST_DEDUP_WINDOW_MS {
            return Ok(None);
        }

        Ok(Some(record))
    }
}

fn estimate_database_files(
    entries: impl IntoIterator<Item = std::io::Result<fs::DirEntry>>,
    mut inspect: impl FnMut(&fs::DirEntry) -> std::io::Result<fs::Metadata>,
) -> KResult<u64> {
    let mut size = 0_u64;
    for entry in entries {
        let entry = entry.map_err(|e| klog_err_with_context("Inspect database file", e))?;
        let metadata = match inspect(&entry) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(klog_err_with_context(
                    format!("Inspect database file size {}", entry.path().display()),
                    error,
                ));
            }
        };
        if metadata.is_file() {
            size = size
                .checked_add(metadata.len())
                .ok_or_else(|| klog_err("Snapshot size overflow"))?;
        }
    }
    Ok(size)
}

#[cfg(test)]
mod scratch_tests {
    use super::*;

    #[test]
    fn snapshot_estimate_tolerates_file_retired_after_enumeration() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("klog-estimate-{}", uuid::Uuid::now_v7()));
        fs::create_dir(&root)?;
        fs::write(root.join("live.sst"), b"live")?;
        fs::write(root.join("obsolete.sst"), b"obsolete")?;
        let entries = fs::read_dir(&root)?.collect::<Vec<_>>();
        fs::remove_file(root.join("obsolete.sst"))?;
        let result = estimate_database_files(entries, fs::DirEntry::metadata);
        fs::remove_dir_all(root)?;
        assert_eq!(result?, 4);
        Ok(())
    }

    #[test]
    fn snapshot_estimate_preserves_non_not_found_metadata_errors() -> anyhow::Result<()> {
        let root =
            std::env::temp_dir().join(format!("klog-estimate-error-{}", uuid::Uuid::now_v7()));
        fs::create_dir(&root)?;
        fs::write(root.join("live.sst"), b"live")?;
        for kind in [
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::Other,
            std::io::ErrorKind::NotADirectory,
        ] {
            let result = estimate_database_files(fs::read_dir(&root)?, |_| {
                Err(std::io::Error::new(kind, "injected metadata failure"))
            });
            assert!(result.is_err(), "metadata error was ignored: {kind:?}");
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn snapshot_scratch_is_local_guarded_cleaned_and_recovered() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("klog-scratch-{}", uuid::Uuid::now_v7()));
        let store = RocksDbGeneration::open(&root).map_err(anyhow::Error::msg)?;
        let workspace = root.join(".snapshot-work");
        assert_eq!(store.workspace, workspace);
        assert!(store.snapshot_scratch(u64::MAX).is_err());
        assert_eq!(fs::read_dir(&workspace)?.count(), 0);
        let scratch = store.snapshot_scratch(0)?;
        let path = scratch.root.clone();
        fs::create_dir(scratch.payload())?;
        fs::write(scratch.payload().join("file"), b"partial")?;
        assert!(RocksDbGeneration::open(&root).is_err());
        assert!(path.exists());
        drop(scratch);
        assert!(!path.exists());
        let orphan = workspace.join(format!("stage-{}", uuid::Uuid::now_v7()));
        fs::create_dir(&orphan)?;
        fs::write(orphan.join("partial"), b"partial")?;
        fs::write(workspace.join("unrelated"), b"keep")?;
        drop(store);
        let reopened = RocksDbGeneration::open(&root).map_err(anyhow::Error::msg)?;
        assert!(!orphan.exists());
        assert!(workspace.join("unrelated").exists());
        drop(reopened);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn snapshot_scratch_cleanup_does_not_follow_links() -> anyhow::Result<()> {
        let root =
            std::env::temp_dir().join(format!("klog-scratch-links-{}", uuid::Uuid::now_v7()));
        let db = root.join("db");
        let outside = root.join("outside");
        fs::create_dir_all(&outside)?;
        fs::write(outside.join("keep"), b"keep")?;
        let store = RocksDbGeneration::open(&db).map_err(anyhow::Error::msg)?;
        let workspace = store.workspace.clone();
        drop(store);
        std::os::unix::fs::symlink(
            &outside,
            workspace.join(format!("stage-{}", uuid::Uuid::now_v7())),
        )?;
        let store = RocksDbGeneration::open(&db).map_err(anyhow::Error::msg)?;
        assert!(outside.join("keep").exists());
        assert_eq!(fs::read_dir(&workspace)?.count(), 0);
        drop(store);
        fs::remove_dir(&workspace)?;
        std::os::unix::fs::symlink(&outside, &workspace)?;
        assert!(RocksDbGeneration::open(&db).is_err());
        assert!(outside.join("keep").exists());
        fs::remove_file(workspace)?;
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
