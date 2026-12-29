mod common;

use common::*;
use klog::health::{HEALTH_PATH, KLogHealthReport};
use klog::network::{KLogAppendRequest, KLogQueryRequest};
use std::time::{Duration, Instant};

fn string(error: impl std::fmt::Display) -> String {
    error.to_string()
}

async fn health(node: &TestNode) -> Result<KLogHealthReport, String> {
    reqwest::Client::new()
        .get(format!("http://127.0.0.1:{}{HEALTH_PATH}", node.admin_port))
        .send_signed()
        .await
        .map_err(string)?
        .error_for_status()
        .map_err(string)?
        .json()
        .await
        .map_err(string)
}

fn configure(node: &TestNode) -> Result<(), String> {
    let mut config: toml::Value =
        toml::from_str(&std::fs::read_to_string(&node.config_path).map_err(string)?)
            .map_err(string)?;
    config["storage"].as_table_mut().unwrap().insert(
        "snapshots".into(),
        toml::Value::Table(toml::map::Map::from_iter([
            ("max_snapshot_bytes".into(), (16_i64 * 1024 * 1024).into()),
            ("max_temporary_bytes".into(), (64_i64 * 1024 * 1024).into()),
        ])),
    );
    let raft = config
        .as_table_mut()
        .unwrap()
        .entry("raft".to_owned())
        .or_insert_with(|| toml::Value::Table(Default::default()))
        .as_table_mut()
        .unwrap();
    raft.insert("snapshot_policy".into(), "since_last:8".into());
    raft.insert("max_in_snapshot_log_to_keep".into(), 1.into());
    raft.insert("purge_batch_size".into(), 1.into());
    std::fs::write(&node.config_path, toml::to_string(&config).map_err(string)?).map_err(string)
}

fn request(id: u64) -> KLogAppendRequest {
    KLogAppendRequest {
        message: format!("snapshot-io-{id}-{}", "payload".repeat(128)),
        request_id: Some(format!("snapshot-io-{id}")),
        timestamp: None,
        node_id: None,
        level: None,
        source: None,
        attrs: None,
    }
}

