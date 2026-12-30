mod common;
#[path = "common/reference.rs"]
mod reference;

use klog::state_store::*;
use klog::*;
use openraft::{CommittedLeaderId, Entry, EntryPayload, LogId};
use rand::{RngCore, SeedableRng};
use reference::{Action, Log, Meta, Model, Reply};
use std::{path::Path, sync::Arc};

fn append(scope: &str, request: impl ToString, message: impl ToString, at: u64) -> Action {
    Action::Append {
        scope: scope.into(),
        request: request.to_string(),
        message: message.to_string(),
        proposed: 0,
        at,
    }
}

fn trace(seed: u64) -> Vec<Action> {
    let mut actions = vec![
        append("alice", "ttl", "original", 100),
        append("alice", "ttl", "original", 300_100),
        append("alice", "ttl", "changed", 300_100),
        append("bob", "ttl", "changed", 300_100),
        Action::Maintain { at: 300_100 },
        append("alice", "ttl", "new", 300_101),
        append("alice", "ttl", "new", 0),
        Action::Put {
            key: "aba".into(),
            value: "first".into(),
            expected: Some(0),
        },
        Action::Delete {
            key: "aba".into(),
            expected: Some(1),
        },
        Action::Put {
            key: "aba".into(),
            value: "second".into(),
            expected: Some(0),
        },
        Action::Put {
            key: "aba".into(),
            value: "stale".into(),
            expected: Some(1),
        },
    ];
    for i in 0..130 {
        actions.push(append(
            "bulk",
            format!("{i:03}"),
            format!("body-{i}"),
            400_000,
        ));
    }
    actions.extend([
        Action::Retain {
            through: 130,
            expected: 0,
        },
        Action::Maintain { at: 400_000 },
        append("bulk", "000", "body-0", 400_000),
        append("bulk", "000", "conflicting", 400_000),
        Action::Maintain { at: 400_000 },
        Action::Maintain { at: 700_001 },
        Action::Maintain { at: 700_001 },
        append("bulk", "000", "expired", 700_001),
        Action::Retain {
            through: 0,
            expected: 130,
        },
    ]);
    let mut generator = rand::rngs::StdRng::seed_from_u64(seed);
    let mut model = Model::default();
    for action in &actions {
        model.apply(action);
    }
    for i in 0..180 {
        let rng = generator.next_u64();
        let key = ["p/a", "p/中", "p/é", "other", "aba"][(rng as usize >> 8) % 5].to_owned();
        let expected = match (rng >> 20) % 4 {
            0 => None,
            1 => Some(0),
            2 => Some(model.meta.get(&key).map_or(0, |m| m.revision)),
            _ => Some(model.revision + 1),
        };
        let action = match rng % 8 {
            0..=2 => Action::Append {
                scope: format!("user{}", rng % 2),
                request: format!("r{}", (rng >> 16) % 9),
                message: format!("m{}", (rng >> 24) % 3),
                proposed: if i % 11 == 0 { model.last + 9 } else { 0 },
                at: 700_001 + (i / 40) * 300_001,
            },
            3 => Action::Put {
                key,
                value: format!("v{i}"),
                expected,
            },
            4 => Action::Delete { key, expected },
            5 => Action::Retain {
                through: model.last,
                expected: model.target,
            },
            6 => Action::Retain {
                through: model.last + 1,
                expected: model.target,
            },
            _ => Action::Maintain {
                at: 700_001 + (i / 40) * 300_001,
            },
        };
        model.apply(&action);
        actions.push(action);
    }
    actions
}

