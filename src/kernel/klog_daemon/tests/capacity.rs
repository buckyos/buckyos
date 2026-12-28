mod common;

use common::*;
use klog::auth::send_request;
use klog::error::KLogErrorCode;
use klog::health::{HEALTH_PATH, KLogHealthReport, READY_PATH};
use klog::network::*;
use klog::state_store::KLogMaintenanceState;
use std::time::{Duration, Instant};

fn string(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn client(node: &TestNode) -> klog::rpc::KLogClient {
    security::rpc_client(&format!("127.0.0.1:{}", node.rpc_port), 9001)
}

fn append(id: u64) -> KLogAppendRequest {
    KLogAppendRequest {
        message: format!("retention-{id}"),
        request_id: Some(format!("capacity-{id}")),
        timestamp: None,
        node_id: None,
        level: None,
        source: Some("capacity".into()),
        attrs: None,
    }
}

fn configure(node: &TestNode, pressured: bool, interval: i64) -> Result<(), String> {
    let mut config: toml::Value =
        toml::from_str(&std::fs::read_to_string(&node.config_path).map_err(string)?)
            .map_err(string)?;
    config["storage"]
        .as_table_mut()
        .unwrap()
        .insert("maintenance_interval_ms".into(), interval.into());
    config["storage"].as_table_mut().unwrap().insert(
        "disk".into(),
        toml::Value::Table(toml::map::Map::from_iter([
            (
                "min_free_bytes".into(),
                if pressured {
                    1_i64 << 60
                } else {
                    128 * 1024 * 1024
                }
                .into(),
            ),
            (
                "resume_free_bytes".into(),
                if pressured {
                    1_i64 << 61
                } else {
                    256 * 1024 * 1024
                }
                .into(),
            ),
        ])),
    );
    std::fs::write(&node.config_path, toml::to_string(&config).map_err(string)?).map_err(string)
}

async fn advance(
    node: &TestNode,
    through: u64,
    expected_target: u64,
) -> Result<reqwest::Response, String> {
    reqwest::Client::new()
        .post(format!(
            "http://127.0.0.1:{}/klog/admin/retention",
            node.admin_port
        ))
        .json(&KLogRetentionRequest {
            through,
            expected_target,
        })
        .send_signed()
        .await
        .map_err(string)
}

async fn wait_retained(node: &TestNode, expected: u64) -> Result<KLogMaintenanceState, String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let response = reqwest::Client::new()
            .get(format!(
                "http://127.0.0.1:{}/klog/admin/retention",
                node.admin_port
            ))
            .send_signed()
            .await
            .map_err(string)?;
        if response.status().is_success() {
            let status: KLogMaintenanceState = response.json().await.map_err(string)?;
            if status.retained_through == expected {
                return Ok(status);
            }
        }
        if Instant::now() >= deadline {
            return Err("Retention progress timed out".into());
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

#[tokio::test]
async fn retention_resumes_after_leader_loss_and_reports_removed_ranges() -> Result<(), String> {
    if !can_bind_localhost() {
        return Ok(());
    }
    let ports = choose_unique_ports(3)?;
    let cluster = format!("capacity_retention_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    for node in &mut nodes {
        configure(node, false, 60000)?;
        restart_node(node).await?;
    }
    let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
    let leader_index = nodes
        .iter()
        .position(|node| node.node_id == leader)
        .unwrap();
    let rpc = client(&nodes[leader_index]);
    let mut last = 0;
    let first = rpc.append_log(append(1)).await.map_err(string)?.id;
    for id in 2..=131 {
        last = rpc.append_log(append(id)).await.map_err(string)?.id;
    }
    let response = advance(&nodes[leader_index], last, 0).await?;
    assert_eq!(response.status().as_u16(), 200);
    let pending: KLogMaintenanceState = response.json().await.map_err(string)?;
    assert_eq!(pending.retained_through, 0);
    assert_eq!(pending.retention_target, last);
    nodes[leader_index].stop().await;
    for node in nodes.iter_mut().filter(|node| node.node_id != leader) {
        configure(node, false, 10)?;
        restart_node(node).await?;
    }
    let remaining: Vec<_> = nodes
        .iter()
        .filter(|node| node.node_id != leader)
        .map(|node| node.port)
        .collect();
    let next = wait_new_leader_on_ports(&remaining, leader, Duration::from_secs(40)).await?;
    let active = nodes.iter().find(|node| node.node_id == next).unwrap();
    let completed = wait_retained(active, last).await?;
    assert_eq!(completed.logs_removed, 131);
    assert_eq!(completed.last_log_id, last);
    assert_eq!(advance(active, last, 0).await?.status().as_u16(), 412);
    assert_eq!(
        advance(active, last + 1, last).await?.status().as_u16(),
        412
    );
    assert_eq!(advance(active, 0, last).await?.status().as_u16(), 412);
    let writer = security::signer(&cluster, 1, 34);
    let response = send_request(
        reqwest::Client::new()
            .post(format!(
                "http://127.0.0.1:{}/klog/admin/retention",
                active.admin_port
            ))
            .json(&KLogRetentionRequest {
                through: last,
                expected_target: last,
            }),
        Some(&writer),
        Some(next),
    )
    .await
    .map_err(string)?;
    assert_eq!(response.status().as_u16(), 403);
    let follower = nodes
        .iter()
        .find(|node| node.node_id != leader && node.node_id != next)
        .unwrap();
    let rpc = client(follower);
    let query = KLogQueryRequest {
        start_id: Some(first),
        strong_read: Some(true),
        ..Default::default()
    };
    let error = rpc.query_log(query.clone()).await.unwrap_err();
    assert_eq!(error.error_code, KLogErrorCode::LogTrimmed);
    assert!(!error.retryable);
    let response = reqwest::Client::new()
        .get(format!(
            "http://127.0.0.1:{}/klog/data/query",
            follower.rpc_port
        ))
        .query(&query)
        .send_signed()
        .await
        .map_err(string)?;
    assert_eq!(response.status().as_u16(), 410);
    let empty = rpc
        .query_log(KLogQueryRequest {
            strong_read: Some(true),
            ..Default::default()
        })
        .await
        .map_err(string)?;
    assert_eq!(empty.retained_through, last);
    assert!(empty.items.is_empty());
    assert_eq!(rpc.append_log(append(1)).await.map_err(string)?.id, first);
    assert!(rpc.append_log(append(999)).await.map_err(string)?.id > last);
    configure(&nodes[leader_index], false, 10)?;
    restart_node(&mut nodes[leader_index]).await?;
    wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
    for node in &mut nodes {
        node.stop().await;
    }
    Ok(())
}

#[tokio::test]
async fn low_disk_blocks_growth_but_keeps_replication_reads_and_retention() -> Result<(), String> {
    if !can_bind_localhost() {
        return Ok(());
    }
    let ports = choose_unique_ports(3)?;
    let cluster = format!("capacity_disk_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
    let leader_node = nodes.iter().find(|node| node.node_id == leader).unwrap();
    let id = client(leader_node)
        .append_log(append(1))
        .await
        .map_err(string)?
        .id;
    for node in &mut nodes {
        configure(node, true, 10)?;
        restart_node(node).await?;
    }
    let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
    for node in &nodes {
        let rpc = client(node);
        let error = rpc.append_log(append(2)).await.unwrap_err();
        assert_eq!(error.error_code, KLogErrorCode::InsufficientStorage);
        assert!(error.retryable);
        assert_eq!(
            rpc.put_meta(KLogMetaPutRequest {
                key: "k".into(),
                value: "v".into(),
                expected_revision: None
            })
            .await
            .unwrap_err()
            .error_code,
            KLogErrorCode::InsufficientStorage
        );
        rpc.delete_meta(KLogMetaDeleteRequest {
            key: "missing".into(),
            expected_revision: None,
        })
        .await
        .map_err(string)?;
        assert_eq!(
            rpc.query_log(KLogQueryRequest {
                strong_read: Some(true),
                ..Default::default()
            })
            .await
            .map_err(string)?
            .items
            .len(),
            1
        );
        for port in [node.rpc_port, node.inter_node_port] {
            let response = reqwest::Client::new()
                .post(format!("http://127.0.0.1:{port}/klog/data/append"))
                .json(&append(2))
                .send_signed()
                .await
                .map_err(string)?;
            assert_eq!(response.status().as_u16(), 507);
        }
        let health = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{}{HEALTH_PATH}", node.admin_port))
            .send_signed()
            .await
            .map_err(string)?;
        assert_eq!(health.status().as_u16(), 200);
        let health: KLogHealthReport = health.json().await.map_err(string)?;
        assert!(health.live && health.local_ready && health.disk.blocked && !health.write_ready);
        let ready = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{}{READY_PATH}", node.admin_port))
            .send_signed()
            .await
            .map_err(string)?;
        assert_eq!(ready.status().as_u16(), 503);
    }
    let active = nodes.iter().find(|node| node.node_id == leader).unwrap();
    assert_eq!(advance(active, id, 0).await?.status().as_u16(), 200);
    assert_eq!(wait_retained(active, id).await?.logs_removed, 1);
    for node in &mut nodes {
        assert!(node.child.try_wait().map_err(string)?.is_none());
        configure(node, false, 10)?;
        restart_node(node).await?;
    }
    let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
    let active = nodes.iter().find(|node| node.node_id == leader).unwrap();
    assert!(
        client(active)
            .append_log(append(2))
            .await
            .map_err(string)?
            .id
            > id
    );
    let ready = reqwest::Client::new()
        .get(format!(
            "http://127.0.0.1:{}{READY_PATH}",
            active.admin_port
        ))
        .send_signed()
        .await
        .map_err(string)?;
    assert_eq!(ready.status().as_u16(), 200);
    for node in &mut nodes {
        node.stop().await;
    }
    Ok(())
}
