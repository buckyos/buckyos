use crate::snapshot_io::{
    MAX_META_BYTES, SnapshotFile, SnapshotLimits, SnapshotPath, SnapshotPayload, SnapshotResources,
    copy_exact,
};
use crate::{KLogId, StorageResult};
use crate::{KNode, KNodeId};
use openraft::{StorageError, StorageIOError};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::AsyncSeekExt;
use tokio::io::AsyncWriteExt;

pub type KSnapshotMeta = openraft::SnapshotMeta<KNodeId, KNode>;

const SNAPSHOT_MAGIC: &[u8; 8] = b"KLOGSNP5";

#[derive(Debug, Clone)]
pub struct KSnapshotData {
    pub meta: KSnapshotMeta,
    pub klog_data: SnapshotPayload,
}

impl KSnapshotData {
    pub fn new(meta: KSnapshotMeta, klog_data: impl Into<SnapshotPayload>) -> Self {
        Self {
            meta,
            klog_data: klog_data.into(),
        }
    }

    pub(crate) async fn open_snapshot(&self) -> StorageResult<SnapshotFile> {
        let SnapshotPayload::File { file, .. } = &self.klog_data else {
            return Err(SnapshotManager::file_error(
                "Published snapshot has no file",
            ));
        };
        let file = file.clone();
        tokio::task::spawn_blocking(move || {
            let input = std::fs::File::open(file.path()).map_err(SnapshotManager::file_error)?;
            Ok(SnapshotFile::new(tokio::fs::File::from_std(input), file, 0))
        })
        .await
        .map_err(|error| {
            SnapshotManager::file_error(format!("Open published snapshot task failed: {error}"))
        })?
    }

    fn read(file: Arc<SnapshotPath>, limit: u64) -> std::io::Result<Self> {
        let mut input = std::fs::File::open(file.path())?;
        let length = input.metadata()?.len();
        if length > limit {
            return Err(std::io::Error::other("Snapshot exceeds byte limit"));
        }
        let mut magic = [0; 8];
        input.read_exact(&mut magic)?;
        if &magic != SNAPSHOT_MAGIC {
            return Err(std::io::Error::other(
                "Unsupported snapshot format; expected version 5",
            ));
        }
        let mut meta_len = [0; 4];
        input.read_exact(&mut meta_len)?;
        let meta_len = u32::from_be_bytes(meta_len) as u64;
        if meta_len > MAX_META_BYTES {
            return Err(std::io::Error::other("Snapshot metadata exceeds limit"));
        }
        let mut bytes = vec![0; meta_len as usize];
        input.read_exact(&mut bytes)?;
        let meta = serde_json::from_slice(&bytes)?;
        let mut payload_len = [0; 8];
        input.read_exact(&mut payload_len)?;
        let payload_len = u64::from_be_bytes(payload_len);
        let offset = 20 + meta_len;
        if payload_len.checked_add(offset) != Some(length) {
            return Err(std::io::Error::other("Snapshot length mismatch"));
        }
        Ok(Self {
            meta,
            klog_data: SnapshotPayload::File {
                file,
                offset,
                length: payload_len,
            },
        })
    }
}

#[derive(Debug)]
pub struct SnapshotManager {
    data_dir: PathBuf,
    resources: Arc<SnapshotResources>,
    files: Arc<Mutex<BTreeMap<PathBuf, Arc<SnapshotPath>>>>,
    file_io: Arc<tokio::sync::Semaphore>,
}

impl SnapshotManager {
    pub fn new(parent_dir: PathBuf) -> Self {
        Self::with_resources(
            parent_dir,
            SnapshotResources::new(SnapshotLimits::default()).unwrap(),
        )
    }

