use super::common::{sample_membership, unique_test_path};
use crate::logs::RocksDbLogStorage;
use crate::state_machine::{KLogStateMachine, SnapshotManager};
use crate::state_store::*;
use crate::{KLogEntry, KLogMetaEntry, KLogRequest, KLogResponse, KResult, KTypeConfig};
use openraft::RaftLogReader;
use openraft::storage::{RaftLogStorage, RaftStateMachine};
use openraft::{CommittedLeaderId, Entry, EntryPayload, LogId, RaftSnapshotBuilder};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

fn entry(index: u64, payload: EntryPayload<KTypeConfig>) -> Entry<KTypeConfig> {
    Entry {
        log_id: LogId::new(CommittedLeaderId::new(1, 1), index),
        payload,
    }
}

fn put(index: u64, value: &str, expected_revision: Option<u64>) -> Entry<KTypeConfig> {
    entry(
        index,
        EntryPayload::Normal(KLogRequest::PutMeta {
            item: KLogMetaEntry {
                key: "key".into(),
                value: value.into(),
                updated_at: 1,
                updated_by: 1,
                revision: 0,
            },
            expected_revision,
        }),
    )
}

fn append(index: u64, id: u64, request_id: &str, accepted_at_ms: u64) -> Entry<KTypeConfig> {
    let item = KLogEntry {
        id,
        timestamp: u64::MAX,
        node_id: 1,
        request_id: Some(request_id.into()),
        level: Default::default(),
        source: None,
        attrs: Default::default(),
        message: "message".into(),
    };
    entry(
        index,
        EntryPayload::Normal(KLogRequest::AppendLog {
            idempotency: super::common::append_context(&item),
            item,
            accepted_at_ms,
        }),
    )
}

async fn machine(
    store: Box<dyn KLogStateStore>,
    directory: &Path,
) -> anyhow::Result<(KLogStateMachine, Arc<KLogStateStoreManager>)> {
    let manager = Arc::new(KLogStateStoreManager::new(Arc::new(store)).await?);
    let state_machine = KLogStateMachine::new(
        manager.clone(),
        Arc::new(SnapshotManager::new(directory.to_path_buf())),
    )
    .await?;
    Ok((state_machine, manager))
}

fn rocks(path: &Path, mode: RocksDbSnapshotMode) -> anyhow::Result<RocksDbStateStore> {
    RocksDbStateStore::open_with_mode(path, mode).map_err(anyhow::Error::msg)
}