#[tokio::test]
async fn snapshot_io_reclaims_restart_scratch_and_catches_up_a_purged_follower()
-> Result<(), String> {
    require_localhost()?;
    let ports = choose_unique_ports(3)?;
    let cluster = format!("snapshot_io_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    for node in &mut nodes {
        configure(node)?;
        restart_node_with_log_level(node, "info").await?;
    }
    let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
    let leader_index = nodes.iter().position(|n| n.node_id == leader).unwrap();
    let offline = nodes.iter().position(|n| n.node_id != leader).unwrap();
    let before = health(&nodes[offline])
        .await?
        .last_applied
        .map_or(0, |id| id.index);
    nodes[offline].stop().await;
    let rpc = security::rpc_client(&format!("127.0.0.1:{}", nodes[leader_index].rpc_port), 9001);
    let first = rpc.append_log(request(1)).await.map_err(string)?.id;
    for id in 2..=65 {
        rpc.append_log(request(id)).await.map_err(string)?;
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let status = health(&nodes[leader_index]).await?;
        if status.purged.is_some_and(|id| id.index > before) {
            break;
        }
        if Instant::now() > deadline {
            return Err(format!(
                "Leader did not purge beyond offline follower: {status:?}"
            ));
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let generation_root = nodes[offline]
        .data_dir
        .join("state_store.rocks/generations");
    let abandoned = generation_root.join("gen-00000000-0000-4000-8000-000000000002");
    std::fs::create_dir_all(&abandoned).map_err(string)?;
    std::fs::write(abandoned.join("partial"), b"unfinished candidate").map_err(string)?;
    let scratch = nodes[offline]
        .data_dir
        .join("state_store.rocks/.snapshot-work");
    let orphan = scratch.join("stage-00000000-0000-4000-8000-000000000001");
    std::fs::create_dir_all(&orphan).map_err(string)?;
    std::fs::write(orphan.join("partial"), b"unfinished backup").map_err(string)?;
    std::fs::write(scratch.join("keep"), b"unrelated").map_err(string)?;
    let snapshots = nodes[offline].data_dir.join("snapshots");
    let staged = snapshots.join(".snapshot_100_T1-N1_1_install_1_1");
    std::fs::write(&staged, b"unfinished snapshot").map_err(string)?;
    std::fs::write(snapshots.join("snapshot.temp"), b"unfinished receive").map_err(string)?;
    std::fs::write(snapshots.join("keep"), b"unrelated").map_err(string)?;
    restart_node(&mut nodes[offline]).await?;
    let local = security::rpc_client(&format!("127.0.0.1:{}", nodes[offline].rpc_port), 9002);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = health(&nodes[offline]).await?;
        let page = local
            .query_log(KLogQueryRequest {
                limit: Some(100),
                ..Default::default()
            })
            .await;
        if status.snapshot.is_some_and(|id| id.index > before)
            && page.is_ok_and(|page| page.items.len() == 65)
        {
            break;
        }
        if Instant::now() > deadline {
            return Err(format!(
                "Follower did not install snapshot and catch up: {status:?}"
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!abandoned.exists());
    let capacity: klog::capacity::KLogCapacityReport = reqwest::Client::new()
        .get(format!(
            "http://127.0.0.1:{}{}",
            nodes[offline].admin_port,
            klog::capacity::CAPACITY_PATH
        ))
        .send_signed()
        .await
        .map_err(string)?
        .error_for_status()
        .map_err(string)?
        .json()
        .await
        .map_err(string)?;
    let budget = capacity
        .snapshots
        .ok_or("missing snapshot resource report")?;
    assert_eq!(budget.limits.max_temporary_bytes, 64 * 1024 * 1024);
    assert!(budget.peak_reserved_bytes > 0);
    assert!(budget.peak_reserved_bytes <= budget.limits.max_temporary_bytes);
    assert!(!orphan.exists());
    assert!(!staged.exists());
    assert!(scratch.join("keep").exists());
    assert!(snapshots.join("keep").exists());
    assert_eq!(
        local.append_log(request(1)).await.map_err(string)?.id,
        first
    );
    for node in &mut nodes {
        node.stop().await;
    }
    let log = std::fs::read_to_string(nodes[leader_index].config_path.with_extension("daemon.log"))
        .map_err(string)?;
    for stage in [
        "checkpoint",
        "capture",
        "backup",
        "archive",
        "sync",
        "materialize",
        "publish",
        "cleanup",
    ] {
        assert!(
            log.contains(&format!("Snapshot build {stage}:")),
            "missing {stage} timing"
        );
    }
    for field in [
        "slot_wait_ms=",
        "mutation_wait_ms=",
        "dispatch_ms=",
        "mutation_hold_ms=",
        "elapsed_ms=",
        "total_ms=",
    ] {
        assert!(log.contains(field), "missing {field}");
    }
    Ok(())
}

#[tokio::test]
async fn snapshot_http_extractor_accepts_large_chunks_and_preserves_body_limit()
-> Result<(), String> {
    require_localhost()?;
    let port = choose_unique_ports(1)?[0];
    let cluster = format!("snapshot_http_{port}");
    let mut node = spawn_node(1, port, &cluster, true, &[], "voter").await?;
    wait_consistent_leader_on_ports(&[port], Duration::from_secs(20)).await?;
    let signer = security::signer(&cluster, 1, 1002);
    let url = format!("http://127.0.0.1:{port}/klog/install-snapshot");
    let http = reqwest::Client::new();
    let request = |size| {
        klog::network::RaftRequest::InstallSnapshot(openraft::raft::InstallSnapshotRequest {
            vote: openraft::Vote::new(0, 2),
            meta: openraft::SnapshotMeta {
                last_log_id: None,
                last_membership: Default::default(),
                snapshot_id: "body-limit-regression".into(),
            },
            offset: 0,
            data: vec![255; size],
            done: false,
        })
    };
    let overhead = request(0).serialize().map_err(string)?.len();
    let limit = 8 * 1024 * 1024;
    for body_size in [3 * 1024 * 1024 + overhead, limit] {
        let body = request(body_size - overhead).serialize().map_err(string)?;
        assert_eq!(body.len(), body_size);
        let response = klog::auth::send_request(
            http.post(&url)
                .header("Content-Type", "application/octet-stream")
                .body(body),
            Some(&signer),
            Some(1),
        )
        .await
        .map_err(|e| format!("body_size={body_size}: {e:?}"))?;
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let decoded =
            klog::network::RaftResponse::deserialize(&response.bytes().await.map_err(string)?)
                .map_err(string)?;
        let klog::network::RaftResponse::InstallSnapshot(reply) = decoded else {
            return Err("large snapshot chunk did not reach Raft".into());
        };
        assert!(reply.vote > openraft::Vote::new(0, 2));
    }
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(string)?;
    stream.write_all(format!("POST /klog/install-snapshot HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", limit + 1).as_bytes()).await.map_err(string)?;
    let mut response = [0_u8; 256];
    let size = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut response))
        .await
        .map_err(string)?
        .map_err(string)?;
    assert!(
        std::str::from_utf8(&response[..size])
            .map_err(string)?
            .starts_with("HTTP/1.1 413")
    );
    assert!(health(&node).await?.snapshot.is_none());
    node.stop().await;
    Ok(())
}
