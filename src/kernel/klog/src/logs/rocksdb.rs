use openraft::entry::RaftPayload;
use openraft::storage::{LogFlushed, RaftLogStorage};
use openraft::{Entry, LogId, OptionalSend, RaftLogReader, Vote};
use rocksdb::{
    ColumnFamilyDescriptor, DB, Direction, IteratorMode, Options, WriteBatch, WriteOptions,
};
use std::fmt::Debug;
use std::ops::{Bound, RangeBounds};
use std::path::Path;
use std::sync::Arc;

use crate::util::persist_format::{PersistPayloadType, decode_with_header, encode_with_header};
use crate::{KNodeId, KTypeConfig, StorageResult};

type LogEntry = Entry<KTypeConfig>;

const META_VOTE: &[u8] = b"vote";
const META_LAST_PURGED: &[u8] = b"last_purged";
const META_COMMITTED: &[u8] = b"committed";
const CF_LOGS: &str = "raft_logs";
const CF_META: &str = "raft_meta";

#[derive(Debug, Clone)]
pub struct RocksDbLogStorage {
    db: Arc<DB>,
    sync_write: bool,
    writes: Arc<tokio::sync::Semaphore>,
    reads: Arc<tokio::sync::Semaphore>,
    state_machine: Option<crate::state_machine::KLogStateMachine>,
}