fn request(action: &Action) -> KLogRequest {
    match action {
        Action::Append {
            scope,
            request,
            message,
            proposed,
            at,
        } => {
            let mut fingerprint = [0; 32];
            assert!(message.len() <= fingerprint.len());
            fingerprint[..message.len()].copy_from_slice(message.as_bytes());
            KLogRequest::AppendLog {
                item: KLogEntry {
                    id: *proposed,
                    timestamp: 7,
                    node_id: 9,
                    request_id: Some(request.clone()),
                    level: KLogLevel::Info,
                    source: Some("model".into()),
                    attrs: [("kind".into(), "fixture".into())].into(),
                    message: message.clone(),
                },
                accepted_at_ms: *at,
                idempotency: Some(KLogIdempotency {
                    scope: scope.clone(),
                    fingerprint,
                }),
            }
        }
        Action::Put {
            key,
            value,
            expected,
        } => KLogRequest::PutMeta {
            item: KLogMetaEntry {
                key: key.clone(),
                value: value.clone(),
                updated_at: 7,
                updated_by: 9,
                revision: 0,
            },
            expected_revision: *expected,
        },
        Action::Delete { key, expected } => KLogRequest::DeleteMeta {
            key: key.clone(),
            expected_revision: *expected,
        },
        Action::Retain { through, expected } => KLogRequest::AdvanceRetention {
            through: *through,
            expected_target: *expected,
        },
        Action::Maintain { at } => KLogRequest::Maintain {
            accepted_at_ms: *at,
        },
    }
}

fn project(response: KLogResponse, action: &Action) -> Reply {
    match response {
        KLogResponse::AppendOk { id } => Reply::Append(id),
        KLogResponse::IdempotencyConflict { .. } => Reply::IdempotencyConflict,
        KLogResponse::MetaPutOk { revision, .. } => Reply::Put(revision),
        KLogResponse::MetaConflict {
            current_revision, ..
        } => Reply::Conflict(current_revision),
        KLogResponse::MetaDeleteOk {
            existed, prev_meta, ..
        } => {
            assert_eq!(existed, prev_meta.is_some());
            Reply::Delete(prev_meta.map(|m| Meta {
                value: m.value,
                revision: m.revision,
            }))
        }
        KLogResponse::RetentionConflict { .. } => Reply::RetentionConflict,
        KLogResponse::Maintenance(_) => {
            if matches!(action, Action::Retain { .. }) {
                Reply::Retained
            } else {
                Reply::Maintained
            }
        }
        other => panic!("unexpected result {other:?}"),
    }
}

async fn open(path: &Path, mode: Option<RocksDbSnapshotMode>) -> KLogStateStoreManager {
    let store: Box<dyn KLogStateStore> = match mode {
        Some(mode) => Box::new(RocksDbStateStore::open_with_mode(path, mode).unwrap()),
        None => Box::new(MemoryStateStore::new()),
    };
    KLogStateStoreManager::new(Arc::new(store)).await.unwrap()
}

