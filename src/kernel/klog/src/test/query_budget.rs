use super::common::unique_test_path;
use crate::state_store::*;
use crate::{KLogEntry, KLogError, KLogLevel, KLogMetaEntry, KResult};
use std::sync::Arc;

fn entry(id: u64) -> KLogEntry {
    KLogEntry {
        id,
        timestamp: 1,
        node_id: 1,
        request_id: None,
        level: KLogLevel::Warn,
        source: Some("selected".into()),
        attrs: Default::default(),
        message: "\n\"中".repeat(128),
    }
}

fn budget_error<T: std::fmt::Debug>(result: KResult<T>, expected: &str) {
    match result.unwrap_err() {
        KLogError::QueryBudgetExceeded { resource, .. } => assert_eq!(resource, expected),
        other => panic!("unexpected error: {other}"),
    }
}

async fn stores(tag: &str) -> (std::path::PathBuf, Vec<Box<dyn KLogStateStore>>) {
    let path = unique_test_path(tag);
    let rocks = RocksDbStateStore::open(&path).unwrap();
    (
        path,
        vec![Box::new(MemoryStateStore::new()), Box::new(rocks)],
    )
}

#[tokio::test]
async fn query_budget_bounds_sparse_scans_in_both_orders_and_each_index() {
    let (path, stores) = stores("query_scan_budget").await;
    for store in stores {
        store.append((1..=12).map(entry).collect()).await.unwrap();
        for order in [KLogQueryOrder::Asc, KLogQueryOrder::Desc] {
            for indexed in [0, 1, 2] {
                let query = KLogQuery {
                    limit: 1,
                    order,
                    attr_key: Some("missing".into()),
                    level: (indexed == 1).then_some(KLogLevel::Warn),
                    source: (indexed == 2).then(|| "selected".into()),
                    ..Default::default()
                };
                let mut budget = KLogQueryBudget::new(KLogQueryLimits {
                    max_scan_rows: 3,
                    ..Default::default()
                });
                budget_error(store.query(query, &mut budget).await, "scan_rows");
                assert_eq!(budget.usage().scanned_rows, 3);
            }
        }
    }
    std::fs::remove_dir_all(path).unwrap();
}

#[tokio::test]
async fn query_budget_accounts_raw_bytes_and_json_escaping_without_partial_success() {
    let (path, stores) = stores("query_bytes_budget").await;
    for store in stores {
        store.append((1..=12).map(entry).collect()).await.unwrap();
        let mut budget = KLogQueryBudget::new(KLogQueryLimits {
            max_scan_bytes: 128,
            ..Default::default()
        });
        budget_error(
            store.query(KLogQuery::default(), &mut budget).await,
            "scan_bytes",
        );
        let mut budget = KLogQueryBudget::new(KLogQueryLimits {
            max_response_bytes: 2048,
            ..Default::default()
        });
        budget_error(
            store.query(KLogQuery::default(), &mut budget).await,
            "response_bytes",
        );
        let mut budget = KLogQueryBudget::new(KLogQueryLimits::default());
        let items = store
            .query(
                KLogQuery {
                    limit: 2,
                    ..Default::default()
                },
                &mut budget,
            )
            .await
            .unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(
            budget.usage().response_item_bytes,
            items
                .iter()
                .map(|item| serde_json::to_vec(item).unwrap().len() as u64 + 1)
                .sum::<u64>()
        );
    }
    std::fs::remove_dir_all(path).unwrap();
}

#[tokio::test]
async fn query_budget_meta_lookup_list_and_lookahead_preserve_page_contract() {
    let (path, stores) = stores("query_meta_budget").await;
    for store in stores {
        for (key, value) in [("p/a", "small".into()), ("p/b", "\n".repeat(2048))] {
            store
                .commit_apply(KLogStateUpdate {
                    put_meta: Some(KLogMetaEntry {
                        key: key.into(),
                        value,
                        updated_at: 1,
                        updated_by: 1,
                        revision: 2,
                    }),
                    state_machine_meta: KLogStateMachineMeta {
                        meta_revision: 2,
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .await
                .unwrap();
        }
        let limits = KLogQueryLimits {
            max_response_bytes: 1024,
            ..Default::default()
        };
        budget_error(
            store
                .get_meta("p/b", &mut KLogQueryBudget::new(limits))
                .await,
            "response_bytes",
        );
        budget_error(
            store
                .list_meta(Some("p/"), None, 2, &mut KLogQueryBudget::new(limits))
                .await,
            "response_bytes",
        );
        let manager = KLogStateStoreManager::new(Arc::new(store))
            .await
            .unwrap()
            .with_query_limits(limits)
            .unwrap();
        match manager
            .query_meta_page(None, Some("p/"), None, 1, Some(2))
            .await
            .unwrap()
        {
            KLogMetaPage::Page {
                items,
                revision,
                has_more,
            } => {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].key, "p/a");
                assert_eq!(revision, 2);
                assert!(has_more);
            }
            other => panic!("unexpected: {other:?}"),
        }
        budget_error(
            manager
                .query_meta_page(None, Some("p/"), Some("p/a"), 1, Some(2))
                .await,
            "response_bytes",
        );
        assert!(matches!(
            manager
                .query_meta_page(None, None, None, 1, Some(1))
                .await
                .unwrap(),
            KLogMetaPage::Stale { .. }
        ));
    }
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn query_budget_response_bytes_cover_envelope_and_escaped_utf8() {
    let response = crate::network::KLogQueryResponse {
        items: vec![entry(1)],
        retained_through: u64::MAX,
    };
    let size = serde_json::to_vec(&response).unwrap().len() as u64;
    let limits = KLogQueryLimits {
        max_response_bytes: size + 128,
        ..Default::default()
    };
    assert_eq!(limits.check_response(&response).unwrap(), size);
    budget_error(
        KLogQueryLimits {
            max_response_bytes: size + 127,
            ..limits
        }
        .check_response(&response),
        "response_bytes",
    );
    for limits in [
        KLogQueryLimits {
            max_scan_rows: 0,
            ..limits
        },
        KLogQueryLimits {
            max_scan_bytes: 0,
            ..limits
        },
        KLogQueryLimits {
            timeout_ms: 0,
            ..limits
        },
    ] {
        assert!(limits.validate().is_err());
    }
}
