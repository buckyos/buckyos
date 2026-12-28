mod common;

use common::*;
use klog::error::KLogErrorCode;
use klog::network::*;
use klog::rpc::KLogClient;
use std::time::Duration;

fn string(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn append_request() -> KLogAppendRequest {
    KLogAppendRequest {
        message: "stable operation".into(),
        timestamp: None,
        node_id: None,
        level: None,
        source: None,
        attrs: None,
        request_id: Some("shared-key".into()),
    }
}

fn client(node: &TestNode) -> KLogClient {
    security::rpc_client(&format!("127.0.0.1:{}", node.rpc_port), 9001)
        .with_timeout(Duration::from_secs(5))
}

#[tokio::test]
async fn cas_delete_and_pagination_preserve_contract_through_follower() -> Result<(), String> {
    if !can_bind_localhost() {
        return Ok(());
    }
    let ports = choose_unique_ports(3)?;
    let cluster = format!("klog_contract_meta_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    let result = async {
        let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(40)).await?;
        let follower = nodes.iter().find(|node| node.node_id != leader).unwrap();
        let rpc = client(follower);
        let put = |key: &str, revision| KLogMetaPutRequest { key: key.into(), value: "value".into(), expected_revision: revision };
        let first = rpc.put_meta(put("aba", Some(0))).await.map_err(string)?;
        let conflict = rpc.delete_meta(KLogMetaDeleteRequest { key: "aba".into(), expected_revision: Some(0) }).await.unwrap_err();
        assert_eq!(conflict.error_code, KLogErrorCode::VersionConflict);
        assert!(!conflict.retryable);
        rpc.delete_meta(KLogMetaDeleteRequest { key: "aba".into(), expected_revision: Some(first.revision) }).await.map_err(string)?;
        let recreated = rpc.put_meta(put("aba", Some(0))).await.map_err(string)?;
        assert!(recreated.revision > first.revision + 1);
        let http = reqwest::Client::new();
        for operation in ["meta-put", "meta-delete"] {
            let response = http.post(format!("http://127.0.0.1:{}/klog/data/{operation}", follower.rpc_port))
                .json(&serde_json::json!({"key":"aba", "value":"stale", "expected_revision":first.revision}))
                .send_signed().await.map_err(string)?;
            assert_eq!(response.status().as_u16(), 412);
            let error: serde_json::Value = response.json().await.map_err(string)?;
            assert_eq!(error["error_code"], "VERSION_CONFLICT");
            assert_eq!(error["retryable"], false);
        }
        for key in ["p/中", "p/é", "p/aa", "p/a"] { rpc.put_meta(put(key, None)).await.map_err(string)?; }
        let query = KLogMetaQueryRequest { prefix: Some("p/".into()), limit: Some(1), strong_read: Some(true), ..Default::default() };
        let first_page = rpc.query_meta(query.clone()).await.map_err(string)?;
        assert_eq!(first_page.items[0].key, "p/a");
        assert!(first_page.next_cursor.is_some());
        rpc.append_log(append_request()).await.map_err(string)?;
        let second = rpc.query_meta(KLogMetaQueryRequest { cursor: first_page.next_cursor.clone(), limit: Some(2), ..query.clone() }).await.map_err(string)?;
        assert_eq!(second.items.iter().map(|item| item.key.as_str()).collect::<Vec<_>>(), ["p/aa", "p/é"]);
        let last = rpc.query_meta(KLogMetaQueryRequest { cursor: second.next_cursor, ..query.clone() }).await.map_err(string)?;
        assert_eq!(last.items[0].key, "p/中");
        assert!(last.next_cursor.is_none());
        assert_eq!(last.revision, first_page.revision);
        let empty = rpc.query_meta(KLogMetaQueryRequest { prefix: Some("missing/".into()), ..query.clone() }).await.map_err(string)?;
        assert!(empty.items.is_empty() && empty.next_cursor.is_none());
        for invalid in [
            KLogMetaQueryRequest { prefix: Some("q/".into()), cursor: first_page.next_cursor.clone(), ..query.clone() },
            KLogMetaQueryRequest { strong_read: Some(false), cursor: first_page.next_cursor.clone(), ..query.clone() },
            KLogMetaQueryRequest { key: Some("p/a".into()), prefix: None, cursor: first_page.next_cursor.clone(), ..query.clone() },
            KLogMetaQueryRequest { cursor: Some("bogus".into()), ..query.clone() },
            KLogMetaQueryRequest { limit: Some(0), ..query.clone() },
            KLogMetaQueryRequest { limit: Some(2001), ..query.clone() },
        ] {
            assert_eq!(rpc.query_meta(invalid).await.unwrap_err().error_code, KLogErrorCode::InvalidArgument);
        }
        rpc.put_meta(put("unrelated", None)).await.map_err(string)?;
        let continuation = KLogMetaQueryRequest { cursor: first_page.next_cursor, ..query };
        let stale = rpc.query_meta(continuation.clone()).await.unwrap_err();
        assert_eq!(stale.error_code, KLogErrorCode::CursorStale);
        assert!(!stale.retryable);
        let response = http.get(format!("http://127.0.0.1:{}/klog/data/meta-query", follower.rpc_port))
            .query(&continuation).send_signed().await.map_err(string)?;
        assert_eq!(response.status().as_u16(), 409);
        let error: serde_json::Value = response.json().await.map_err(string)?;
        assert_eq!(error["error_code"], "CURSOR_STALE");
        Ok(())
    }.await;
    for node in &mut nodes {
        node.stop().await;
    }
    result
}