#[tokio::test]
async fn failed_meta_batch_keeps_previous_state_and_restart_applies_once() -> anyhow::Result<()> {
    let root = unique_test_path("atomic_meta");
    let path = root.join("db");
    {
        let store = rocks(&path, RocksDbSnapshotMode::Enumerate)?;
        let (mut sm, manager) = machine(Box::new(store.clone()), &root).await?;
        sm.apply([
            entry(1, EntryPayload::Membership(sample_membership(1))),
            put(2, "before", None),
        ])
        .await?;
        store.fail_next_state_write();
        assert!(sm.apply([put(3, "after", None)]).await.is_err());
        assert_eq!(sm.applied_state().await?.0.unwrap().index, 2);
        let value = manager.get_meta_entry("key").await?.unwrap();
        assert_eq!((value.value.as_str(), value.revision), ("before", 1));
    }
    {
        let (mut sm, manager) = machine(
            Box::new(rocks(&path, RocksDbSnapshotMode::Enumerate)?),
            &root,
        )
        .await?;
        assert_eq!(sm.applied_state().await?.0.unwrap().index, 2);
        let reply = sm.apply([put(3, "after", Some(1))]).await?;
        assert!(matches!(
            reply[0],
            KLogResponse::MetaPutOk { revision: 2, .. }
        ));
        let reply = sm.apply([put(4, "conflict", Some(1))]).await?;
        assert!(matches!(reply[0], KLogResponse::MetaConflict { .. }));
        assert_eq!(sm.applied_state().await?.0.unwrap().index, 4);
        assert_eq!(manager.get_meta_entry("key").await?.unwrap().revision, 2);
    }
    {
        let (mut sm, manager) = machine(
            Box::new(rocks(&path, RocksDbSnapshotMode::Enumerate)?),
            &root,
        )
        .await?;
        assert_eq!(sm.applied_state().await?.0.unwrap().index, 4);
        assert_eq!(manager.get_meta_entry("key").await?.unwrap().revision, 2);
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn failed_append_commits_neither_log_dedup_nor_applied_position() -> anyhow::Result<()> {
    let root = unique_test_path("atomic_append");
    let path = root.join("db");
    {
        let store = rocks(&path, RocksDbSnapshotMode::Enumerate)?;
        let (mut sm, manager) = machine(Box::new(store.clone()), &root).await?;
        sm.apply([entry(1, EntryPayload::Blank)]).await?;
        store.fail_next_state_write();
        assert!(sm.apply([append(2, 1, "request", 100)]).await.is_err());
        assert!(
            manager
                .query_entries(KLogQuery::default())
                .await?
                .is_empty()
        );
        assert_eq!(
            store
                .lookup_recent_request_id(&serde_json::to_string(&("test-origin", "request"))?, 100)
                .await?
                .map(|record| record.log_id),
            None
        );
        assert_eq!(store.load_next_log_id().await?, Some(1));
        assert_eq!(sm.applied_state().await?.0.unwrap().index, 1);
    }
    {
        let store = rocks(&path, RocksDbSnapshotMode::Enumerate)?;
        let (mut sm, manager) = machine(Box::new(store.clone()), &root).await?;
        assert_eq!(manager.peek_next_log_id(), 1);
        sm.apply([append(2, 1, "request", 100)]).await?;
        assert_eq!(
            store
                .lookup_recent_request_id(&serde_json::to_string(&("test-origin", "request"))?, 100)
                .await?
                .map(|record| record.log_id),
            Some(1)
        );
        assert_eq!(store.load_next_log_id().await?, Some(2));
        assert_eq!(sm.applied_state().await?.0.unwrap().index, 2);
        assert_eq!(manager.query_entries(KLogQuery::default()).await?.len(), 1);
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn failed_delete_and_dedup_read_do_not_advance_state() -> anyhow::Result<()> {
    let root = unique_test_path("atomic_delete_read");
    let store = rocks(&root.join("db"), RocksDbSnapshotMode::Enumerate)?;
    let (mut sm, manager) = machine(Box::new(store.clone()), &root).await?;
    sm.apply([put(1, "retained", None)]).await?;
    store.fail_next_state_write();
    assert!(
        sm.apply([entry(
            2,
            EntryPayload::Normal(KLogRequest::DeleteMeta {
                key: "key".into(),
                expected_revision: None
            })
        )])
        .await
        .is_err()
    );
    assert_eq!(
        manager.get_meta_entry("key").await?.unwrap().value,
        "retained"
    );
    store.fail_next_dedup_read();
    assert!(sm.apply([append(2, 1, "request", 100)]).await.is_err());
    assert_eq!(sm.applied_state().await?.0.unwrap().index, 1);
    assert!(
        manager
            .query_entries(KLogQuery::default())
            .await?
            .is_empty()
    );
    drop(sm);
    drop(manager);
    drop(store);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn dedup_replay_uses_replicated_clock_and_reads_never_expire_state() -> anyhow::Result<()> {
    let root = unique_test_path("deterministic_dedup");
    let path = root.join("db");
    let initial = append(1, 1, "request", 100);
    {
        let store = rocks(&path, RocksDbSnapshotMode::Enumerate)?;
        let (mut sm, _) = machine(Box::new(store.clone()), &root).await?;
        sm.apply([initial.clone()]).await?;
        assert_eq!(
            store
                .lookup_recent_request_id(
                    &serde_json::to_string(&("test-origin", "request"))?,
                    u64::MAX
                )
                .await?
                .map(|record| record.log_id),
            None
        );
        assert_eq!(
            store
                .lookup_recent_request_id(&serde_json::to_string(&("test-origin", "request"))?, 100)
                .await?
                .map(|record| record.log_id),
            Some(1)
        );
    }
    let store = rocks(&path, RocksDbSnapshotMode::Enumerate)?;
    let (mut source, manager) = machine(Box::new(store.clone()), &root).await?;
    let expired_at = 100 + REQUEST_DEDUP_WINDOW_MS + 1;
    let tail = vec![
        append(2, 2, "request", expired_at),
        append(3, 3, "request", 0),
        append(4, 4, "request", expired_at + 1),
    ];
    let source_reply = source.apply(tail.clone()).await?;
    let replica_root = root.join("replica");
    let (mut replica, replica_manager) =
        machine(Box::new(MemoryStateStore::new()), &replica_root).await?;
    replica.apply([initial]).await?;
    let replica_reply = replica.apply(tail).await?;
    for reply in source_reply.iter().chain(replica_reply.iter()) {
        assert!(matches!(reply, KLogResponse::AppendOk { id: 2 }));
    }
    assert_eq!(
        manager.query_entries(KLogQuery::default()).await?,
        replica_manager.query_entries(KLogQuery::default()).await?
    );
    assert_eq!(
        manager.load_state_machine_meta().await?,
        replica_manager.load_state_machine_meta().await?
    );
    assert_eq!(manager.query_entries(KLogQuery::default()).await?.len(), 2);
    drop(source);
    drop(manager);
    drop(store);
    drop(replica);
    drop(replica_manager);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn every_snapshot_strategy_preserves_meta_clock_and_dedup() -> anyhow::Result<()> {
    for mode in [
        RocksDbSnapshotMode::Enumerate,
        RocksDbSnapshotMode::Checkpoint,
        RocksDbSnapshotMode::BackupEngine,
    ] {
        let root = unique_test_path("snapshot_dedup");
        let (mut source, source_manager) = machine(
            Box::new(rocks(&root.join("source_db"), mode)?),
            &root.join("source"),
        )
        .await?;
        source
            .apply([
                entry(1, EntryPayload::Membership(sample_membership(1))),
                append(2, 1, "request", 100),
                put(3, "v1", None),
            ])
            .await?;
        let snapshot = source.build_snapshot().await?;
        source
            .apply([put(4, "v2", Some(1)), append(5, 2, "request", 101)])
            .await?;
        let target_path = root.join("target_db");
        {
            let (mut target, target_manager) = machine(
                Box::new(rocks(&target_path, RocksDbSnapshotMode::BackupEngine)?),
                &root.join("target"),
            )
            .await?;
            target
                .install_snapshot(&snapshot.meta, snapshot.snapshot)
                .await?;
            assert_eq!(target.applied_state().await?.0.unwrap().index, 3);
            let reply = target
                .apply([put(4, "v2", Some(1)), append(5, 2, "request", 101)])
                .await?;
            assert!(matches!(
                reply[0],
                KLogResponse::MetaPutOk { revision: 2, .. }
            ));
            assert!(matches!(reply[1], KLogResponse::AppendOk { id: 1 }));
            assert_eq!(
                source_manager.query_entries(KLogQuery::default()).await?,
                target_manager.query_entries(KLogQuery::default()).await?
            );
            assert_eq!(
                source_manager.load_state_machine_meta().await?,
                target_manager.load_state_machine_meta().await?
            );
        }
        {
            let (mut target, target_manager) =
                machine(Box::new(rocks(&target_path, mode)?), &root.join("target")).await?;
            assert_eq!(target.applied_state().await?.0.unwrap().index, 5);
            let reply = target.apply([append(6, 3, "request", 102)]).await?;
            assert!(matches!(reply[0], KLogResponse::AppendOk { id: 1 }));
            assert_eq!(
                target_manager
                    .get_meta_entry("key")
                    .await?
                    .unwrap()
                    .revision,
                2
            );
        }
        drop(source);
        drop(source_manager);
        std::fs::remove_dir_all(root)?;
    }
    Ok(())
}

struct GatedStore {
    inner: MemoryStateStore,
    commit_gate: Option<(Arc<Notify>, Arc<Notify>)>,
    install_gate: Option<(Arc<Notify>, Arc<Notify>)>,
    snapshot_delay: Duration,
    entered: Arc<Notify>,
    resume: Arc<Notify>,
}

#[async_trait::async_trait]
impl KLogStateStore for GatedStore {
    async fn expired_requests(&self, clock_ms: u64, limit: usize) -> KResult<Vec<String>> {
        self.inner.expired_requests(clock_ms, limit).await
    }
    async fn commit_apply(&self, u: KLogStateUpdate) -> KResult<()> {
        if let Some((entered, resume)) = &self.commit_gate {
            entered.notify_one();
            resume.notified().await;
        }
        self.inner.commit_apply(u).await
    }
    async fn append(&self, v: Vec<KLogEntry>) -> KResult<()> {
        self.inner.append(v).await
    }
    async fn query(&self, v: KLogQuery, budget: &mut KLogQueryBudget) -> KResult<Vec<KLogEntry>> {
        self.inner.query(v, budget).await
    }
    async fn get_meta(
        &self,
        k: &str,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Option<KLogMetaEntry>> {
        self.inner.get_meta(k, budget).await
    }
    async fn list_meta(
        &self,
        p: Option<&str>,
        after: Option<&str>,
        n: usize,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Vec<KLogMetaEntry>> {
        self.inner.list_meta(p, after, n, budget).await
    }
    async fn build_snapshot(&self) -> KResult<KLogStateSnapshot> {
        self.entered.notify_one();
        std::thread::sleep(self.snapshot_delay);
        self.resume.notified().await;
        self.inner.build_snapshot().await
    }
    async fn install_snapshot(
        &self,
        v: KLogStateSnapshot,
        e: Option<KLogStateMachineMeta>,
    ) -> KResult<()> {
        if let Some((entered, resume)) = &self.install_gate {
            entered.notify_one();
            resume.notified().await;
        }
        self.inner.install_snapshot(v, e).await
    }
    async fn load_next_log_id(&self) -> KResult<Option<u64>> {
        self.inner.load_next_log_id().await
    }
    async fn save_next_log_id(&self, v: u64) -> KResult<()> {
        self.inner.save_next_log_id(v).await
    }
    async fn load_state_machine_meta(&self) -> KResult<Option<KLogStateMachineMeta>> {
        self.inner.load_state_machine_meta().await
    }
    async fn save_state_machine_meta(&self, v: KLogStateMachineMeta) -> KResult<()> {
        self.inner.save_state_machine_meta(v).await
    }
    async fn lookup_recent_request_id(&self, k: &str, n: u64) -> KResult<Option<KLogRequestDedup>> {
        self.inner.lookup_recent_request_id(k, n).await
    }
}

#[tokio::test]
async fn snapshot_and_concurrent_apply_share_one_state_boundary() -> anyhow::Result<()> {
    let root = unique_test_path("snapshot_apply_boundary");
    let entered = Arc::new(Notify::new());
    let resume = Arc::new(Notify::new());
    let (mut sm, manager) = machine(
        Box::new(GatedStore {
            inner: MemoryStateStore::new(),
            commit_gate: None,
            install_gate: None,
            snapshot_delay: Duration::ZERO,
            entered: entered.clone(),
            resume: resume.clone(),
        }),
        &root,
    )
    .await?;
    sm.apply([put(1, "v1", None)]).await?;
    let mut builder = sm.get_snapshot_builder().await;
    let build = tokio::spawn(async move { builder.build_snapshot().await });
    entered.notified().await;
    let mut apply = tokio::spawn(async move { sm.apply([put(2, "v2", Some(1))]).await });
    assert!(
        tokio::time::timeout(Duration::from_millis(30), &mut apply)
            .await
            .is_err()
    );
    resume.notify_one();
    let snapshot = build.await??;
    apply.await??;
    assert_eq!(snapshot.meta.last_log_id.unwrap().index, 1);
    let (mut target, target_manager) =
        machine(Box::new(MemoryStateStore::new()), &root.join("target")).await?;
    target
        .install_snapshot(&snapshot.meta, snapshot.snapshot)
        .await?;
    assert_eq!(
        target_manager.get_meta_entry("key").await?.unwrap().value,
        "v1"
    );
    target.apply([put(2, "v2", Some(1))]).await?;
    assert_eq!(
        target_manager.get_meta_entry("key").await?,
        manager.get_meta_entry("key").await?
    );
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn failed_snapshot_install_keeps_old_data_and_current_snapshot() -> anyhow::Result<()> {
    let root = unique_test_path("failed_snapshot_install");
    let (mut source, _) = machine(Box::new(MemoryStateStore::new()), &root.join("source")).await?;
    source
        .apply([put(1, "source", None), put(2, "newer", Some(1))])
        .await?;
    let snapshot = source.build_snapshot().await?;
    let path = root.join("target_db");
    {
        let store = rocks(&path, RocksDbSnapshotMode::Enumerate)?;
        let (mut target, manager) = machine(Box::new(store.clone()), &root.join("target")).await?;
        target.apply([put(1, "target", None)]).await?;
        target.build_snapshot().await?;
        let mut logs = RocksDbLogStorage::open(root.join("raft"))
            .map_err(anyhow::Error::msg)?
            .with_state_machine(target.clone());
        logs.append_entries_for_test([put(1, "target", None), put(2, "pending", Some(1))])
            .await?;
        logs.purge(entry(1, EntryPayload::Blank).log_id).await?;
        let mut purger = logs.clone();
        let mut pending =
            tokio::spawn(async move { purger.purge(entry(2, EntryPayload::Blank).log_id).await });
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut pending)
                .await
                .is_err()
        );
        store.fail_next_state_write();
        assert!(
            target
                .install_snapshot(
                    &snapshot.meta,
                    Box::new(snapshot.snapshot.try_clone().await?)
                )
                .await
                .is_err()
        );
        assert!(
            tokio::time::timeout(Duration::from_secs(2), pending)
                .await??
                .is_err()
        );
        assert_eq!(
            logs.get_log_state()
                .await?
                .last_purged_log_id
                .unwrap()
                .index,
            1
        );
        assert_eq!(logs.try_get_log_entries(2..3).await?.len(), 1);
        assert_eq!(target.applied_state().await?.0.unwrap().index, 1);
        assert_eq!(
            manager.get_meta_entry("key").await?.unwrap().value,
            "target"
        );
        assert_eq!(
            target
                .get_current_snapshot()
                .await?
                .unwrap()
                .meta
                .last_log_id
                .unwrap()
                .index,
            1
        );
    }
    {
        let (mut target, manager) = machine(
            Box::new(rocks(&path, RocksDbSnapshotMode::Enumerate)?),
            &root.join("target"),
        )
        .await?;
        assert_eq!(
            target
                .get_current_snapshot()
                .await?
                .unwrap()
                .meta
                .last_log_id
                .unwrap()
                .index,
            1
        );
        assert_eq!(
            manager.get_meta_entry("key").await?.unwrap().value,
            "target"
        );
        let mut logs = RocksDbLogStorage::open(root.join("raft"))
            .map_err(anyhow::Error::msg)?
            .with_state_machine(target.clone());
        let initial = openraft::storage::StorageHelper::new(&mut logs, &mut target)
            .get_initial_state()
            .await?;
        assert_eq!(initial.snapshot_meta.last_log_id.unwrap().index, 1);
        assert_eq!(
            logs.get_log_state()
                .await?
                .last_purged_log_id
                .unwrap()
                .index,
            1
        );
        let mut purger = logs.clone();
        let mut pending =
            tokio::spawn(async move { purger.purge(entry(2, EntryPayload::Blank).log_id).await });
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut pending)
                .await
                .is_err()
        );
        target
            .install_snapshot(&snapshot.meta, snapshot.snapshot)
            .await?;
        tokio::time::timeout(Duration::from_secs(2), pending).await???;
        assert_eq!(
            logs.get_log_state()
                .await?
                .last_purged_log_id
                .unwrap()
                .index,
            2
        );
        assert!(logs.try_get_log_entries(0..10).await?.is_empty());
        assert_eq!(target.applied_state().await?.0.unwrap().index, 2);
        assert_eq!(manager.get_meta_entry("key").await?.unwrap().revision, 2);
    }
    drop(source);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn mismatched_snapshot_metadata_is_rejected_without_state_changes() -> anyhow::Result<()> {
    let root = unique_test_path("mismatched_snapshot");
    let (mut source, _) = machine(Box::new(MemoryStateStore::new()), &root.join("source")).await?;
    source.apply([put(1, "source", None)]).await?;
    let snapshot = source.build_snapshot().await?;
    let (mut target, manager) =
        machine(Box::new(MemoryStateStore::new()), &root.join("target")).await?;
    let mut wrong = snapshot.meta.clone();
    wrong.last_log_id = Some(entry(2, EntryPayload::Blank).log_id);
    assert!(
        target
            .install_snapshot(&wrong, snapshot.snapshot)
            .await
            .is_err()
    );
    assert!(target.applied_state().await?.0.is_none());
    assert!(manager.get_meta_entry("key").await?.is_none());
    assert!(target.get_current_snapshot().await?.is_none());
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn rocksdb_rejects_missing_and_unknown_schema_without_clearing_data() -> anyhow::Result<()> {
    for version in [None, Some(1_u64), Some(2_u64), Some(3_u64), Some(5_u64)] {
        let root = unique_test_path("schema_rejection");
        drop(rocks(&root, RocksDbSnapshotMode::Enumerate)?);
        let pointer = std::fs::read_to_string(root.join("CURRENT_STATE"))?;
        let generation = root
            .join("generations")
            .join(pointer.split_once('\n').unwrap().1);
        {
            let db = rocksdb::DB::open_cf(
                &rocksdb::Options::default(),
                &generation,
                ["logs", "meta", "idx_level", "idx_source"],
            )?;
            let cf = db.cf_handle("meta").unwrap();
            db.put_cf(&cf, b"d:preserve", b"sentinel")?;
            if let Some(v) = version {
                db.put_cf(&cf, b"m:schema_version", v.to_be_bytes())?;
            } else {
                db.delete_cf(&cf, b"m:schema_version")?;
            }
        }
        assert!(rocks(&root, RocksDbSnapshotMode::Enumerate).is_err());
        {
            let db = rocksdb::DB::open_cf(
                &rocksdb::Options::default(),
                &generation,
                ["logs", "meta", "idx_level", "idx_source"],
            )?;
            assert_eq!(
                db.get_cf(&db.cf_handle("meta").unwrap(), b"d:preserve")?,
                Some(b"sentinel".to_vec())
            );
        }
        std::fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[tokio::test]
async fn committed_write_error_recovers_data_and_applied_position_together() -> anyhow::Result<()> {
    let root = unique_test_path("committed_apply_error");
    let path = root.join("db");
    {
        let store = rocks(&path, RocksDbSnapshotMode::Enumerate)?;
        let (mut sm, _) = machine(Box::new(store.clone()), &root).await?;
        sm.apply([put(1, "first", None)]).await?;
        store.fail_after_state_write();
        assert!(
            sm.apply([put(2, "committed", None), put(3, "unapplied", None)])
                .await
                .is_err()
        );
    }
    {
        let (mut sm, manager) = machine(
            Box::new(rocks(&path, RocksDbSnapshotMode::Enumerate)?),
            &root,
        )
        .await?;
        assert_eq!(sm.applied_state().await?.0.unwrap().index, 2);
        let value = manager.get_meta_entry("key").await?.unwrap();
        assert_eq!((value.value.as_str(), value.revision), ("committed", 2));
        sm.apply([put(3, "continued", Some(2))]).await?;
        assert_eq!(manager.get_meta_entry("key").await?.unwrap().revision, 3);
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn snapshot_commit_before_publication_recovers_a_current_snapshot() -> anyhow::Result<()> {
    for with_old_snapshot in [false, true] {
        let root = unique_test_path("snapshot_publication_recovery");
        let (mut source, _) =
            machine(Box::new(MemoryStateStore::new()), &root.join("source")).await?;
        source
            .apply([put(1, "old", None), put(2, "installed", Some(1))])
            .await?;
        let snapshot = source.build_snapshot().await?;
        let path = root.join("target_db");
        {
            let store = rocks(&path, RocksDbSnapshotMode::Enumerate)?;
            let (mut target, _) = machine(Box::new(store.clone()), &root.join("target")).await?;
            if with_old_snapshot {
                target.apply([put(1, "old", None)]).await?;
                target.build_snapshot().await?;
            }
            store.fail_after_state_write();
            assert!(
                target
                    .install_snapshot(&snapshot.meta, snapshot.snapshot)
                    .await
                    .is_err()
            );
        }
        {
            let (mut target, manager) = machine(
                Box::new(rocks(&path, RocksDbSnapshotMode::Enumerate)?),
                &root.join("target"),
            )
            .await?;
            assert_eq!(target.applied_state().await?.0.unwrap().index, 2);
            assert_eq!(
                manager.get_meta_entry("key").await?.unwrap().value,
                "installed"
            );
            let recovered = target.get_current_snapshot().await?.unwrap();
            assert_eq!(recovered.meta.last_log_id.unwrap().index, 2);
            let (mut replica, replica_manager) =
                machine(Box::new(MemoryStateStore::new()), &root.join("replica")).await?;
            replica
                .install_snapshot(&recovered.meta, recovered.snapshot)
                .await?;
            assert_eq!(
                replica_manager
                    .get_meta_entry("key")
                    .await?
                    .unwrap()
                    .revision,
                2
            );
        }
        drop(source);
        std::fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[tokio::test]
async fn invalid_snapshot_state_never_replaces_a_current_snapshot() -> anyhow::Result<()> {
    use crate::state_machine::KSnapshotData;

    let root = unique_test_path("invalid_snapshot_state");
    let (mut target, manager) =
        machine(Box::new(MemoryStateStore::new()), &root.join("target")).await?;
    target.apply([put(1, "preserved", None)]).await?;
    let valid = target.build_snapshot().await?;
    let outer = SnapshotManager::new(root.join("source"));
    let incoming = KSnapshotData::new(valid.meta.clone(), vec![0, 1, 2]);
    let incoming_path = outer.save_snapshot_to_file(incoming).await?;
    let stream = tokio::fs::File::open(incoming_path).await?;
    assert!(
        target
            .install_snapshot(
                &valid.meta,
                Box::new(crate::snapshot_io::SnapshotFile::untracked(stream))
            )
            .await
            .is_err()
    );
    assert_eq!(
        manager.get_meta_entry("key").await?.unwrap().value,
        "preserved"
    );
    let current = target.get_current_snapshot().await?.unwrap();
    assert_eq!(current.meta, valid.meta);
    let (mut replica, replica_manager) =
        machine(Box::new(MemoryStateStore::new()), &root.join("replica")).await?;
    replica
        .install_snapshot(&current.meta, current.snapshot)
        .await?;
    assert_eq!(
        replica_manager.get_meta_entry("key").await?.unwrap().value,
        "preserved"
    );
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn blocking_io_cancelled_apply_keeps_transaction_lock_until_commit() -> anyhow::Result<()> {
    let entered = Arc::new(Notify::new());
    let resume = Arc::new(Notify::new());
    let manager = Arc::new(
        KLogStateStoreManager::new(Arc::new(Box::new(GatedStore {
            inner: MemoryStateStore::new(),
            commit_gate: Some((entered.clone(), resume.clone())),
            install_gate: None,
            snapshot_delay: Duration::ZERO,
            entered: Arc::new(Notify::new()),
            resume: Arc::new(Notify::new()),
        })))
        .await?,
    );
    let first = tokio::spawn({
        let manager = manager.clone();
        async move { manager.apply_entry(put(1, "first", None)).await }
    });
    tokio::time::timeout(Duration::from_secs(2), entered.notified()).await?;
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    let second = tokio::spawn({
        let manager = manager.clone();
        async move { manager.apply_entry(put(2, "second", Some(1))).await }
    });
    let premature = tokio::time::timeout(Duration::from_millis(30), entered.notified())
        .await
        .is_ok();
    resume.notify_one();
    if !premature {
        tokio::time::timeout(Duration::from_secs(2), entered.notified()).await?;
    }
    let committed = manager.get_meta_entry("key").await?;
    resume.notify_one();
    let response = tokio::time::timeout(Duration::from_secs(2), second).await???;
    assert!(!premature);
    assert_eq!(committed.unwrap().value, "first");
    assert!(matches!(
        response,
        KLogResponse::MetaPutOk { revision: 2, .. }
    ));
    assert_eq!(
        manager
            .load_state_machine_meta()
            .await?
            .unwrap()
            .last_applied_log_id
            .unwrap()
            .index,
        2
    );
    Ok(())
}

#[tokio::test]
async fn blocking_io_cancelled_snapshot_keeps_publication_serial_and_runtime_responsive()
-> anyhow::Result<()> {
    let root = unique_test_path("cancelled_snapshot");
    let entered = Arc::new(Notify::new());
    let resume = Arc::new(Notify::new());
    let (mut sm, manager) = machine(
        Box::new(GatedStore {
            inner: MemoryStateStore::new(),
            commit_gate: None,
            install_gate: None,
            snapshot_delay: Duration::from_millis(250),
            entered: entered.clone(),
            resume: resume.clone(),
        }),
        &root,
    )
    .await?;
    sm.apply([put(1, "stable", None)]).await?;
    let mut builder = sm.get_snapshot_builder().await;
    let started = std::time::Instant::now();
    let build = tokio::spawn(async move { builder.build_snapshot().await });
    tokio::time::timeout(Duration::from_secs(2), entered.notified()).await?;
    tokio::time::sleep(Duration::from_millis(10)).await;
    let timer_delay = started.elapsed();
    build.abort();
    assert!(build.await.unwrap_err().is_cancelled());
    let mut current = tokio::spawn(async move { sm.get_current_snapshot().await });
    let prematurely_done = tokio::time::timeout(Duration::from_millis(30), &mut current)
        .await
        .is_ok();
    resume.notify_one();
    let snapshot = tokio::time::timeout(Duration::from_secs(3), current)
        .await???
        .unwrap();
    assert!(!prematurely_done);
    assert!(
        timer_delay < Duration::from_millis(200),
        "executor blocked for {timer_delay:?}"
    );
    assert_eq!(snapshot.meta.last_log_id.unwrap().index, 1);
    let (mut target, target_manager) =
        machine(Box::new(MemoryStateStore::new()), &root.join("target")).await?;
    target
        .install_snapshot(&snapshot.meta, snapshot.snapshot)
        .await?;
    assert_eq!(
        target_manager.get_meta_entry("key").await?.unwrap().value,
        "stable"
    );
    assert_eq!(
        manager
            .load_state_machine_meta()
            .await?
            .unwrap()
            .last_applied_log_id
            .unwrap()
            .index,
        1
    );
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn blocking_io_cancelled_install_cannot_overwrite_a_later_apply() -> anyhow::Result<()> {
    let root = unique_test_path("cancelled_install");
    let (mut source, _) = machine(Box::new(MemoryStateStore::new()), &root.join("source")).await?;
    source.apply([put(1, "snapshot", None)]).await?;
    let snapshot = source.build_snapshot().await?;
    let entered = Arc::new(Notify::new());
    let resume = Arc::new(Notify::new());
    let (mut target, manager) = machine(
        Box::new(GatedStore {
            inner: MemoryStateStore::new(),
            commit_gate: None,
            install_gate: Some((entered.clone(), resume.clone())),
            snapshot_delay: Duration::ZERO,
            entered: Arc::new(Notify::new()),
            resume: Arc::new(Notify::new()),
        }),
        &root.join("target"),
    )
    .await?;
    let mut logs = RocksDbLogStorage::open(root.join("raft"))
        .map_err(anyhow::Error::msg)?
        .with_state_machine(target.clone());
    let mut purger = logs.clone();
    let mut purge =
        tokio::spawn(async move { purger.purge(entry(1, EntryPayload::Blank).log_id).await });
    let mut installer = target.clone();
    let install = tokio::spawn(async move {
        installer
            .install_snapshot(&snapshot.meta, snapshot.snapshot)
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), entered.notified()).await?;
    install.abort();
    assert!(install.await.unwrap_err().is_cancelled());
    let mut apply = tokio::spawn(async move { target.apply([put(2, "later", Some(1))]).await });
    let premature = tokio::time::timeout(Duration::from_millis(30), &mut apply)
        .await
        .is_ok();
    assert!(
        tokio::time::timeout(Duration::from_millis(30), &mut purge)
            .await
            .is_err()
    );
    resume.notify_one();
    tokio::time::timeout(Duration::from_secs(2), purge).await???;
    assert_eq!(
        logs.get_log_state()
            .await?
            .last_purged_log_id
            .unwrap()
            .index,
        1
    );
    if !premature {
        let response = tokio::time::timeout(Duration::from_secs(2), apply).await???;
        assert!(matches!(
            response[0],
            KLogResponse::MetaPutOk { revision: 2, .. }
        ));
    }
    assert!(!premature);
    assert_eq!(manager.get_meta_entry("key").await?.unwrap().value, "later");
    assert_eq!(
        manager
            .load_state_machine_meta()
            .await?
            .unwrap()
            .last_applied_log_id
            .unwrap()
            .index,
        2
    );
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn restart_purges_only_after_loading_durable_installed_state() -> anyhow::Result<()> {
    let root = unique_test_path("restart_installed_purge");
    let path = root.join("db");
    {
        let (mut target, _) = machine(
            Box::new(rocks(&path, RocksDbSnapshotMode::Enumerate)?),
            &root,
        )
        .await?;
        target.apply([put(1, "installed", None)]).await?;
    }
    {
        let (mut target, _) = machine(
            Box::new(rocks(&path, RocksDbSnapshotMode::Enumerate)?),
            &root,
        )
        .await?;
        let mut logs = RocksDbLogStorage::open(root.join("raft"))
            .map_err(anyhow::Error::msg)?
            .with_state_machine(target.clone());
        let initial = tokio::time::timeout(
            Duration::from_secs(5),
            openraft::storage::StorageHelper::new(&mut logs, &mut target).get_initial_state(),
        )
        .await??;
        assert_eq!(initial.snapshot_meta.last_log_id.unwrap().index, 1);
        assert_eq!(
            logs.get_log_state()
                .await?
                .last_purged_log_id
                .unwrap()
                .index,
            1
        );
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn snapshot_reuse_survives_new_writes_and_replays_tail_without_rebuilding()
-> anyhow::Result<()> {
    let root = unique_test_path("snapshot_reuse");
    let (mut source, _) = machine(Box::new(MemoryStateStore::new()), &root.join("source")).await?;
    source.apply([put(1, "value-1", None)]).await?;
    let published = source.build_snapshot().await?.meta;
    for index in 2..=17 {
        source
            .apply([put(index, &format!("value-{index}"), Some(index - 1))])
            .await?;
        let current = source.get_current_snapshot().await?.unwrap();
        assert_eq!(current.meta, published);
    }
    let mut reads = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let mut copy = source.clone();
        reads.spawn(async move { copy.get_current_snapshot().await });
    }
    while let Some(read) = reads.join_next().await {
        assert_eq!(read??.unwrap().meta, published);
    }
    let current = source.get_current_snapshot().await?.unwrap();
    let (mut target, manager) =
        machine(Box::new(MemoryStateStore::new()), &root.join("target")).await?;
    target
        .install_snapshot(&current.meta, current.snapshot)
        .await?;
    for index in 2..=17 {
        target
            .apply([put(index, &format!("value-{index}"), Some(index - 1))])
            .await?;
    }
    assert_eq!(manager.get_meta_entry("key").await?.unwrap().revision, 17);
    assert_eq!(
        manager.get_meta_entry("key").await?.unwrap().value,
        "value-17"
    );
    let refreshed = source.build_snapshot().await?.meta;
    assert_ne!(refreshed.snapshot_id, published.snapshot_id);
    source.apply([put(18, "value-18", Some(17))]).await?;
    assert_eq!(
        source.get_current_snapshot().await?.unwrap().meta,
        refreshed
    );
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn snapshot_reuse_rebuilds_to_restart_watermark_once_then_reuses() -> anyhow::Result<()> {
    let root = unique_test_path("snapshot_reuse_restart");
    let database = root.join("db");
    let old;
    {
        let (mut source, _) = machine(
            Box::new(rocks(&database, RocksDbSnapshotMode::BackupEngine)?),
            &root.join("snapshots"),
        )
        .await?;
        source.apply([put(1, "before", None)]).await?;
        old = source.build_snapshot().await?.meta;
        source.apply([put(2, "durable-tail", Some(1))]).await?;
        assert_eq!(source.get_current_snapshot().await?.unwrap().meta, old);
    }
    {
        let (mut source, _) = machine(
            Box::new(rocks(&database, RocksDbSnapshotMode::BackupEngine)?),
            &root.join("snapshots"),
        )
        .await?;
        let recovered = source.get_current_snapshot().await?.unwrap();
        assert_ne!(recovered.meta.snapshot_id, old.snapshot_id);
        assert_eq!(recovered.meta.last_log_id.unwrap().index, 2);
        let expected = recovered.meta.clone();
        let (mut target, manager) = machine(
            Box::new(rocks(
                &root.join("target-db"),
                RocksDbSnapshotMode::BackupEngine,
            )?),
            &root.join("target"),
        )
        .await?;
        target
            .install_snapshot(&recovered.meta, recovered.snapshot)
            .await?;
        assert_eq!(
            manager.get_meta_entry("key").await?.unwrap().value,
            "durable-tail"
        );
        source.apply([put(3, "new-tail", Some(2))]).await?;
        for _ in 0..5 {
            assert_eq!(source.get_current_snapshot().await?.unwrap().meta, expected);
        }
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}
