use crate::util::persist_format::{PersistPayloadType, decode_with_header, encode_with_header};
use crate::{KLogId, StorageResult};
use crate::{KNode, KNodeId};
use openraft::{StorageError, StorageIOError};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::AsyncSeekExt;
use tokio::io::AsyncWriteExt;

pub type KSnapshotMeta = openraft::SnapshotMeta<KNodeId, KNode>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KSnapshotData {
    pub meta: KSnapshotMeta,
    pub klog_data: Vec<u8>,
}

impl KSnapshotData {
    pub fn new(meta: KSnapshotMeta, klog_data: Vec<u8>) -> Self {
        Self { meta, klog_data }
    }

    pub fn serialize(&self) -> Result<Vec<u8>, String> {
        let buf = encode_with_header(PersistPayloadType::SnapshotData, self).map_err(|e| {
            let msg = format!("Failed to serialize KSnapshotData with header: {}", e);
            error!("{}", msg);
            msg
        })?;

        Ok(buf)
    }

    pub fn deserialize(data: &[u8]) -> Result<Self, String> {
        let snapshot = decode_with_header(PersistPayloadType::SnapshotData, data).map_err(|e| {
            let msg = format!("Failed to deserialize KSnapshotData with header: {}", e);
            error!("{}", msg);
            msg
        })?;

        Ok(snapshot)
    }
}

#[derive(Debug)]
pub struct SnapshotManager {
    data_dir: PathBuf,
}

impl SnapshotManager {
    pub fn new(parent_dir: PathBuf) -> Self {
        let data_dir = parent_dir.join("snapshots");
        if let Err(e) = std::fs::create_dir_all(&data_dir) {
            error!("Failed to create snapshot directory: {}", e);
        }

        info!("Snapshot directory set to: {:?}", data_dir);

        Self { data_dir }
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

    fn get_temp_snapshot_path(&self) -> PathBuf {
        self.data_dir.join("snapshot.temp")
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

    async fn sync_snapshot_dir(&self) -> std::io::Result<()> {
        let dir = self.data_dir.clone();
        tokio::task::spawn_blocking(move || {
            let dir_handle = std::fs::File::open(&dir)?;
            dir_handle.sync_all()
        })
        .await
        .map_err(|e| std::io::Error::other(format!("Failed to join dir fsync task: {}", e)))?
    }

    async fn write_stream_to_temp<R>(&self, tmp: &Path, src: &mut R) -> std::io::Result<u64>
    where
        R: tokio::io::AsyncRead + Unpin,
    {
        let mut tmp_file = tokio::fs::File::create_new(tmp).await?;
        let copied = tokio::io::copy(src, &mut tmp_file).await?;
        tmp_file.flush().await?;
        tmp_file.sync_all().await?;
        Ok(copied)
    }

    async fn write_bytes_to_temp(&self, tmp: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut tmp_file = tokio::fs::File::create_new(tmp).await?;
        tmp_file.write_all(bytes).await?;
        tmp_file.flush().await?;
        tmp_file.sync_all().await?;
        Ok(())
    }

    async fn commit_temp_as_snapshot(&self, tmp: &Path, dest: &Path) -> std::io::Result<()> {
        tokio::fs::rename(tmp, dest).await?;
        self.sync_snapshot_dir().await
    }

    pub async fn begin_receiving_snapshot(&self) -> StorageResult<Box<tokio::fs::File>> {
        let path = self.get_temp_snapshot_path();
        info!("Saving incoming snapshot to {:?}", path);

        // Clean up possible existing old data
        if path.exists() {
            if let Err(e) = tokio::fs::remove_file(&path).await {
                error!("Failed to remove existing snapshot file: {}", e);
            } else {
                info!("Removed existing snapshot file: {:?}", path);
            }
        }

        match tokio::fs::File::create(&path).await {
            Ok(file) => Ok(Box::new(file)),
            Err(err) => {
                error!("Failed to create snapshot file: {}", err);
                Err(StorageError::IO {
                    source: StorageIOError::write(&err),
                })
            }
        }
    }

    pub async fn stage_snapshot(
        &self,
        meta: &KSnapshotMeta,
        mut snapshot: Box<tokio::fs::File>,
    ) -> StorageResult<(PathBuf, KSnapshotData)> {
        let tmp = self.make_atomic_temp_path(&meta.snapshot_id, "install");
        info!("Staging snapshot {} at {:?}", meta.snapshot_id, tmp);

        snapshot
            .seek(std::io::SeekFrom::Start(0))
            .await
            .map_err(|err| {
                let msg = format!(
                    "Failed to rewind incoming snapshot stream for {}: {}",
                    meta.snapshot_id, err
                );
                error!("{}", msg);
                let io_err = std::io::Error::other(msg);
                StorageError::IO {
                    source: StorageIOError::write_snapshot(Some(meta.signature()), &io_err),
                }
            })?;

        self.write_stream_to_temp(&tmp, &mut snapshot)
            .await
            .map_err(|err| {
                let _ = std::fs::remove_file(&tmp);
                let msg = format!(
                    "Failed to persist temp snapshot file {:?} before atomic rename: {}",
                    tmp, err
                );
                error!("{}", msg);
                let io_err = std::io::Error::other(msg);
                StorageError::IO {
                    source: StorageIOError::write_snapshot(Some(meta.signature()), &io_err),
                }
            })?;

        let loaded = self.load_snapshot_from_file(Some(meta), &tmp).await?;
        if &loaded.meta != meta {
            let _ = tokio::fs::remove_file(&tmp).await;
            let message = format!(
                "Snapshot metadata mismatch: expected={meta:?}, actual={:?}",
                loaded.meta
            );
            error!("{}", message);
            return Err(StorageError::IO {
                source: StorageIOError::write_snapshot(
                    Some(meta.signature()),
                    &std::io::Error::other(message),
                ),
            });
        }

        Ok((tmp, loaded))
    }

    pub async fn publish_staged_snapshot(
        &self,
        meta: &KSnapshotMeta,
        tmp: &Path,
    ) -> StorageResult<()> {
        let dest = self.data_dir.join(format!("snapshot_{}", meta.snapshot_id));
        self.commit_temp_as_snapshot(tmp, &dest)
            .await
            .map_err(|error| {
                let message = format!(
                    "Failed to publish installed snapshot {}: {}",
                    meta.snapshot_id, error
                );
                error!("{}", message);
                StorageError::IO {
                    source: StorageIOError::write_snapshot(
                        Some(meta.signature()),
                        &std::io::Error::other(message),
                    ),
                }
            })
    }

    pub async fn load_snapshot_from_file(
        &self,
        meta: Option<&KSnapshotMeta>,
        path: &Path,
    ) -> StorageResult<KSnapshotData> {
        let bytes = tokio::fs::read(&path).await.map_err(|e| {
            let msg = format!("Failed to read snapshot file {:?}: {}", path, e);
            error!("{}", msg);
            StorageIOError::read_snapshot(meta.map(|m| m.signature()), &e)
        })?;

        let snapshot = KSnapshotData::deserialize(&bytes).map_err(|e| {
            let msg = format!("Failed to deserialize snapshot data: {}", e);
            error!("{}", msg);
            StorageError::IO {
                source: StorageIOError::read_snapshot(
                    meta.map(|m| m.signature()),
                    &std::io::Error::new(std::io::ErrorKind::InvalidData, msg),
                ),
            }
        })?;

        Ok(snapshot)
    }

    pub async fn save_snapshot_to_file(&self, snapshot: &KSnapshotData) -> StorageResult<PathBuf> {
        let path = self
            .data_dir
            .join(format!("snapshot_{}", snapshot.meta.snapshot_id));
        let tmp = self.make_atomic_temp_path(&snapshot.meta.snapshot_id, "save");
        info!("Saving snapshot to file {:?}", path);

        let bytes = snapshot.serialize().map_err(|e| {
            let msg = format!("Failed to serialize snapshot data: {}", e);
            error!("{}", msg);
            StorageError::IO {
                source: StorageIOError::write_state_machine(&std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    msg,
                )),
            }
        })?;

        // Keep previous behavior: snapshot_id collision is treated as error.
        if path.exists() {
            let msg = format!(
                "Snapshot file already exists, refusing overwrite: {:?}",
                path
            );
            error!("{}", msg);
            let io_err = std::io::Error::other(msg);
            return Err(StorageError::IO {
                source: StorageIOError::write_state_machine(&io_err),
            });
        }

        self.write_bytes_to_temp(&tmp, &bytes).await.map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            let msg = format!(
                "Failed to persist temp snapshot file {:?} before atomic rename: {}",
                tmp, e
            );
            error!("{}", msg);
            let io_err = std::io::Error::other(msg);
            StorageError::IO {
                source: StorageIOError::write_state_machine(&io_err),
            }
        })?;

