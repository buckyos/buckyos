mod common;

use common::*;
use klog::auth::{KLogAccess, send_request};
use klog::health::{HEALTH_PATH, KLogHealthReport, READY_PATH};
use reqwest::StatusCode;
use std::time::Duration;
use tokio::time::{Instant, sleep};

async fn probe(node: &TestNode, path: &str) -> Result<(StatusCode, KLogHealthReport), String> {
    let response = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{}{path}", node.admin_port))
        .send_signed()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status();
    let report = response.json().await.map_err(|e| e.to_string())?;
    Ok((status, report))
}

async fn wait_ready(node: &TestNode, ready: bool) -> Result<KLogHealthReport, String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (status, report) = probe(node, READY_PATH).await?;
        if report.ready == Some(ready) {
            assert_eq!(
                status,
                if ready {
                    StatusCode::OK
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                }
            );
            return Ok(report);
        }
        if Instant::now() > deadline {
            return Err(format!("readiness did not become {ready}: {report:?}"));
        }
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn unjoined_node_is_live_but_refuses_business_traffic() -> Result<(), String> {
    let ports = choose_unique_ports(2)?;
    let cluster = format!("health_join_{}", ports[0]);
    let mut seed = spawn_node(1, ports[0], &cluster, true, &[], "voter").await?;
    let mut joiner = spawn_node(
        2,
        ports[1],
        &cluster,
        false,
        &["127.0.0.1:9".into()],
        "learner",
    )
    .await?;
    let (status, report) = probe(&joiner, HEALTH_PATH).await?;
    assert_eq!(status, StatusCode::OK);
    assert!(report.live);
    assert!(!report.local_ready);
    assert_eq!(report.ready, None);
    assert_eq!(report.reason.as_deref(), Some("not_joined"));
    wait_ready(&joiner, false).await?;
    let http = reqwest::Client::new();
    for port in [joiner.inter_node_port, joiner.rpc_port] {
        assert_eq!(
            http.get(format!("http://127.0.0.1:{port}/klog/data/query"))
                .send_signed()
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    wait_ready(&seed, true).await?;
    seed.stop().await;
    joiner.stop().await;
    Ok(())
}

#[tokio::test]
async fn readiness_tracks_quorum_loss_and_recovery_without_restarting_survivor()
-> Result<(), String> {
    let ports = choose_unique_ports(3)?;
    let cluster = format!("health_quorum_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(20)).await?;
    for node in &nodes {
        wait_ready(node, true).await?;
    }
    let survivor = nodes
        .iter()
        .position(|node| node.node_id == leader)
        .unwrap();
    let pid = nodes[survivor].child.id();
    for (index, node) in nodes.iter_mut().enumerate() {
        if index != survivor {
            node.stop().await;
        }
    }
    let report = wait_ready(&nodes[survivor], false).await?;
    assert!(report.live && report.local_ready);
    assert!(
        report
            .reason
            .as_ref()
            .is_some_and(|reason| reason.contains("quorum"))
    );
    assert_eq!(
        probe(&nodes[survivor], HEALTH_PATH).await?.0,
        StatusCode::OK
    );
    sleep(Duration::from_secs(2)).await;
    assert!(nodes[survivor].child.try_wait().unwrap().is_none());
    assert_eq!(nodes[survivor].child.id(), pid);
    for (index, node) in nodes.iter_mut().enumerate() {
        if index != survivor {
            restart_node(node).await?;
        }
    }
    for node in &nodes {
        wait_ready(node, true).await?;
    }
    append_log(
        &reqwest::Client::new(),
        nodes[survivor].rpc_port,
        "quorum-restored",
        None,
        None,
    )
    .await?;
    for node in &mut nodes {
        node.stop().await;
    }
    Ok(())
}

#[tokio::test]
async fn business_and_forward_cache_pressure_preserves_raft_and_admin() -> Result<(), String> {
    let ports = choose_unique_ports(3)?;
    let cluster = format!("health_pressure_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    for node in &mut nodes {
        let mut config: toml::Value =
            toml::from_str(&std::fs::read_to_string(&node.config_path).unwrap()).unwrap();
        for (lane, capacity, per_principal) in [("client", 3, 2), ("forward", 3, 3)] {
            config["security"]["replay"][lane]["capacity"] = toml::Value::Integer(capacity);
            config["security"]["replay"][lane]["per_principal"] =
                toml::Value::Integer(per_principal);
        }
        std::fs::write(&node.config_path, toml::to_string(&config).unwrap()).unwrap();
        restart_node(node).await?;
    }
    let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
    let target = nodes
        .iter()
        .position(|node| node.node_id == leader)
        .unwrap();
    for node in &nodes {
        wait_ready(node, true).await?;
    }
    let node = &nodes[target];
    let http = reqwest::Client::new();
    let reader = security::signer(&cluster, 1, 33);
    let base = format!("http://127.0.0.1:{}", node.rpc_port);
    let used = probe(node, HEALTH_PATH).await?.1.auth_cache[&KLogAccess::Client].used;
    for _ in 0..5 {
        assert_eq!(
            send_request(
                http.post(format!("{base}/klog/data/append"))
                    .json(&serde_json::json!({"message":"forbidden"})),
                Some(&reader),
                Some(leader)
            )
            .await
            .unwrap()
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            send_request(
                http.get(format!("http://127.0.0.1:{}{READY_PATH}", node.admin_port)),
                Some(&reader),
                Some(leader)
            )
            .await
            .unwrap()
            .status(),
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        probe(node, HEALTH_PATH).await?.1.auth_cache[&KLogAccess::Client].used,
        used
    );
    for _ in 0..2 {
        assert_eq!(
            send_request(
                http.get(format!("{base}/klog/data/query")),
                Some(&reader),
                Some(leader)
            )
            .await
            .unwrap()
            .status(),
            StatusCode::OK
        );
    }
    let response = send_request(
        http.get(format!("{base}/klog/data/query")),
        Some(&reader),
        Some(leader),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()["retry-after"], "1");
    let error: klog::error::KLogErrorEnvelope = response.json().await.unwrap();
    assert_eq!(error.error_code, klog::error::KLogErrorCode::Overloaded);
    assert!(error.retryable);
    let mut accepted = 0;
    for _ in 0..4 {
        let response = http
            .post(format!(
                "http://127.0.0.1:{}/klog/data/append",
                node.inter_node_port
            ))
            .json(&serde_json::json!({"message":"forward-under-pressure"}))
            .send_signed()
            .await
            .unwrap();
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            break;
        }
        assert_eq!(response.status(), StatusCode::OK);
        accepted += 1;
    }
    assert!(accepted > 0 && accepted < 4);
    let report = wait_ready(node, true).await?;
    assert_eq!(report.auth_cache[&KLogAccess::Client].used, 3);
    assert_eq!(report.auth_cache[&KLogAccess::Forward].used, 3);
    let committed = report.last_applied.unwrap().index;
    for other in nodes.iter().filter(|other| other.node_id != leader) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let report = wait_ready(other, true).await?;
            if report
                .last_applied
                .is_some_and(|log| log.index >= committed)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "replication stalled under cache pressure"
            );
            sleep(Duration::from_millis(100)).await;
        }
    }
    assert_eq!(
        fetch_cluster_state(&http, node.port).await?.current_leader,
        Some(leader)
    );
    for node in &mut nodes {
        node.stop().await;
    }
    Ok(())
}
