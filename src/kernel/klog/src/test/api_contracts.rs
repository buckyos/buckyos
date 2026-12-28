use super::common::unique_test_path;
use crate::network::KLogAppendRequest;
use crate::state_store::*;
use crate::{KLogEntry, KLogLevel, KLogMetaEntry, KLogRequest, KLogResponse};
use openraft::{CommittedLeaderId, Entry, EntryPayload, LogId};
use std::sync::Arc;

async fn manager(store: Box<dyn KLogStateStore>) -> anyhow::Result<KLogStateStoreManager> {
    Ok(KLogStateStoreManager::new(Arc::new(store)).await?)
}

pub(super) async fn apply(
    m: &KLogStateStoreManager,
    request: KLogRequest,
) -> anyhow::Result<KLogResponse> {
    let index = m
        .load_state_machine_meta()
        .await?
        .unwrap_or_default()
        .last_applied_log_id
        .map_or(1, |id| id.index + 1);
    Ok(m.apply_entry(Entry {
        log_id: LogId::new(CommittedLeaderId::new(1, 1), index),
        payload: EntryPayload::Normal(request),
    })
    .await?)
}

fn put(key: &str, expected_revision: Option<u64>) -> KLogRequest {
    KLogRequest::PutMeta {
        item: KLogMetaEntry {
            key: key.into(),
            value: "value".into(),
            revision: 0,
            updated_at: 1,
            updated_by: 1,
        },
        expected_revision,
    }
}

fn delete(key: &str, expected_revision: Option<u64>) -> KLogRequest {
    KLogRequest::DeleteMeta {
        key: key.into(),
        expected_revision,
    }
}

pub(super) fn request() -> KLogAppendRequest {
    KLogAppendRequest {
        message: "content".into(),
        timestamp: None,
        node_id: None,
        level: None,
        source: None,
        attrs: None,
        request_id: Some("operation".into()),
    }
}

pub(super) fn append(req: &KLogAppendRequest, scope: &str, id: u64, time: u64) -> KLogRequest {
    KLogRequest::AppendLog {
        idempotency: req.idempotency(scope),
        accepted_at_ms: time,
        item: KLogEntry {
            id,
            timestamp: req.timestamp.unwrap_or(time),
            node_id: req.node_id.unwrap_or(id),
            message: req.message.clone(),
            request_id: req.request_id.clone(),
            level: req.level.unwrap_or_default(),
            source: req.source.clone(),
            attrs: req.attrs.clone().unwrap_or_default(),
        },
    }
}

#[test]
fn normalized_content_and_client_preparation_define_retry_identity() {
    let req = request();
    let digest = req.idempotency("alice").unwrap().fingerprint;
    let mut equivalent = req.clone();
    equivalent.level = Some(KLogLevel::Info);
    equivalent.source = Some("  ".into());
    equivalent.attrs = Some(Default::default());
    equivalent.request_id = Some("another-operation".into());
    assert_eq!(equivalent.idempotency("bob").unwrap().fingerprint, digest);
    for variant in 0..6 {
        let mut changed = req.clone();
        match variant {
            0 => changed.message.push('!'),
            1 => changed.timestamp = Some(0),
            2 => changed.node_id = Some(1),
            3 => changed.level = Some(KLogLevel::Error),
            4 => changed.source = Some("source".into()),
            _ => changed.attrs = Some(std::collections::BTreeMap::from([("k".into(), "v".into())])),
        }
        assert_ne!(changed.idempotency("alice").unwrap().fingerprint, digest);
    }
    let client = crate::rpc::KLogClient::local_default(1);
    let prepared = client.prepare_append(KLogAppendRequest {
        request_id: None,
        ..req.clone()
    });
    assert!(prepared.request_id.is_some());
    assert_eq!(client.prepare_append(prepared.clone()), prepared);
    let blank = client.prepare_append(KLogAppendRequest {
        request_id: Some(" ".into()),
        ..req
    });
    assert_eq!(blank.request_id.as_deref(), Some(" "));
}