impl RocksDbLogStorage {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        Self::open_with_sync(path, true)
    }

    pub fn open_with_sync<P: AsRef<Path>>(path: P, sync_write: bool) -> Result<Self, String> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Failed to create rocksdb parent dir {}: {}",
                    parent.display(),
                    e
                )
            })?;
        }

        let mut opts = Options::default();
        opts.create_if_missing(true);
        opts.create_missing_column_families(true);
        opts.set_atomic_flush(true);
        opts.set_max_open_files(crate::util::ROCKSDB_MAX_OPEN_FILES);

        let mut logs_cf_opts = Options::default();
        logs_cf_opts.set_write_buffer_size(64 * 1024 * 1024);
        let mut meta_cf_opts = Options::default();
        meta_cf_opts.set_write_buffer_size(4 * 1024 * 1024);

        let cfs = vec![
            ColumnFamilyDescriptor::new(CF_LOGS, logs_cf_opts),
            ColumnFamilyDescriptor::new(CF_META, meta_cf_opts),
        ];

        let db = DB::open_cf_descriptors(&opts, path.as_ref(), cfs).map_err(|e| {
            format!(
                "Failed to open rocksdb raft log at {}: {}",
                path.as_ref().display(),
                e
            )
        })?;

        Ok(Self {
            db: Arc::new(db),
            sync_write,
            writes: Arc::new(tokio::sync::Semaphore::new(1)),
            reads: Arc::new(tokio::sync::Semaphore::new(4)),
            state_machine: None,
        })
    }

    pub fn with_state_machine(
        mut self,
        state_machine: crate::state_machine::KLogStateMachine,
    ) -> Self {
        self.state_machine = Some(state_machine);
        self
    }

    pub async fn wait_io_idle(&self) -> StorageResult<()> {
        let _writes =
            self.writes
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| openraft::StorageError::IO {
                    source: openraft::StorageIOError::write(&std::io::Error::other(e.to_string())),
                })?;
        let _reads = self
            .reads
            .clone()
            .acquire_many_owned(4)
            .await
            .map_err(|e| openraft::StorageError::IO {
                source: openraft::StorageIOError::read(&std::io::Error::other(e.to_string())),
            })?;
        Ok(())
    }

    async fn run_io<T, F>(&self, read: bool, operation: F) -> StorageResult<T>
    where
        T: Send + 'static,
        F: FnOnce(Self) -> Result<T, Box<openraft::StorageError<KNodeId>>> + Send + 'static,
    {
        let slots = if read { &self.reads } else { &self.writes };
        let permit =
            slots
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| openraft::StorageError::IO {
                    source: openraft::StorageIOError::write(&std::io::Error::other(e.to_string())),
                })?;
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation(this)
        })
        .await
        .map_err(|e| {
            error!("Raft log blocking task failed: {e}");
            openraft::StorageError::IO {
                source: openraft::StorageIOError::write(&std::io::Error::other(e.to_string())),
            }
        })?
        .map_err(|error| *error)
    }

    fn write_options(&self) -> WriteOptions {
        let mut opts = WriteOptions::default();
        opts.set_sync(self.sync_write);
        opts
    }

    fn ser<T: serde::Serialize>(payload_type: PersistPayloadType, v: &T) -> StorageResult<Vec<u8>> {
        encode_with_header(payload_type, v).map_err(|e| {
            let io_err = std::io::Error::other(format!("Failed to serialize value: {}", e));
            openraft::StorageError::IO {
                source: openraft::StorageIOError::write(&io_err),
            }
        })
    }

    fn de<T: serde::de::DeserializeOwned>(
        expected_type: PersistPayloadType,
        bytes: &[u8],
        what: &str,
    ) -> StorageResult<T> {
        decode_with_header(expected_type, bytes).map_err(|e| {
            let io_err = std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Failed to deserialize {}: {}", what, e),
            );
            openraft::StorageError::IO {
                source: openraft::StorageIOError::read(&io_err),
            }
        })
    }

    fn db_read_err(err: rocksdb::Error) -> openraft::StorageError<KNodeId> {
        let io_err = std::io::Error::other(format!("RocksDB read error: {}", err));
        openraft::StorageError::IO {
            source: openraft::StorageIOError::read(&io_err),
        }
    }

    fn db_write_err(err: rocksdb::Error) -> openraft::StorageError<KNodeId> {
        let io_err = std::io::Error::other(format!("RocksDB write error: {}", err));
        openraft::StorageError::IO {
            source: openraft::StorageIOError::write(&io_err),
        }
    }

    fn cf_handle_err(cf: &str) -> openraft::StorageError<KNodeId> {
        let io_err = std::io::Error::other(format!("Missing rocksdb column family '{}'", cf));
        openraft::StorageError::IO {
            source: openraft::StorageIOError::read(&io_err),
        }
    }

    fn entry_key(index: u64) -> [u8; 8] {
        index.to_be_bytes()
    }

    fn decode_entry_key(key: &[u8]) -> StorageResult<u64> {
        if key.len() != 8 {
            let io_err = std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Invalid raft log key length: {}", key.len()),
            );
            return Err(openraft::StorageError::IO {
                source: openraft::StorageIOError::read(&io_err),
            });
        }

        let mut buf = [0u8; 8];
        buf.copy_from_slice(key);
        Ok(u64::from_be_bytes(buf))
    }

    fn read_meta_value(&self, key: &[u8]) -> StorageResult<Option<Vec<u8>>> {
        let meta_cf = self
            .db
            .cf_handle(CF_META)
            .ok_or_else(|| Self::cf_handle_err(CF_META))?;

        self.db.get_cf(&meta_cf, key).map_err(Self::db_read_err)
    }

    fn write_meta_value(&self, key: &[u8], value: &[u8]) -> StorageResult<()> {
        let meta_cf = self
            .db
            .cf_handle(CF_META)
            .ok_or_else(|| Self::cf_handle_err(CF_META))?;

        self.db
            .put_cf_opt(&meta_cf, key, value, &self.write_options())
            .map_err(Self::db_write_err)
    }

    fn delete_meta_value(&self, key: &[u8]) -> StorageResult<()> {
        let meta_cf = self
            .db
            .cf_handle(CF_META)
            .ok_or_else(|| Self::cf_handle_err(CF_META))?;

        self.db
            .delete_cf_opt(&meta_cf, key, &self.write_options())
            .map_err(Self::db_write_err)
    }

    #[cfg(test)]
    pub async fn append_entries_for_test<I>(&self, entries: I) -> StorageResult<()>
    where
        I: IntoIterator<Item = LogEntry>,
    {
        let logs_cf = self
            .db
            .cf_handle(CF_LOGS)
            .ok_or_else(|| Self::cf_handle_err(CF_LOGS))?;
        let mut batch = WriteBatch::default();
        for entry in entries {
            let key = Self::entry_key(entry.log_id.index);
            let encoded = Self::ser(PersistPayloadType::RocksDbLogEntry, &entry)?;
            batch.put_cf(&logs_cf, key, encoded);
        }

        self.db
            .write_opt(batch, &self.write_options())
            .map_err(Self::db_write_err)
    }

    fn in_end_bound<RB: RangeBounds<u64>>(range: &RB, idx: u64) -> bool {
        match range.end_bound() {
            Bound::Included(v) => idx <= *v,
            Bound::Excluded(v) => idx < *v,
            Bound::Unbounded => true,
        }
    }

    fn in_start_bound<RB: RangeBounds<u64>>(range: &RB, idx: u64) -> bool {
        match range.start_bound() {
            Bound::Included(v) => idx >= *v,
            Bound::Excluded(v) => idx > *v,
            Bound::Unbounded => true,
        }
    }
}

