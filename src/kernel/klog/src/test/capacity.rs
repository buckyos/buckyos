use super::api_contracts::{append, apply, request};
use super::common::unique_test_path;
use crate::state_store::*;
use crate::{KLogLevel, KLogRequest, KLogResponse};
use std::sync::Arc;

fn maintain(now: u64) -> KLogRequest {
    KLogRequest::Maintain {
        accepted_at_ms: now,
    }
}

async fn fill(m: &KLogStateStoreManager, count: usize) -> anyhow::Result<()> {
    for id in 1..=count as u64 {
        let req = crate::network::KLogAppendRequest {
            request_id: Some(format!("op-{id:05}")),
            level: Some(KLogLevel::Warn),
            source: Some("retained-source".into()),
            ..request()
        };
        apply(m, append(&req, "alice", id, 100)).await?;
    }
    Ok(())
}

#[tokio::test]
async fn capacity_gc_bounds_clock_and_replacement_index() -> anyhow::Result<()> {
    for disk in [false, true] {
        let root = unique_test_path("capacity_gc");
        let store: Box<dyn KLogStateStore> = if disk {
            Box::new(RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?)
        } else {
            Box::new(MemoryStateStore::new())
        };
        let store = Arc::new(store);
        let m = KLogStateStoreManager::new(store.clone()).await?;
        let count = MAINTENANCE_BATCH_SIZE + 3;
        fill(&m, count).await?;
        let boundary = 100 + REQUEST_DEDUP_WINDOW_MS;
        apply(&m, maintain(boundary)).await?;
        assert_eq!(
            m.load_state_machine_meta()
                .await?
                .unwrap()
                .maintenance
                .dedup_removed,
            0
        );
        let replacement = crate::network::KLogAppendRequest {
            request_id: Some("op-00001".into()),
            message: "new use after expiry".into(),
            ..request()
        };
        apply(
            &m,
            append(&replacement, "alice", count as u64 + 1, boundary + 1),
        )
        .await?;
        apply(&m, maintain(boundary + 1)).await?;
        assert_eq!(
            m.load_state_machine_meta()
                .await?
                .unwrap()
                .maintenance
                .dedup_removed,
            MAINTENANCE_BATCH_SIZE as u64
        );
        apply(&m, maintain(0)).await?;
        assert_eq!(
            m.load_state_machine_meta()
                .await?
                .unwrap()
                .maintenance
                .dedup_removed,
            count as u64 - 1
        );
        assert!(!m.maintenance_needed(boundary + 1).await?);
        assert_eq!(store.expired_requests(u64::MAX, count).await?.len(), 1);
        assert!(
            matches!(apply(&m, append(&replacement, "alice", count as u64 + 2, boundary + 2)).await?, KLogResponse::AppendOk { id } if id == count as u64 + 1)
        );
        apply(&m, maintain(boundary + 1 + REQUEST_DEDUP_WINDOW_MS)).await?;
        assert_eq!(store.expired_requests(u64::MAX, count).await?.len(), 1);
        apply(&m, maintain(boundary + 2 + REQUEST_DEDUP_WINDOW_MS)).await?;
        assert!(store.expired_requests(u64::MAX, count).await?.is_empty());
        assert_eq!(
            m.query_entries(KLogQuery {
                limit: count + 5,
                ..Default::default()
            })
            .await?
            .len(),
            count + 1
        );
        drop(m);
        drop(store);
        if disk {
            std::fs::remove_dir_all(root)?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn capacity_retention_and_gc_resume_from_all_snapshots() -> anyhow::Result<()> {
    for mode in [
        None,
        Some(RocksDbSnapshotMode::Enumerate),
        Some(RocksDbSnapshotMode::Checkpoint),
        Some(RocksDbSnapshotMode::BackupEngine),
    ] {
        let root = unique_test_path("capacity_snapshot");
        let source: Box<dyn KLogStateStore> = match mode {
            Some(mode) => Box::new(
                RocksDbStateStore::open_with_mode(root.join("source"), mode)
                    .map_err(anyhow::Error::msg)?,
            ),
            None => Box::new(MemoryStateStore::new()),
        };
        let source = KLogStateStoreManager::new(Arc::new(source)).await?;
        let count = MAINTENANCE_BATCH_SIZE + 3;
        fill(&source, count).await?;
        assert!(matches!(
            apply(
                &source,
                KLogRequest::AdvanceRetention {
                    through: count as u64 + 1,
                    expected_target: 0
                }
            )
            .await?,
            KLogResponse::RetentionConflict { .. }
        ));
        assert!(matches!(
            apply(
                &source,
                KLogRequest::AdvanceRetention {
                    through: count as u64,
                    expected_target: 1
                }
            )
            .await?,
            KLogResponse::RetentionConflict { .. }
        ));
        apply(
            &source,
            KLogRequest::AdvanceRetention {
                through: count as u64,
                expected_target: 0,
            },
        )
        .await?;
        apply(&source, maintain(100)).await?;
        assert_eq!(
            source
                .load_state_machine_meta()
                .await?
                .unwrap()
                .maintenance
                .retained_through,
            MAINTENANCE_BATCH_SIZE as u64
        );
        let snapshot = source.build_snapshot().await?;
        let disk = RocksDbStateStore::open(root.join("target")).map_err(anyhow::Error::msg)?;
        let target = KLogStateStoreManager::new(Arc::new(Box::new(disk.clone()))).await?;
        fill(&target, 2).await?;
        target.install_snapshot(snapshot).await?;
        drop(target);
        drop(disk);
        let disk = RocksDbStateStore::open(root.join("target")).map_err(anyhow::Error::msg)?;
        let target = KLogStateStoreManager::new(Arc::new(Box::new(disk.clone()))).await?;
        apply(&target, maintain(0)).await?;
        let state = target.load_state_machine_meta().await?.unwrap();
        assert_eq!(state.maintenance.retained_through, count as u64);
        assert_eq!(state.maintenance.logs_removed, count as u64);
        assert_eq!(state.maintenance.last_log_id, count as u64);
        assert_eq!(state.meta_revision, 0);
        assert_eq!(target.peek_next_log_id(), count as u64 + 1);
        assert!(
            target
                .query_entries(KLogQuery {
                    source: Some("retained-source".into()),
                    ..Default::default()
                })
                .await?
                .is_empty()
        );
        assert!(
            target
                .query_entries(KLogQuery {
                    level: Some(KLogLevel::Warn),
                    ..Default::default()
                })
                .await?
                .is_empty()
        );
        assert_eq!(disk.test_index_counts()?, (0, 0, count));
        assert!(matches!(
            target
                .query_retained_entries(KLogQuery {
                    start_id: Some(1),
                    ..Default::default()
                })
                .await?,
            KLogQueryPage::Trimmed { .. }
        ));
        let req = crate::network::KLogAppendRequest {
            request_id: Some("op-00001".into()),
            level: Some(KLogLevel::Warn),
            source: Some("retained-source".into()),
            ..request()
        };
        assert!(matches!(
            apply(&target, append(&req, "alice", count as u64 + 1, 101)).await?,
            KLogResponse::AppendOk { id: 1 }
        ));
        assert!(target.query_entries(KLogQuery::default()).await?.is_empty());
        apply(&target, maintain(101 + REQUEST_DEDUP_WINDOW_MS)).await?;
        let partial = target.build_snapshot().await?;
        let replay_disk =
            RocksDbStateStore::open(root.join("replay")).map_err(anyhow::Error::msg)?;
        let replay = KLogStateStoreManager::new(Arc::new(Box::new(replay_disk.clone()))).await?;
        replay.install_snapshot(partial).await?;
        apply(&target, maintain(0)).await?;
        apply(&replay, maintain(0)).await?;
        assert_eq!(
            target.load_state_machine_meta().await?,
            replay.load_state_machine_meta().await?
        );
        assert_eq!(disk.test_index_counts()?, (0, 0, 0));
        apply(&target, append(&request(), "alice", count as u64 + 1, 0)).await?;
        assert_eq!(
            target.query_entries(KLogQuery::default()).await?[0].id,
            count as u64 + 1
        );
        drop(replay);
        drop(replay_disk);
        drop(target);
        drop(disk);
        drop(source);
        std::fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[tokio::test]
async fn capacity_maintenance_failures_are_atomic_and_restartable() -> anyhow::Result<()> {
    for after_commit in [false, true] {
        let root = unique_test_path("capacity_atomic");
        {
            let disk = RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?;
            let m = KLogStateStoreManager::new(Arc::new(Box::new(disk.clone()))).await?;
            fill(&m, 2).await?;
            apply(
                &m,
                KLogRequest::AdvanceRetention {
                    through: 2,
                    expected_target: 0,
                },
            )
            .await?;
            if after_commit {
                disk.fail_after_state_write();
            } else {
                disk.fail_next_state_write();
            }
            assert!(
                apply(&m, maintain(101 + REQUEST_DEDUP_WINDOW_MS))
                    .await
                    .is_err()
            );
            assert_eq!(
                disk.test_index_counts()?,
                if after_commit { (0, 0, 0) } else { (2, 2, 2) }
            );
        }
        {
            let disk = RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?;
            let m = KLogStateStoreManager::new(Arc::new(Box::new(disk.clone()))).await?;
            let state = m.load_state_machine_meta().await?.unwrap();
            assert_eq!(
                state.maintenance.retained_through,
                if after_commit { 2 } else { 0 }
            );
            apply(&m, maintain(101 + REQUEST_DEDUP_WINDOW_MS)).await?;
            let state = m.load_state_machine_meta().await?.unwrap();
            assert_eq!(
                (
                    state.maintenance.logs_removed,
                    state.maintenance.dedup_removed
                ),
                (2, 2)
            );
            assert_eq!(disk.test_index_counts()?, (0, 0, 0));
            assert_eq!(m.peek_next_log_id(), 3);
        }
        std::fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[tokio::test]
async fn capacity_late_preallocated_ids_never_reappear_behind_retention() -> anyhow::Result<()> {
    let m = KLogStateStoreManager::new(Arc::new(Box::new(MemoryStateStore::new()))).await?;
    apply(&m, append(&request(), "first", 10, 100)).await?;
    apply(
        &m,
        KLogRequest::AdvanceRetention {
            through: 10,
            expected_target: 0,
        },
    )
    .await?;
    apply(&m, maintain(100)).await?;
    assert!(matches!(
        apply(&m, append(&request(), "late", 5, 100)).await?,
        KLogResponse::AppendOk { id: 11 }
    ));
    assert_eq!(m.query_entries(KLogQuery::default()).await?[0].id, 11);
    assert_eq!(m.peek_next_log_id(), 12);
    assert!(matches!(
        apply(&m, append(&request(), "latest", 12, 100)).await?,
        KLogResponse::AppendOk { id: 12 }
    ));
    let mut state = m.load_state_machine_meta().await?.unwrap();
    state.maintenance.last_log_id = u64::MAX;
    m.save_state_machine_meta(state.clone()).await?;
    assert!(
        apply(&m, append(&request(), "overflow", 0, 100))
            .await
            .is_err()
    );
    assert_eq!(m.load_state_machine_meta().await?.unwrap(), state);
    Ok(())
}

#[tokio::test]
async fn capacity_large_backlog_sampling_is_read_only_and_survives_restart() -> anyhow::Result<()> {
    for disk in [false, true] {
        let root = unique_test_path("capacity_backlog");
        let store: Box<dyn KLogStateStore> = if disk {
            Box::new(RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?)
        } else {
            Box::new(MemoryStateStore::new())
        };
        let mut m = KLogStateStoreManager::new(Arc::new(store)).await?;
        let count = MAINTENANCE_BATCH_SIZE * 32 + 17;
        fill(&m, count).await?;
        let last_id = m
            .load_state_machine_meta()
            .await?
            .unwrap()
            .maintenance
            .last_log_id;
        let boundary = 100 + REQUEST_DEDUP_WINDOW_MS;
        assert_eq!(
            m.capacity_state(boundary).await?.expired_requests_sampled,
            0
        );
        let before = m.load_state_machine_meta().await?.unwrap();
        let report = m.capacity_state(boundary + 1).await?;
        assert_eq!(report.expired_requests_sampled, MAINTENANCE_BATCH_SIZE);
        assert!(report.expired_requests_has_more);
        assert_eq!(report.dedup_clock_ms, 100);
        assert_eq!(report.evaluated_at_ms, boundary + 1);
        assert_eq!(m.load_state_machine_meta().await?.unwrap(), before);
        assert_eq!(m.capacity_state(0).await?.expired_requests_sampled, 0);
        apply(
            &m,
            KLogRequest::AdvanceRetention {
                through: last_id,
                expected_target: 0,
            },
        )
        .await?;
        for batch in 1..=33 {
            apply(&m, maintain(boundary + 1)).await?;
            if batch == 16 {
                if disk {
                    drop(m);
                    m = KLogStateStoreManager::new(Arc::new(Box::new(
                        RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?,
                    )))
                    .await?;
                } else {
                    let snapshot = m.build_state_snapshot().await?;
                    let fresh =
                        KLogStateStoreManager::new(Arc::new(Box::new(MemoryStateStore::new())))
                            .await?;
                    fresh
                        .install_state_snapshot(snapshot.1, Some(snapshot.0))
                        .await?;
                    m = fresh;
                }
            }
            let report = m.capacity_state(0).await?;
            let removed = (batch * MAINTENANCE_BATCH_SIZE).min(count);
            assert_eq!(report.evaluated_at_ms, boundary + 1);
            assert_eq!(report.retention.dedup_removed, removed as u64);
            assert_eq!(report.retention.logs_removed, removed as u64);
            assert_eq!(
                report.expired_requests_sampled,
                (count - removed).min(MAINTENANCE_BATCH_SIZE)
            );
            assert_eq!(
                report.expired_requests_has_more,
                count - removed > MAINTENANCE_BATCH_SIZE
            );
            assert_eq!(report.retention_pending, removed < count);
            assert_eq!(
                report.last_applied,
                m.load_state_machine_meta()
                    .await?
                    .unwrap()
                    .last_applied_log_id
            );
        }
        assert!(!m.maintenance_needed(boundary + 1).await?);
        assert!(m.query_entries(KLogQuery::default()).await?.is_empty());
        assert_eq!(
            m.capacity_state(0).await?.retention.retained_through,
            last_id
        );
        drop(m);
        if disk {
            std::fs::remove_dir_all(root)?;
        }
    }
    Ok(())
}