#[tokio::test]
async fn scoped_retries_keep_defaults_through_concurrency_and_failover() -> Result<(), String> {
    if !can_bind_localhost() {
        return Ok(());
    }
    let ports = choose_unique_ports(3)?;
    let cluster = format!("klog_contract_append_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    let result = async {
        let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(40)).await?;
        let follower = nodes.iter().find(|node| node.node_id != leader).unwrap();
        let rpc = client(follower);
        let original = rpc.append_log(append_request()).await.map_err(string)?;
        let normalized = KLogAppendRequest {
            request_id: Some("  shared-key  ".into()),
            level: Some(klog::KLogLevel::Info),
            source: Some("  ".into()),
            attrs: Some(Default::default()),
            ..append_request()
        };
        assert_eq!(
            rpc.append_log(normalized).await.map_err(string)?.id,
            original.id
        );
        let mut requests = tokio::task::JoinSet::new();
        for index in 0..9 {
            let rpc = client(&nodes[index % 3]);
            requests.spawn(async move { rpc.append_log(append_request()).await });
        }
        while let Some(result) = requests.join_next().await {
            assert_eq!(result.map_err(string)?.map_err(string)?.id, original.id);
        }
        let changed = KLogAppendRequest {
            message: "conflicting content".into(),
            ..append_request()
        };
        let conflict = rpc.append_log(changed.clone()).await.unwrap_err();
        assert_eq!(conflict.error_code, KLogErrorCode::IdempotencyConflict);
        assert!(!conflict.retryable);
        let response = reqwest::Client::new()
            .post(format!(
                "http://127.0.0.1:{}/klog/data/append",
                follower.rpc_port
            ))
            .json(&changed)
            .send_signed()
            .await
            .map_err(string)?;
        assert_eq!(response.status().as_u16(), 409);
        let writer_signer = security::signer(&cluster, 1, 34);
        let writer_did = writer_signer.did().to_owned();
        let writer =
            KLogClient::from_daemon_addr(&format!("127.0.0.1:{}", follower.rpc_port), 9001)
                .with_signer(writer_signer, follower.node_id);
        let other = writer.append_log(append_request()).await.map_err(string)?;
        assert_ne!(other.id, original.id);
        let mut body = serde_json::to_value(append_request()).map_err(string)?;
        body["origin_did"] = writer_did.into();
        let response = reqwest::Client::new()
            .post(format!(
                "http://127.0.0.1:{}/klog/data/append",
                follower.rpc_port
            ))
            .json(&body)
            .send_signed()
            .await
            .map_err(string)?;
        assert_eq!(response.status().as_u16(), 200);
        assert_eq!(
            response
                .json::<KLogAppendResponse>()
                .await
                .map_err(string)?
                .id,
            original.id
        );
        let blank = rpc
            .append_log(KLogAppendRequest {
                request_id: Some("  ".into()),
                ..append_request()
            })
            .await
            .unwrap_err();
        assert_eq!(blank.error_code, KLogErrorCode::InvalidArgument);
        let reader = security::signer(&cluster, 1, 33);
        body["origin_did"] = reader.did().into();
        let response = reqwest::Client::new()
            .post(format!(
                "http://127.0.0.1:{}/klog/data/append",
                follower.inter_node_port
            ))
            .json(&body)
            .send_signed()
            .await
            .map_err(string)?;
        assert_eq!(response.status().as_u16(), 403);
        nodes
            .iter_mut()
            .find(|node| node.node_id == leader)
            .unwrap()
            .stop()
            .await;
        let remaining: Vec<_> = nodes
            .iter()
            .filter(|node| node.node_id != leader)
            .map(|node| node.port)
            .collect();
        wait_new_leader_on_ports(&remaining, leader, Duration::from_secs(40)).await?;
        let survivor = nodes.iter().find(|node| node.node_id != leader).unwrap();
        let rpc = client(survivor);
        assert_eq!(
            rpc.append_log(append_request()).await.map_err(string)?.id,
            original.id
        );
        assert_eq!(
            rpc.append_log(changed).await.unwrap_err().error_code,
            KLogErrorCode::IdempotencyConflict
        );
        let writer =
            KLogClient::from_daemon_addr(&format!("127.0.0.1:{}", survivor.rpc_port), 9001)
                .with_signer(security::signer(&cluster, 1, 34), survivor.node_id);
        assert_eq!(
            writer
                .append_log(append_request())
                .await
                .map_err(string)?
                .id,
            other.id
        );
        let logs = rpc
            .query_log(KLogQueryRequest {
                strong_read: Some(true),
                ..Default::default()
            })
            .await
            .map_err(string)?;
        assert_eq!(logs.items.len(), 2);
        Ok(())
    }
    .await;
    for node in &mut nodes {
        node.stop().await;
    }
    result
}