impl RaftLogReader<KTypeConfig> for RocksDbLogStorage {
    async fn try_get_log_entries<RB: RangeBounds<u64> + Clone + Debug + OptionalSend>(
        &mut self,
        range: RB,
    ) -> StorageResult<Vec<LogEntry>> {
        let range = (range.start_bound().cloned(), range.end_bound().cloned());
        self.run_io(true, move |this| {
            debug!("rocksdb::try_get_log_entries: range={:?}", range);

            let logs_cf = this
                .db
                .cf_handle(CF_LOGS)
                .ok_or_else(|| Self::cf_handle_err(CF_LOGS))?;

            let start_key = match range.start_bound() {
                Bound::Included(v) | Bound::Excluded(v) => Some(Self::entry_key(*v)),
                Bound::Unbounded => None,
            };
            let iter_mode = match start_key.as_ref() {
                Some(key) => IteratorMode::From(key, Direction::Forward),
                None => IteratorMode::Start,
            };

            let mut out = Vec::new();
            for item in this.db.iterator_cf(&logs_cf, iter_mode) {
                let (k, v) = item.map_err(Self::db_read_err)?;
                let idx = Self::decode_entry_key(k.as_ref())?;

                if !Self::in_start_bound(&range, idx) {
                    continue;
                }
                if !Self::in_end_bound(&range, idx) {
                    break;
                }

                let entry: LogEntry = Self::de(
                    PersistPayloadType::RocksDbLogEntry,
                    v.as_ref(),
                    "raft log entry",
                )?;
                if entry.get_membership().is_some() {
                    debug!(
                        "rocksdb::try_get_log_entries found membership entry: {:?}",
                        entry
                    );
                }
                out.push(entry);
            }

            Ok(out)
        })
        .await
    }
}

impl RaftLogStorage<KTypeConfig> for RocksDbLogStorage {
    type LogReader = Self;

    async fn get_log_state(&mut self) -> StorageResult<openraft::LogState<KTypeConfig>> {
        self.run_io(false, move |this| {
            let logs_cf = this
                .db
                .cf_handle(CF_LOGS)
                .ok_or_else(|| Self::cf_handle_err(CF_LOGS))?;

            let mut last_log_id = None;
            if let Some(item) = this.db.iterator_cf(&logs_cf, IteratorMode::End).next() {
                let (_k, v) = item.map_err(Self::db_read_err)?;
                let entry: LogEntry = Self::de(
                    PersistPayloadType::RocksDbLogEntry,
                    v.as_ref(),
                    "last raft log entry",
                )?;
                last_log_id = Some(entry.log_id);
            }

            let last_purged_log_id = match this.read_meta_value(META_LAST_PURGED)? {
                Some(v) => Some(Self::de::<LogId<KNodeId>>(
                    PersistPayloadType::RocksDbLastPurgedLogId,
                    &v,
                    "last purged log id",
                )?),
                None => None,
            };

            let last_log_id = match last_log_id {
                Some(id) => Some(id),
                None => last_purged_log_id,
            };

            Ok(openraft::LogState {
                last_log_id,
                last_purged_log_id,
            })
        })
        .await
    }