    pub fn with_resources(parent_dir: PathBuf, resources: Arc<SnapshotResources>) -> Self {
        let data_dir = parent_dir.join("snapshots");
        if let Err(e) = std::fs::create_dir_all(&data_dir) {
            error!("Failed to create snapshot directory: {}", e);
        }

        info!("Snapshot directory set to: {:?}", data_dir);

        Self {
            data_dir,
            resources,
            files: Arc::new(Mutex::new(BTreeMap::new())),
            file_io: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    async fn run_file_io<T, F>(&self, operation: F) -> StorageResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, Box<StorageError<KNodeId>>> + Send + 'static,
    {
        let permit = self
            .file_io
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| Self::file_error(e.to_string()))?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation()
        })
        .await
        .map_err(|e| Self::file_error(format!("Snapshot file task failed: {e}")))?
        .map_err(|error| *error)
    }

    fn file_error(error: impl std::fmt::Display) -> StorageError<KNodeId> {
        let message = error.to_string();
        error!("{message}");
        StorageError::IO {
            source: StorageIOError::write_snapshot(None, &std::io::Error::other(message)),
        }
    }

    fn validate_id(id: &str) -> StorageResult<()> {
        if id.is_empty()
            || id.len() > 180
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(Self::file_error("Invalid snapshot id for local file name"));
        }
        Ok(())
    }

    pub async fn cleanup_incomplete_snapshots(&self) -> StorageResult<()> {
        let directory = self.data_dir.clone();
        let files = self.files.clone();
        let resources = self.resources.clone();
        self.run_file_io(move || {
            let metadata = std::fs::symlink_metadata(&directory).map_err(Self::file_error)?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(Self::file_error("Snapshot directory must not be a symlink").into());
            }
            for entry in std::fs::read_dir(&directory).map_err(Self::file_error)? {
                let entry = entry.map_err(Self::file_error)?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let staged = name.starts_with(".snapshot_")
                    && (name.contains("_install_")
                        || name.contains("_save_")
                        || name.contains("_receive_"));
                if name != "snapshot.temp" && !staged {
                    if Self::parse_snapshot_file_name(&name).is_some() {
                        register_snapshot(&files, &resources, &entry.path())
                            .map_err(Self::file_error)?;
                    }
                    continue;
                }
                let kind = entry.file_type().map_err(Self::file_error)?;
                if kind.is_file() || kind.is_symlink() {
                    std::fs::remove_file(entry.path()).map_err(Self::file_error)?;
                }
            }
            Ok(())
        })
        .await
    }

    // Generate a unique snapshot ID based on the current timestamp and last log id
    pub fn generate_snapshot_id(last_log_id: Option<&KLogId>) -> String {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let now = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let process = std::process::id();
        match last_log_id {
            Some(log_id) => {
                format!(
                    "{now}_{}_{process}_{sequence}_{}",
                    log_id.leader_id, log_id.index
                )
            }
            None => {
                format!("{now}_0_{process}_{sequence}_0")
            }
        }
    }

    // Parse a snapshot ID into its timestamp and log id components
    fn parse_snapshot_id(sid: &str) -> Option<(i64, u64)> {
        // First part is the timestamp, last part is the log id
        let Some((ts, _)) = sid.split_once('_') else {
            return None;
        };

        let Ok(ts) = ts.parse::<i64>() else {
            return None;
        };

        let Some((_, log_id)) = sid.rsplit_once('_') else {
            return None;
        };

        let Ok(log_id) = log_id.parse::<u64>() else {
            return None;
        };

        Some((ts, log_id))
    }

    fn parse_snapshot_file_name(file_name: &str) -> Option<(i64, u64)> {
        if !file_name.starts_with("snapshot_") {
            return None;
        }

        // First trim the "snapshot_" prefix
        let sid = &file_name["snapshot_".len()..];

        Self::parse_snapshot_id(sid)
    }

    fn make_atomic_temp_path(&self, snapshot_id: &str, reason: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        self.data_dir.join(format!(
            ".snapshot_{}_{}_{}_{}",
            snapshot_id,
            reason,
            std::process::id(),
            nanos
        ))
    }

    pub async fn begin_receiving_snapshot(&self) -> StorageResult<Box<SnapshotFile>> {
        let path = self.make_atomic_temp_path("incoming", "receive");
        let directory = self.data_dir.clone();
        let resources = self.resources.clone();
        self.run_file_io(move || {
            let limit = resources.limits.max_snapshot_bytes;
            let reservation = resources
                .reserve(limit, &directory)
                .map_err(Self::file_error)?;
            let guard = SnapshotPath::new(path.clone(), reservation, true);
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(Self::file_error)?;
            Ok(Box::new(SnapshotFile::new(
                tokio::fs::File::from_std(file),
                guard,
                limit,
            )))
        })
        .await
    }

    pub async fn stage_snapshot(
        &self,
        meta: &KSnapshotMeta,
        mut snapshot: Box<SnapshotFile>,
    ) -> StorageResult<(Arc<SnapshotPath>, KSnapshotData)> {
        Self::validate_id(&meta.snapshot_id)?;
        snapshot.flush().await.map_err(Self::file_error)?;
        snapshot.sync_all().await.map_err(Self::file_error)?;
        snapshot
            .seek(std::io::SeekFrom::Start(0))
            .await
            .map_err(Self::file_error)?;
        let length = snapshot.metadata().await.map_err(Self::file_error)?.len();
        let limit = self.resources.limits.max_snapshot_bytes;
        if length > limit {
            return Err(Self::file_error("Snapshot exceeds byte limit"));
        }
        let path = self.make_atomic_temp_path(&meta.snapshot_id, "install");
        let directory = self.data_dir.clone();
        let resources = self.resources.clone();
        let (guard, mut file) = self
            .run_file_io(move || {
                let guard = SnapshotPath::new(
                    path.clone(),
                    resources
                        .reserve(length, &directory)
                        .map_err(Self::file_error)?,
                    true,
                );
                let file = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(path)
                    .map_err(Self::file_error)?;
                Ok((guard, tokio::fs::File::from_std(file)))
            })
            .await?;
        let copied = {
            #[cfg(test)]
            let mut file = self.resources.fault_writer(&mut file, "stage-write");
            tokio::io::copy(
                &mut tokio::io::AsyncReadExt::take(&mut snapshot, length + 1),
                &mut file,
            )
            .await
            .map_err(Self::file_error)?
        };
        if copied != length {
            return Err(Self::file_error("Snapshot stream length changed"));
        }
        file.flush().await.map_err(Self::file_error)?;
        #[cfg(test)]
        self.resources
            .sync_io("stage-sync", copied)
            .map_err(Self::file_error)?;
        file.sync_all().await.map_err(Self::file_error)?;
        drop(file);
        drop(snapshot);
        let retained = guard.clone();
        let data = self
            .run_file_io(
                move || Ok(KSnapshotData::read(retained, limit).map_err(Self::file_error)?),
            )
            .await?;
        if data.meta != *meta {
            return Err(Self::file_error("Snapshot metadata mismatch"));
        }
        Ok((guard, data))
    }

    pub async fn publish_staged_snapshot(
        &self,
        meta: &KSnapshotMeta,
        guard: &Arc<SnapshotPath>,
    ) -> StorageResult<()> {
        Self::validate_id(&meta.snapshot_id)?;
        let target = self.data_dir.join(format!("snapshot_{}", meta.snapshot_id));
        let guard = guard.clone();
        let directory = self.data_dir.clone();
        let files = self.files.clone();
        let resources = self.resources.clone();
        self.run_file_io(move || {
            if target.exists() {
                if same_snapshot_file(&guard.path(), &target).map_err(Self::file_error)? {
                    register_snapshot(&files, &resources, &target).map_err(Self::file_error)?;
                    return Ok(());
                }
                return Err(
                    Self::file_error("Snapshot ID already exists with different contents").into(),
                );
            }
            std::fs::rename(guard.path(), &target).map_err(Self::file_error)?;
            guard.set_path(target.clone());
            guard.keep();
            files.lock().unwrap().insert(target.clone(), guard);
            #[cfg(test)]
            resources
                .sync_io(
                    "publish-dir-sync",
                    std::fs::metadata(&target).map_err(Self::file_error)?.len(),
                )
                .map_err(Self::file_error)?;
            std::fs::File::open(directory)
                .and_then(|f| f.sync_all())
                .map_err(Self::file_error)?;
            Ok(())
        })
        .await
    }

    pub async fn load_snapshot_from_file(
        &self,
        meta: Option<&KSnapshotMeta>,
        path: &Path,
    ) -> StorageResult<KSnapshotData> {
        let meta = meta.cloned();
        let path = path.to_owned();
        let resources = self.resources.clone();
        let files = self.files.clone();
        self.run_file_io(move || {
            let guard = register_snapshot(&files, &resources, &path).map_err(Self::file_error)?;
            let data = KSnapshotData::read(guard, resources.limits.max_snapshot_bytes)
                .map_err(Self::file_error)?;
            Self::validate_id(&data.meta.snapshot_id)?;
            if meta.as_ref().is_some_and(|meta| *meta != data.meta) {
                return Err(Self::file_error("Snapshot metadata mismatch").into());
            }
            Ok(data)
        })
        .await
    }

    pub(crate) async fn load_published_snapshot(
        &self,
        meta: &KSnapshotMeta,
    ) -> StorageResult<KSnapshotData> {
        Self::validate_id(&meta.snapshot_id)?;
        let path = self.data_dir.join(format!("snapshot_{}", meta.snapshot_id));
        self.load_snapshot_from_file(Some(meta), &path).await
    }

    pub async fn open_snapshot(&self, path: &Path) -> StorageResult<SnapshotFile> {
        let path = path.to_owned();
        let resources = self.resources.clone();
        let files = self.files.clone();
        self.run_file_io(move || {
            let guard = register_snapshot(&files, &resources, &path).map_err(Self::file_error)?;
            let file = std::fs::File::open(&path).map_err(Self::file_error)?;
            Ok(SnapshotFile::new(tokio::fs::File::from_std(file), guard, 0))
        })
        .await
    }

    pub async fn save_snapshot_to_file(&self, snapshot: KSnapshotData) -> StorageResult<PathBuf> {
        Self::validate_id(&snapshot.meta.snapshot_id)?;
        let path = self
            .data_dir
            .join(format!("snapshot_{}", snapshot.meta.snapshot_id));
        let tmp = self.make_atomic_temp_path(&snapshot.meta.snapshot_id, "save");
        let directory = self.data_dir.clone();
        let resources = self.resources.clone();
        let files = self.files.clone();
        self.run_file_io(move || {
            if path.exists() {
                return Err(Self::file_error("Snapshot file already exists").into());
            }
            let meta = serde_json::to_vec(&snapshot.meta).map_err(Self::file_error)?;
            if meta.len() as u64 > MAX_META_BYTES {
                return Err(Self::file_error("Snapshot metadata exceeds limit").into());
            }
            let length = snapshot
                .klog_data
                .len()
                .checked_add(20 + meta.len() as u64)
                .ok_or_else(|| Self::file_error("Snapshot length overflow"))?;
            if length > resources.limits.max_snapshot_bytes {
                return Err(Self::file_error("Snapshot exceeds byte limit").into());
            }
            let guard = SnapshotPath::new(
                tmp.clone(),
                resources
                    .reserve(length, &directory)
                    .map_err(Self::file_error)?,
                true,
            );
            let mut file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp)
                .map_err(Self::file_error)?;
            {
                #[cfg(test)]
                let mut file = resources.fault_writer(&mut file, "publish-write");
                file.write_all(SNAPSHOT_MAGIC).map_err(Self::file_error)?;
                file.write_all(&(meta.len() as u32).to_be_bytes())
                    .map_err(Self::file_error)?;
                file.write_all(&meta).map_err(Self::file_error)?;
                file.write_all(&snapshot.klog_data.len().to_be_bytes())
                    .map_err(Self::file_error)?;
                copy_exact(
                    &mut snapshot.klog_data.reader().map_err(Self::file_error)?,
                    &mut file,
                    snapshot.klog_data.len(),
                )
                .map_err(Self::file_error)?;
            }
            #[cfg(test)]
            resources
                .sync_io("publish-sync", length)
                .map_err(Self::file_error)?;
            file.sync_all().map_err(Self::file_error)?;
            drop(file);
            std::fs::rename(&tmp, &path).map_err(Self::file_error)?;
            guard.set_path(path.clone());
            guard.keep();
            files.lock().unwrap().insert(path.clone(), guard);
            #[cfg(test)]
            resources
                .sync_io("publish-dir-sync", length)
                .map_err(Self::file_error)?;
            std::fs::File::open(directory)
                .and_then(|f| f.sync_all())
                .map_err(Self::file_error)?;
            Ok(path)
        })
        .await
    }

    // Load the most recent snapshot from the snapshots directory
    pub async fn load_current_snapshot(&self) -> StorageResult<Option<(PathBuf, KSnapshotData)>> {
        self.load_snapshot_matching(None).await
    }

    pub async fn load_snapshot_at_or_before(
        &self,
        applied: Option<KLogId>,
    ) -> StorageResult<Option<(PathBuf, KSnapshotData)>> {
        self.load_snapshot_matching(Some(applied)).await
    }

    async fn load_snapshot_matching(
        &self,
        applied: Option<Option<KLogId>>,
    ) -> StorageResult<Option<(PathBuf, KSnapshotData)>> {
        if !self.data_dir.exists() {
            return Ok(None);
        }
        let mut list = tokio::fs::read_dir(&self.data_dir)
            .await
            .map_err(|e| StorageError::IO {
                source: StorageIOError::read(&e),
            })?;
        let mut files = Vec::new();
        while let Some(entry) = list.next_entry().await.map_err(|e| StorageError::IO {
            source: StorageIOError::read(&e),
        })? {
            let name = entry.file_name();
            let Some((timestamp, index)) =
                Self::parse_snapshot_file_name(name.to_str().unwrap_or_default())
            else {
                continue;
            };
            if !entry
                .file_type()
                .await
                .map_err(|e| StorageError::IO {
                    source: StorageIOError::read(&e),
                })?
                .is_file()
            {
                continue;
            }
            if applied.is_some_and(|max| index > max.map(|id| id.index).unwrap_or(0)) {
                continue;
            }
            files.push((index, timestamp, entry.path()));
        }
        files.sort_by(|a, b| b.cmp(a));
        for (_, _, path) in files {
            let snapshot = self.load_snapshot_from_file(None, &path).await?;
            if applied.is_none_or(|max| snapshot.meta.last_log_id <= max) {
                return Ok(Some((path, snapshot)));
            }
        }
        Ok(None)
    }

    pub async fn clean_old_snapshots(&self, last_snapshot_id: &str) -> StorageResult<()> {
        let Some(keep_from) = Self::parse_snapshot_id(last_snapshot_id) else {
            return Ok(());
        };
        if !self.data_dir.exists() {
            warn!("Snapshots directory does not exist: {:?}", self.data_dir);
            return Ok(());
        }

        // Read the snapshots directory and find all snapshot files
        let mut list = tokio::fs::read_dir(&self.data_dir).await.map_err(|err| {
            let msg = format!("Failed to read snapshots directory: {}", err);
            error!("{}", msg);
            StorageError::IO {
                source: StorageIOError::read(&err),
            }
        })?;

        let mut snapshots = vec![];
        while let Ok(Some(entry)) = list.next_entry().await {
            let file_name = entry.file_name();
            let name = file_name.to_str().unwrap_or_default();
            if !name.starts_with("snapshot_") {
                info!("Ignoring non-snapshot file in snapshots dir: {}", name);
                continue;
            }

            let meta = entry.metadata().await.map_err(|err| {
                let msg = format!("Failed to get metadata for snapshot file {}: {}", name, err);
                error!("{}", msg);
                StorageError::IO {
                    source: StorageIOError::read(&err),
                }
            })?;
            if meta.is_dir() {
                warn!("Ignoring directory in snapshots dir: {}", name);
                continue;
            }

            if Self::parse_snapshot_file_name(name)
                .is_some_and(|(ts, index)| (index, ts) < (keep_from.1, keep_from.0))
            {
                snapshots.push(entry.path());
            }
        }

        // Delete all old snapshots
        for path in snapshots {
            info!("Removing old snapshot file {:?}", path);
            if let Some(guard) = self.files.lock().unwrap().remove(&path) {
                guard.retire();
            } else {
                tokio::fs::remove_file(&path)
                    .await
                    .map_err(Self::file_error)?;
            }
        }

        info!("Old snapshots cleanup completed.");
        Ok(())
    }

    /// Remove all snapshots in the snapshots directory
    pub async fn clean_all_snapshots(&self) -> StorageResult<()> {
        let directory = self.data_dir.clone();
        let files = self.files.clone();
        self.run_file_io(move || {
            for entry in std::fs::read_dir(directory).map_err(Self::file_error)? {
                let entry = entry.map_err(Self::file_error)?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if Self::parse_snapshot_file_name(&name).is_none() {
                    continue;
                }
                if let Some(guard) = files.lock().unwrap().remove(&entry.path()) {
                    guard.retire();
                } else {
                    std::fs::remove_file(entry.path()).map_err(Self::file_error)?;
                }
            }
            Ok(())
        })
        .await
    }
}