async fn verify(store: &KLogStateStoreManager, model: &Model, index: usize) {
    let meta = store.load_state_machine_meta().await.unwrap().unwrap();
    assert_eq!(meta.last_applied_log_id.unwrap().index, index as u64 + 1);
    assert_eq!(
        (meta.meta_revision, meta.dedup_clock_ms),
        (model.revision, model.clock)
    );
    assert_eq!(
        meta.maintenance,
        KLogMaintenanceState {
            last_log_id: model.last,
            retention_target: model.target,
            retained_through: model.retained,
            dedup_removed: model.dedup_removed,
            logs_removed: model.logs_removed
        }
    );
    assert_eq!(store.peek_next_log_id(), model.last + 1);
    for (order, start, end, limit, source) in [
        (KLogQueryOrder::Asc, None, None, 1000, None),
        (KLogQueryOrder::Desc, None, None, 3, Some("model")),
        (
            KLogQueryOrder::Asc,
            Some(model.last / 2),
            Some(model.last),
            7,
            None,
        ),
        (KLogQueryOrder::Asc, None, None, 3, Some("absent")),
    ] {
        let result = store
            .query_retained_entries(KLogQuery {
                start_id: start,
                end_id: end,
                limit,
                order,
                source: source.map(str::to_owned),
                ..Default::default()
            })
            .await
            .unwrap();
        if model.retained > 0 && start.into_iter().chain(end).any(|id| id <= model.retained) {
            assert!(
                matches!(result, KLogQueryPage::Trimmed { retained_through } if retained_through == model.retained)
            );
        } else {
            let KLogQueryPage::Page {
                items,
                retained_through,
            } = result
            else {
                panic!("unexpected trimmed query")
            };
            assert_eq!(retained_through, model.retained);
            let mut expected: Vec<_> = model
                .logs
                .values()
                .filter(|l| {
                    start.is_none_or(|v| l.id >= v)
                        && end.is_none_or(|v| l.id <= v)
                        && source != Some("absent")
                })
                .cloned()
                .collect();
            if order == KLogQueryOrder::Desc {
                expected.reverse();
            }
            expected.truncate(limit);
            let actual: Vec<_> = items
                .into_iter()
                .map(|l| {
                    assert_eq!(
                        (
                            l.timestamp,
                            l.node_id,
                            l.level,
                            l.source.as_deref(),
                            l.attrs.get("kind").map(String::as_str)
                        ),
                        (7, 9, KLogLevel::Info, Some("model"), Some("fixture"))
                    );
                    Log {
                        id: l.id,
                        request: l.request_id.unwrap(),
                        message: l.message,
                    }
                })
                .collect();
            assert_eq!(actual, expected);
        }
    }
    for prefix in [None, Some("p/"), Some("missing")] {
        let mut after: Option<String> = None;
        let mut actual = std::collections::BTreeMap::new();
        loop {
            let KLogMetaPage::Page {
                items,
                revision,
                has_more,
            } = store
                .query_meta_page(None, prefix, after.as_deref(), 2, Some(model.revision))
                .await
                .unwrap()
            else {
                panic!("fresh cursor stale")
            };
            assert_eq!(revision, model.revision);
            assert!(!has_more || items.len() == 2);
            for item in items {
                after = Some(item.key.clone());
                actual.insert(
                    item.key,
                    Meta {
                        value: item.value,
                        revision: item.revision,
                    },
                );
            }
            if !has_more {
                break;
            }
        }
        let expected = model
            .meta
            .iter()
            .filter(|(k, _)| prefix.is_none_or(|p| k.starts_with(p)))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        assert_eq!(actual, expected);
    }
    assert!(
        matches!(store.query_meta_page(None, None, None, 2, Some(model.revision + 1)).await.unwrap(), KLogMetaPage::Stale { revision } if revision == model.revision)
    );
}