    async fn get_log_reader(&mut self) -> Self::LogReader {
        self.clone()
    }

    async fn save_vote(&mut self, vote: &Vote<KNodeId>) -> StorageResult<()> {
        let vote = *vote;
        self.run_io(false, move |this| {
            debug!("rocksdb::save_vote: {:?}", vote);
            let encoded = Self::ser(PersistPayloadType::RocksDbVote, &vote)?;
            this.write_meta_value(META_VOTE, &encoded).map_err(Box::new)
        })
        .await
    }

    async fn read_vote(&mut self) -> StorageResult<Option<Vote<KNodeId>>> {
        self.run_io(false, move |this| {
            let v = this.read_meta_value(META_VOTE)?;
            match v {
                Some(bytes) => Ok(Some(Self::de::<Vote<KNodeId>>(
                    PersistPayloadType::RocksDbVote,
                    &bytes,
                    "vote",
                )?)),
                None => Ok(None),
            }
        })
        .await
    }

    async fn save_committed(&mut self, committed: Option<LogId<KNodeId>>) -> StorageResult<()> {
        self.run_io(false, move |this| {
            let current = match this.read_meta_value(META_COMMITTED)? {
                Some(bytes) => Some(Self::de::<LogId<KNodeId>>(
                    PersistPayloadType::RocksDbCommittedLogId,
                    &bytes,
                    "committed log id",
                )?),
                None => None,
            };
            if current == committed {
                return Ok(());
            }

            if let (Some(cur), Some(new)) = (current, committed.clone()) {
                if new < cur {
                    warn!(
                        "rocksdb::save_committed ignore rollback: current={}, incoming={}",
                        cur, new
                    );
                    return Ok(());
                }
            }

            match committed {
                Some(log_id) => {
                    debug!("rocksdb::save_committed: {}", log_id);
                    let encoded = Self::ser(PersistPayloadType::RocksDbCommittedLogId, &log_id)?;
                    this.write_meta_value(META_COMMITTED, &encoded)
                        .map_err(Box::new)
                }
                None => {
                    debug!("rocksdb::save_committed clear committed");
                    this.delete_meta_value(META_COMMITTED).map_err(Box::new)
                }
            }
        })
        .await
    }

    async fn read_committed(&mut self) -> StorageResult<Option<LogId<KNodeId>>> {
        self.run_io(false, move |this| {
            let v = this.read_meta_value(META_COMMITTED)?;
            match v {
                Some(bytes) => Ok(Some(Self::de::<LogId<KNodeId>>(
                    PersistPayloadType::RocksDbCommittedLogId,
                    &bytes,
                    "committed log id",
                )?)),
                None => Ok(None),
            }
        })
        .await
    }

    async fn append<I>(
        &mut self,
        entries: I,
        callback: LogFlushed<KTypeConfig>,
    ) -> StorageResult<()>
    where
        I: IntoIterator<Item = LogEntry> + OptionalSend,
        I::IntoIter: OptionalSend,
    {
        let entries: Vec<_> = entries.into_iter().collect();
        self.run_io(false, move |this| {
            let logs_cf = this
                .db
                .cf_handle(CF_LOGS)
                .ok_or_else(|| Self::cf_handle_err(CF_LOGS))?;

            let mut batch = WriteBatch::default();
            for entry in entries {
                debug!("rocksdb::append raft log entry: {:?}", entry);
                let key = Self::entry_key(entry.log_id.index);
                let encoded = Self::ser(PersistPayloadType::RocksDbLogEntry, &entry)?;
                batch.put_cf(&logs_cf, key, encoded);
            }

            this.db
                .write_opt(batch, &this.write_options())
                .map_err(Self::db_write_err)?;
            callback.log_io_completed(Ok(()));
            Ok(())
        })
        .await
    }