#[tokio::test]
async fn scoped_dedup_conflicts_do_not_replace_or_extend_window() -> anyhow::Result<()> {
    for disk in [false, true] {
        let root = unique_test_path("contract_dedup");
        let store: Box<dyn KLogStateStore> = if disk {
            Box::new(RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?)
        } else {
            Box::new(MemoryStateStore::new())
        };
        let m = manager(store).await?;
        let req = request();
        assert!(matches!(
            apply(&m, append(&req, "alice", 1, 100)).await?,
            KLogResponse::AppendOk { id: 1 }
        ));
        assert!(matches!(
            apply(&m, append(&req, "bob", 2, 100)).await?,
            KLogResponse::AppendOk { id: 2 }
        ));
        let changed = KLogAppendRequest {
            message: "different".into(),
            ..req.clone()
        };
        assert!(matches!(
            apply(
                &m,
                append(&changed, "alice", 3, 100 + REQUEST_DEDUP_WINDOW_MS - 1)
            )
            .await?,
            KLogResponse::IdempotencyConflict { .. }
        ));
        assert!(matches!(
            apply(&m, append(&req, "alice", 4, 100 + REQUEST_DEDUP_WINDOW_MS)).await?,
            KLogResponse::AppendOk { id: 1 }
        ));
        assert!(matches!(
            apply(&m, append(&req, "alice", 5, 0)).await?,
            KLogResponse::AppendOk { id: 1 }
        ));
        assert!(matches!(
            apply(
                &m,
                append(&changed, "alice", 6, 101 + REQUEST_DEDUP_WINDOW_MS)
            )
            .await?,
            KLogResponse::AppendOk { id: 6 }
        ));
        assert_eq!(m.query_entries(KLogQuery::default()).await?.len(), 3);
        assert_eq!(
            m.load_state_machine_meta()
                .await?
                .unwrap()
                .last_applied_log_id
                .unwrap()
                .index,
            6
        );
        drop(m);
        if disk {
            std::fs::remove_dir_all(root)?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn deleted_last_key_and_dedup_survive_every_snapshot_and_restart() -> anyhow::Result<()> {
    for mode in [
        None,
        Some(RocksDbSnapshotMode::Enumerate),
        Some(RocksDbSnapshotMode::Checkpoint),
        Some(RocksDbSnapshotMode::BackupEngine),
    ] {
        let root = unique_test_path("contract_snapshot");
        let store: Box<dyn KLogStateStore> = match mode {
            Some(mode) => Box::new(
                RocksDbStateStore::open_with_mode(root.join("source"), mode)
                    .map_err(anyhow::Error::msg)?,
            ),
            None => Box::new(MemoryStateStore::new()),
        };
        let source = manager(store).await?;
        assert!(matches!(
            apply(&source, put("key", Some(0))).await?,
            KLogResponse::MetaPutOk { revision: 1, .. }
        ));
        assert!(matches!(
            apply(&source, delete("key", Some(0))).await?,
            KLogResponse::MetaConflict { .. }
        ));
        apply(&source, delete("key", Some(1))).await?;
        assert!(matches!(
            apply(&source, delete("key", Some(0))).await?,
            KLogResponse::MetaDeleteOk { existed: false, .. }
        ));
        apply(&source, append(&request(), "alice", 1, 100)).await?;
        let snapshot = source.build_snapshot().await?;
        let target_store: Box<dyn KLogStateStore> = if mode.is_some() {
            Box::new(RocksDbStateStore::open(root.join("target")).map_err(anyhow::Error::msg)?)
        } else {
            Box::new(MemoryStateStore::new())
        };
        let target = manager(target_store).await?;
        target.install_snapshot(snapshot).await?;
        let target = if mode.is_some() {
            drop(target);
            manager(Box::new(
                RocksDbStateStore::open(root.join("target")).map_err(anyhow::Error::msg)?,
            ))
            .await?
        } else {
            target
        };
        assert_eq!(
            target
                .load_state_machine_meta()
                .await?
                .unwrap()
                .meta_revision,
            2
        );
        assert!(matches!(
            apply(&target, put("key", Some(1))).await?,
            KLogResponse::MetaConflict {
                current_revision: None,
                ..
            }
        ));
        assert!(matches!(
            apply(&target, put("key", Some(0))).await?,
            KLogResponse::MetaPutOk { revision: 3, .. }
        ));
        assert!(matches!(
            apply(&target, delete("key", Some(1))).await?,
            KLogResponse::MetaConflict {
                current_revision: Some(3),
                ..
            }
        ));
        assert!(matches!(
            apply(&target, append(&request(), "alice", 2, 101)).await?,
            KLogResponse::AppendOk { id: 1 }
        ));
        let changed = KLogAppendRequest {
            message: "different".into(),
            ..request()
        };
        assert!(matches!(
            apply(&target, append(&changed, "alice", 3, 101)).await?,
            KLogResponse::IdempotencyConflict { .. }
        ));
        assert!(matches!(
            apply(&target, append(&request(), "bob", 4, 101)).await?,
            KLogResponse::AppendOk { id: 4 }
        ));
        drop(target);
        drop(source);
        if mode.is_some() {
            std::fs::remove_dir_all(root)?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn page_order_revision_and_atomic_failure_match_on_both_stores() -> anyhow::Result<()> {
    for disk in [false, true] {
        let root = unique_test_path("contract_page");
        let rocks = if disk {
            Some(RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?)
        } else {
            None
        };
        let store: Box<dyn KLogStateStore> = match &rocks {
            Some(store) => Box::new(store.clone()),
            None => Box::new(MemoryStateStore::new()),
        };
        let m = manager(store).await?;
        for key in ["p/中", "p/é", "p/a", "p/aa", "q/end"] {
            apply(&m, put(key, None)).await?;
        }
        if let KLogMetaPage::Page {
            items, revision, ..
        } = m
            .query_meta_page(None, Some("p/"), Some("p/a"), 2, Some(5))
            .await?
        {
            assert_eq!(revision, 5);
            assert_eq!(
                items
                    .iter()
                    .map(|item| item.key.as_str())
                    .collect::<Vec<_>>(),
                ["p/aa", "p/é"]
            );
        } else {
            panic!("unexpected stale page");
        }
        apply(&m, append(&request(), "alice", 1, 100)).await?;
        assert!(matches!(
            m.query_meta_page(None, None, None, 10, Some(5)).await?,
            KLogMetaPage::Page { .. }
        ));
        if let Some(store) = &rocks {
            store.fail_next_state_write();
            assert!(apply(&m, delete("p/a", Some(3))).await.is_err());
            assert_eq!(m.load_state_machine_meta().await?.unwrap().meta_revision, 5);
            assert!(m.get_meta_entry("p/a").await?.is_some());
            store.fail_next_state_write();
            assert!(apply(&m, put("new", None)).await.is_err());
            assert_eq!(m.load_state_machine_meta().await?.unwrap().meta_revision, 5);
        }
        apply(&m, delete("q/end", None)).await?;
        assert!(matches!(
            m.query_meta_page(None, Some("p/"), None, 10, Some(5))
                .await?,
            KLogMetaPage::Stale { revision: 6 }
        ));
        let mut exhausted = m.load_state_machine_meta().await?.unwrap();
        exhausted.meta_revision = u64::MAX;
        m.save_state_machine_meta(exhausted.clone()).await?;
        assert!(apply(&m, put("new", None)).await.is_err());
        assert!(apply(&m, delete("p/a", None)).await.is_err());
        assert_eq!(m.load_state_machine_meta().await?.unwrap(), exhausted);
        drop(m);
        drop(rocks);
        if disk {
            std::fs::remove_dir_all(root)?;
        }
    }
    Ok(())
}