#[tokio::test]
async fn independent_model_matches_memory_and_all_rocksdb_snapshot_modes() {
    let root = common::unique_tmp_path("reference_model");
    std::fs::create_dir_all(&root).unwrap();
    eprintln!("reference replay artifacts: {}", root.display());
    let selected_seed = common::regression_seed().unwrap();
    let seeds = selected_seed.map_or_else(|| vec![1, 42, 0x5eed], |seed| vec![seed]);
    let traces: Vec<Vec<Action>> = if let Ok(path) = std::env::var("KLOG_MODEL_REPLAY") {
        assert!(
            selected_seed.is_none(),
            "seed and replay cannot be combined"
        );
        vec![serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()]
    } else {
        seeds.iter().copied().map(trace).collect()
    };
    for (seed, actions) in traces.iter().enumerate() {
        assert!(
            !actions.is_empty() && actions.len() <= 4096,
            "replay requires 1..=4096 actions"
        );
        std::fs::write(
            root.join(format!("model-trace-{seed}.json")),
            serde_json::to_vec_pretty(actions).unwrap(),
        )
        .unwrap();
        for (backend, mode) in [
            None,
            Some(RocksDbSnapshotMode::Enumerate),
            Some(RocksDbSnapshotMode::Checkpoint),
            Some(RocksDbSnapshotMode::BackupEngine),
        ]
        .into_iter()
        .enumerate()
        {
            let mut path = root.join(format!("{seed}-{backend}-initial"));
            let mut store = open(&path, mode).await;
            let mut model = Model::default();
            for (index, action) in actions.iter().enumerate() {
                let expected = model.apply(action);
                let actual = store
                    .apply_entry(Entry {
                        log_id: LogId::new(CommittedLeaderId::new(1, 1), index as u64 + 1),
                        payload: EntryPayload::Normal(request(action)),
                    })
                    .await
                    .unwrap();
                assert_eq!(
                    project(actual, action),
                    expected,
                    "seed={seed} backend={backend} step={index} action={action:?} trace={}",
                    root.display()
                );
                verify(&store, &model, index).await;
                if index % 53 == 1 {
                    let (meta, snapshot) = store.build_state_snapshot().await.unwrap_or_else(|e| {
                        panic!("build snapshot seed={seed} backend={backend} step={index}: {e}")
                    });
                    path = root.join(format!("{seed}-{backend}-snapshot-{index}"));
                    let restored = open(&path, mode).await;
                    restored
                        .install_state_snapshot(snapshot, Some(meta))
                        .await
                        .unwrap_or_else(|e| {
                            panic!(
                                "install snapshot seed={seed} backend={backend} step={index}: {e}"
                            )
                        });
                    store = restored;
                    verify(&store, &model, index).await;
                }
                if mode.is_some() && index % 77 == 2 {
                    store.wait_io_idle().await.unwrap();
                    drop(store);
                    store = open(&path, mode).await;
                    verify(&store, &model, index).await;
                }
            }
        }
    }
    std::fs::write(root.join("seed-receipt.json"), serde_json::to_vec(&serde_json::json!({
        "kind":"model", "seeds":seeds, "backends":4, "actions":traces.iter().map(Vec::len).collect::<Vec<_>>(), "status":"passed"
    })).unwrap()).unwrap();
}

async fn cleanup_step(
    store: &KLogStateStoreManager,
    model: &mut Model,
    actions: &mut Vec<Action>,
    action: Action,
) -> Reply {
    let expected = model.apply(&action);
    let actual = store
        .apply_entry(Entry {
            log_id: LogId::new(CommittedLeaderId::new(1, 1), actions.len() as u64 + 1),
            payload: EntryPayload::Normal(request(&action)),
        })
        .await
        .unwrap();
    assert_eq!(
        project(actual, &action),
        expected,
        "step={} {action:?}",
        actions.len()
    );
    actions.push(action);
    expected
}

