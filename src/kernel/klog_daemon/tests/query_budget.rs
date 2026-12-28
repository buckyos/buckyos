mod common;

use common::*;
use klog::error::KLogErrorCode;
use klog::network::{
    KLogAppendRequest, KLogMetaPutRequest, KLogMetaQueryRequest, KLogQueryRequest,
};
use std::time::Duration;

fn string(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn client(node: &TestNode) -> klog::rpc::KLogClient {
    security::rpc_client(&format!("127.0.0.1:{}", node.rpc_port), 9001)
}

#[tokio::test]
async fn query_budgets_survive_forwarding_and_preserve_meta_pagination_and_writes()
-> Result<(), String> {
    require_localhost()?;
    let ports = choose_unique_ports(3)?;
    let mut nodes = spawn_three_voter_cluster(
        &format!("query_budget_{}", ports[0]),
        ports[0],
        ports[1],
        ports[2],
    )
    .await?;
    let result = async {
        for node in &mut nodes {
            node.stop().await;
            let mut config: toml::Value =
                toml::from_str(&std::fs::read_to_string(&node.config_path).map_err(string)?)
                    .map_err(string)?;
            config["storage"].as_table_mut().unwrap().insert(
                "query".into(),
                toml::Value::try_from(klog::state_store::KLogQueryLimits {
                    max_scan_rows: 5,
                    max_scan_bytes: 1024 * 1024,
                    max_response_bytes: 1024,
                    timeout_ms: 1_000,
                })
                .map_err(string)?,
            );
            std::fs::write(&node.config_path, toml::to_string(&config).map_err(string)?)
                .map_err(string)?;
        }
        for node in &mut nodes {
            restart_node(node).await?;
        }
        let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(40)).await?;
        let follower = nodes.iter().find(|node| node.node_id != leader).unwrap();
        let rpc = client(follower);
        for id in 0..12 {
            rpc.append_log(KLogAppendRequest {
                message: format!("small-{id}"),
                request_id: Some(format!("query-budget-{id}")),
                timestamp: None,
                node_id: None,
                level: None,
                source: Some("budget".into()),
                attrs: None,
            })
            .await
            .map_err(string)?;
        }
        let sparse = KLogQueryRequest {
            attr_key: Some("missing".into()),
            limit: Some(1),
            strong_read: Some(true),
            ..Default::default()
        };
        let failure = rpc.query_log(sparse.clone()).await.unwrap_err();
        assert_eq!(failure.error_code, KLogErrorCode::QueryBudgetExceeded);
        assert!(!failure.retryable);
        assert!(failure.message.contains("scan_rows"));
        let http = reqwest::Client::new();
        let response = http
            .get(format!(
                "http://127.0.0.1:{}/klog/data/query",
                follower.rpc_port
            ))
            .query(&sparse)
            .send_signed()
            .await
            .map_err(string)?;
        assert_eq!(response.status().as_u16(), 422);
        let error: serde_json::Value = response.json().await.map_err(string)?;
        assert_eq!(error["error_code"], "QUERY_BUDGET_EXCEEDED");
        assert_eq!(error["retryable"], false);
        assert!(error.get("items").is_none());
        let small = rpc
            .query_log(KLogQueryRequest {
                limit: Some(1),
                strong_read: Some(true),
                ..Default::default()
            })
            .await
            .map_err(string)?;
        assert_eq!(small.items.len(), 1);
        let large = rpc
            .append_log(KLogAppendRequest {
                message: "x\n".repeat(2048),
                request_id: Some("large-budget-entry".into()),
                timestamp: None,
                node_id: None,
                level: None,
                source: None,
                attrs: None,
            })
            .await
            .map_err(string)?;
        let failure = rpc
            .query_log(KLogQueryRequest {
                start_id: Some(large.id),
                limit: Some(1),
                strong_read: Some(true),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(failure.error_code, KLogErrorCode::QueryBudgetExceeded);
        assert!(failure.message.contains("response_bytes"));
        for (key, value) in [("p/a", "small".into()), ("p/b", "\n".repeat(2048))] {
            rpc.put_meta(KLogMetaPutRequest {
                key: key.into(),
                value,
                expected_revision: None,
            })
            .await
            .map_err(string)?;
        }
        let query = KLogMetaQueryRequest {
            prefix: Some("p/".into()),
            limit: Some(1),
            strong_read: Some(true),
            ..Default::default()
        };
        let page = rpc.query_meta(query.clone()).await.map_err(string)?;
        assert_eq!(page.items[0].key, "p/a");
        assert!(page.next_cursor.is_some());
        let failure = rpc
            .query_meta(KLogMetaQueryRequest {
                cursor: page.next_cursor.clone(),
                ..query.clone()
            })
            .await
            .unwrap_err();
        assert_eq!(failure.error_code, KLogErrorCode::QueryBudgetExceeded);
        let failure = rpc
            .query_meta(KLogMetaQueryRequest {
                key: Some("p/b".into()),
                strong_read: Some(true),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(failure.error_code, KLogErrorCode::QueryBudgetExceeded);
        rpc.put_meta(KLogMetaPutRequest {
            key: "p/b".into(),
            value: "recovered".into(),
            expected_revision: None,
        })
        .await
        .map_err(string)?;
        let stale = rpc
            .query_meta(KLogMetaQueryRequest {
                cursor: page.next_cursor,
                ..query.clone()
            })
            .await
            .unwrap_err();
        assert_eq!(stale.error_code, KLogErrorCode::CursorStale);
        let page = rpc.query_meta(query.clone()).await.map_err(string)?;
        let last = rpc
            .query_meta(KLogMetaQueryRequest {
                cursor: page.next_cursor,
                ..query
            })
            .await
            .map_err(string)?;
        assert_eq!(last.items[0].value, "recovered");
        assert!(last.next_cursor.is_none());
        let ready = http
            .get(format!(
                "http://127.0.0.1:{}/klog/admin/ready",
                follower.admin_port
            ))
            .send_signed()
            .await
            .map_err(string)?;
        assert!(ready.status().is_success());
        Ok(())
    }
    .await;
    for node in &mut nodes {
        node.stop().await;
    }
    result
}