    async fn truncate(&mut self, log_id: LogId<KNodeId>) -> StorageResult<()> {
        self.run_io(false, move |this| {
            info!("rocksdb::truncate raft logs from index {}", log_id.index);
            let logs_cf = this
                .db
                .cf_handle(CF_LOGS)
                .ok_or_else(|| Self::cf_handle_err(CF_LOGS))?;

            let start_key = Self::entry_key(log_id.index);
            let mut batch = WriteBatch::default();
            for item in this
                .db
                .iterator_cf(&logs_cf, IteratorMode::From(&start_key, Direction::Forward))
            {
                let (k, _) = item.map_err(Self::db_read_err)?;
                batch.delete_cf(&logs_cf, k.as_ref());
            }

            this.db
                .write_opt(batch, &this.write_options())
                .map_err(Self::db_write_err)?;
            Ok(())
        })
        .await
    }

    async fn purge(&mut self, log_id: LogId<KNodeId>) -> StorageResult<()> {
        if let Some(state_machine) = &self.state_machine {
            state_machine.wait_durable_state(log_id).await?;
        }
        self.run_io(false, move |this| {
            info!("rocksdb::purge raft logs up to index {}", log_id.index);
            let logs_cf = this
                .db
                .cf_handle(CF_LOGS)
                .ok_or_else(|| Self::cf_handle_err(CF_LOGS))?;

            let mut batch = WriteBatch::default();
            for item in this.db.iterator_cf(&logs_cf, IteratorMode::Start) {
                let (k, _) = item.map_err(Self::db_read_err)?;
                let idx = Self::decode_entry_key(k.as_ref())?;
                if idx > log_id.index {
                    break;
                }
                batch.delete_cf(&logs_cf, k.as_ref());
            }

            let encoded = Self::ser(PersistPayloadType::RocksDbLastPurgedLogId, &log_id)?;
            let meta_cf = this
                .db
                .cf_handle(CF_META)
                .ok_or_else(|| Self::cf_handle_err(CF_META))?;
            batch.put_cf(&meta_cf, META_LAST_PURGED, encoded);

            this.db
                .write_opt(batch, &this.write_options())
                .map_err(Self::db_write_err)?;

            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod blocking_tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn blocking_io_cancelled_raft_write_cannot_be_overtaken() {
        let root = std::env::temp_dir().join(format!("klog-raft-io-{}", uuid::Uuid::now_v7()));
        let store = RocksDbLogStorage::open(&root).unwrap();
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let first = tokio::spawn({
            let store = store.clone();
            async move {
                store
                    .run_io(false, move |store| {
                        let _ = entered.send(());
                        blocked.recv_timeout(Duration::from_secs(3)).unwrap();
                        let value = SelfVote::new(1, 1);
                        let bytes =
                            RocksDbLogStorage::ser(PersistPayloadType::RocksDbVote, &value)?;
                        store.write_meta_value(META_VOTE, &bytes).map_err(Box::new)
                    })
                    .await
            }
        });
        started.await.unwrap();
        first.abort();
        let _ = first.await;
        let mut second = tokio::spawn({
            let mut store = store.clone();
            async move { store.save_vote(&SelfVote::new(2, 1)).await }
        });
        let premature = tokio::time::timeout(Duration::from_millis(30), &mut second)
            .await
            .is_ok();
        let _ = release.send(());
        if !premature {
            second.await.unwrap().unwrap();
        }
        let mut reader = store.clone();
        assert_eq!(reader.read_vote().await.unwrap(), Some(SelfVote::new(2, 1)));
        assert!(!premature);
        drop(reader);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    type SelfVote = Vote<KNodeId>;
}