#[tokio::test]
async fn cleanup_model_restores_pending_gc_and_retention_across_ttl_epochs() {
    let root = common::unique_tmp_path("cleanup_model");
    std::fs::create_dir_all(&root).unwrap();
    for (backend, mode) in [
        None,
        Some(RocksDbSnapshotMode::Enumerate),
        Some(RocksDbSnapshotMode::Checkpoint),
        Some(RocksDbSnapshotMode::BackupEngine),
    ]
    .into_iter()
    .enumerate()
    {
        let store = open(&root.join(format!("leader-{backend}")), mode).await;
        let follower_path = root.join(format!("follower-{backend}"));
        let mut follower = open(&follower_path, mode).await;
        let mut model = Model::default();
        let mut actions = Vec::new();
        for epoch in 0..3_u64 {
            let at = 1 + epoch * 600_002;
            let mut first = 0;
            for n in 0..320 {
                let reply = cleanup_step(
                    &store,
                    &mut model,
                    &mut actions,
                    append("cleanup", format!("{epoch}-{n}"), format!("body-{n}"), at),
                )
                .await;
                if n == 0 {
                    let Reply::Append(id) = reply else {
                        panic!("missing ACK");
                    };
                    first = id;
                }
            }
            let target = model.last - 32;
            let previous = model.target;
            cleanup_step(
                &store,
                &mut model,
                &mut actions,
                Action::Retain {
                    through: target,
                    expected: previous,
                },
            )
            .await;
            cleanup_step(&store, &mut model, &mut actions, Action::Maintain { at }).await;
            let retry = cleanup_step(
                &store,
                &mut model,
                &mut actions,
                append("cleanup", format!("{epoch}-0"), "body-0", at + 300_000),
            )
            .await;
            assert_eq!(retry, Reply::Append(first));
            assert!(!model.logs.contains_key(&first));
            let now = at + 300_001;
            cleanup_step(
                &store,
                &mut model,
                &mut actions,
                Action::Maintain { at: now },
            )
            .await;
            let pending = store.capacity_state(now).await.unwrap();
            assert!(pending.retention_pending && pending.expired_requests_has_more);
            assert_eq!(pending.expired_requests_sampled, 128);
            let cut = actions.len();
            let captured = model.clone();
            let (meta, snapshot) = store.build_state_snapshot().await.unwrap();
            for n in 0..32 {
                cleanup_step(
                    &store,
                    &mut model,
                    &mut actions,
                    append("fresh", format!("{epoch}-{n}"), format!("fresh-{n}"), now),
                )
                .await;
            }
            for _ in 0..3 {
                cleanup_step(
                    &store,
                    &mut model,
                    &mut actions,
                    Action::Maintain { at: now },
                )
                .await;
            }
            let retry = cleanup_step(
                &store,
                &mut model,
                &mut actions,
                append("cleanup", format!("{epoch}-0"), "after-expiry", now),
            )
            .await;
            assert!(matches!(retry, Reply::Append(id) if id > target && id != first));
            let expected = model.revision;
            cleanup_step(
                &store,
                &mut model,
                &mut actions,
                Action::Put {
                    key: "cleanup/sentinel".into(),
                    value: format!("epoch-{epoch}"),
                    expected: Some(expected),
                },
            )
            .await;
            verify(&store, &model, actions.len() - 1).await;
            follower
                .install_state_snapshot(snapshot, Some(meta))
                .await
                .unwrap();
            verify(&follower, &captured, cut - 1).await;
            let restored_pending = follower.capacity_state(now).await.unwrap();
            assert_eq!(restored_pending.retention, pending.retention);
            assert!(
                restored_pending.retention_pending && restored_pending.expired_requests_has_more
            );
            if mode.is_some() {
                follower.wait_io_idle().await.unwrap();
                drop(follower);
                follower = open(&follower_path, mode).await;
                verify(&follower, &captured, cut - 1).await;
            }
            let mut restored = captured;
            let mut replay = actions[..cut].to_vec();
            for action in &actions[cut..] {
                cleanup_step(&follower, &mut restored, &mut replay, action.clone()).await;
                verify(&follower, &restored, replay.len() - 1).await;
            }
            verify(&follower, &model, actions.len() - 1).await;
            for node in [&store, &follower] {
                let settled = node.capacity_state(now).await.unwrap();
                assert!(!settled.retention_pending);
                assert_eq!(settled.expired_requests_sampled, 0);
                assert_eq!(settled.retention.retained_through, target);
                let all_dedup = node.capacity_state(u64::MAX).await.unwrap();
                assert_eq!(all_dedup.expired_requests_sampled, 33);
                assert!(!all_dedup.expired_requests_has_more);
            }
            assert_eq!(model.logs.len(), 65);
            assert!(model.dedup_removed >= 320 * (epoch + 1));
            if mode.is_some() {
                follower.wait_io_idle().await.unwrap();
                drop(follower);
                follower = open(&follower_path, mode).await;
                verify(&follower, &model, actions.len() - 1).await;
            }
            std::fs::write(
                root.join("cleanup-model-trace.json"),
                serde_json::to_vec_pretty(&actions).unwrap(),
            )
            .unwrap();
        }
    }
}