        self.commit_temp_as_snapshot(&tmp, &path)
            .await
            .map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                let msg = format!(
                    "Failed to atomically publish snapshot file {:?} from {:?}: {}",
                    path, tmp, e
                );
                error!("{}", msg);
                let io_err = std::io::Error::other(msg);
                StorageError::IO {
                    source: StorageIOError::write_state_machine(&io_err),
                }
            })?;

        Ok(path)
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
            if let Err(e) = tokio::fs::remove_file(&path).await {
                error!("Failed to remove old snapshot file {:?}: {}", path, e);
            }
        }

        info!("Old snapshots cleanup completed.");
        Ok(())
    }

    /// Remove all snapshots in the snapshots directory
    pub async fn clean_all_snapshots(&self) -> StorageResult<()> {
        if !self.data_dir.exists() {
            warn!("Snapshots directory does not exist: {:?}", self.data_dir);
            return Ok(());
        }

        // Remove the snapshots directory and all its contents
        info!("Removing all snapshots in directory {:?}", self.data_dir);
        if let Err(e) = tokio::fs::remove_dir_all(&self.data_dir).await {
            error!(
                "Failed to remove snapshots directory {:?}: {}",
                self.data_dir, e
            );
            return Err(StorageError::IO {
                source: StorageIOError::write(&e),
            });
        }

        // Recreate the snapshots directory
        if let Err(e) = tokio::fs::create_dir_all(&self.data_dir).await {
            error!(
                "Failed to recreate snapshots directory {:?}: {}",
                self.data_dir, e
            );
            return Err(StorageError::IO {
                source: StorageIOError::write(&e),
            });
        }

        info!("All snapshots removed and directory recreated.");
        Ok(())
    }
}

pub type SnapshotManagerRef = Arc<SnapshotManager>;