pub type SnapshotManagerRef = Arc<SnapshotManager>;

fn register_snapshot(
    files: &Mutex<BTreeMap<PathBuf, Arc<SnapshotPath>>>,
    resources: &Arc<SnapshotResources>,
    path: &Path,
) -> std::io::Result<Arc<SnapshotPath>> {
    let mut files = files.lock().unwrap();
    if let Some(file) = files.get(path) {
        return Ok(file.clone());
    }
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > resources.limits.max_snapshot_bytes {
        return Err(std::io::Error::other(
            "Invalid snapshot file or byte limit exceeded",
        ));
    }
    let guard = SnapshotPath::new(
        path.to_owned(),
        resources.reserve_existing(meta.len())?,
        false,
    );
    files.insert(path.to_owned(), guard.clone());
    Ok(guard)
}

fn same_snapshot_file(left: &Path, right: &Path) -> std::io::Result<bool> {
    let mut left = std::fs::File::open(left)?;
    let mut right = std::fs::File::open(right)?;
    let length = left.metadata()?.len();
    if !right.metadata()?.is_file() || right.metadata()?.len() != length {
        return Ok(false);
    }
    let mut a = [0; crate::snapshot_io::COPY_BUFFER_BYTES];
    let mut b = [0; crate::snapshot_io::COPY_BUFFER_BYTES];
    let mut remaining = length;
    while remaining > 0 {
        let n = remaining.min(a.len() as u64) as usize;
        left.read_exact(&mut a[..n])?;
        right.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(true)
}

#[cfg(test)]
mod streaming_tests {
    use super::*;

    #[tokio::test]
    async fn snapshot_retired_send_handles_keep_bytes_accounted_and_startup_recounts_files()
    -> anyhow::Result<()> {
        use tokio::io::AsyncReadExt;
        let root = crate::test::common::unique_test_path("published_quota");
        let resources = SnapshotResources::new(SnapshotLimits::default()).unwrap();
        let manager = SnapshotManager::with_resources(root.clone(), resources.clone());
        let old = manager
            .save_snapshot_to_file(KSnapshotData::new(
                KSnapshotMeta {
                    last_log_id: None,
                    last_membership: Default::default(),
                    snapshot_id: "100_0".into(),
                },
                vec![1; 1024],
            ))
            .await?;
        let pinned = manager.load_snapshot_from_file(None, &old).await?;
        let file_io = manager.file_io.acquire().await?;
        let mut send =
            tokio::time::timeout(std::time::Duration::from_secs(1), pinned.open_snapshot())
                .await??;
        drop(file_io);
        let old_size = std::fs::metadata(&old)?.len();
        let new = manager
            .save_snapshot_to_file(KSnapshotData::new(
                KSnapshotMeta {
                    last_log_id: None,
                    last_membership: Default::default(),
                    snapshot_id: "200_0".into(),
                },
                vec![2; 1024],
            ))
            .await?;
        let new_size = std::fs::metadata(&new)?.len();
        manager.clean_old_snapshots("200_0").await?;
        assert_eq!(resources.used(), old_size + new_size);
        let mut bytes = Vec::new();
        send.read_to_end(&mut bytes).await?;
        assert_eq!(bytes.len() as u64, old_size);
        assert!(old.exists());
        drop(send);
        assert!(old.exists());
        assert_eq!(resources.used(), old_size + new_size);
        drop(pinned);
        assert!(!old.exists());
        assert_eq!(resources.used(), new_size);
        drop(manager);
        assert_eq!(resources.used(), 0);
        let manager = SnapshotManager::with_resources(root.clone(), resources.clone());
        manager.cleanup_incomplete_snapshots().await?;
        assert_eq!(resources.used(), new_size);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn snapshot_identical_publication_retry_keeps_existing_send_handle_valid()
    -> anyhow::Result<()> {
        use tokio::io::AsyncReadExt;
        let root = crate::test::common::unique_test_path("snapshot_retry");
        let resources = SnapshotResources::new(SnapshotLimits::default()).unwrap();
        let manager = SnapshotManager::with_resources(root.clone(), resources.clone());
        let meta = KSnapshotMeta {
            last_log_id: None,
            last_membership: Default::default(),
            snapshot_id: "100_0".into(),
        };
        let path = manager
            .save_snapshot_to_file(KSnapshotData::new(meta.clone(), vec![1, 2, 3]))
            .await?;
        let size = std::fs::metadata(&path)?.len();
        let outgoing = manager.open_snapshot(&path).await?;
        let (stage, data) = manager.stage_snapshot(&meta, Box::new(outgoing)).await?;
        manager.publish_staged_snapshot(&meta, &stage).await?;
        drop(data);
        drop(stage);
        assert_eq!(resources.used(), size);
        let mut stream = manager.open_snapshot(&path).await?;
        manager.clean_all_snapshots().await?;
        assert_eq!(resources.used(), size);
        let mut data = Vec::new();
        stream.read_to_end(&mut data).await?;
        assert_eq!(data.len() as u64, size);
        drop(stream);
        assert_eq!(resources.used(), 0);
        assert!(!path.exists());
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn snapshot_stream_rejects_metadata_bombs_truncation_and_old_versions()
    -> anyhow::Result<()> {
        let root = crate::test::common::unique_test_path("snapshot_header_limits");
        let resources = SnapshotResources::new(SnapshotLimits::default()).unwrap();
        let manager = SnapshotManager::with_resources(root.clone(), resources.clone());
        let meta = KSnapshotMeta {
            last_log_id: None,
            last_membership: Default::default(),
            snapshot_id: "100_0".into(),
        };
        let mut oversized = SNAPSHOT_MAGIC.to_vec();
        oversized.extend(u32::MAX.to_be_bytes());
        let valid = manager
            .save_snapshot_to_file(KSnapshotData::new(meta.clone(), vec![3; 64]))
            .await?;
        let mut truncated = std::fs::read(&valid)?;
        truncated.pop();
        let mut trailing = std::fs::read(&valid)?;
        trailing.push(0);
        let before = resources.used();
        for bytes in [oversized, truncated, trailing, b"KLOGFMT1old".to_vec()] {
            let mut incoming = manager.begin_receiving_snapshot().await?;
            incoming.write_all(&bytes).await?;
            assert!(manager.stage_snapshot(&meta, incoming).await.is_err());
            assert_eq!(resources.used(), before);
            assert_eq!(std::fs::read_dir(root.join("snapshots"))?.count(), 1);
        }
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
