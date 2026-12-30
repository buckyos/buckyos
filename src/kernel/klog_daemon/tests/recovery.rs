mod common;

use common::*;
use klog::auth::send_request;
use klog::network::{KLogAppendRequest, KLogQueryRequest};
use klog::recovery::{KLogRecoveryReport, RECOVERY_PATH, RecoveryExecutor};
use std::path::PathBuf;
use std::time::Duration;
use tokio::time::{Instant, sleep};

fn string(e: impl std::fmt::Display) -> String {
    e.to_string()
}

async fn recovery(node: &TestNode) -> Result<KLogRecoveryReport, String> {
    reqwest::Client::new()
        .get(format!(
            "http://127.0.0.1:{}{RECOVERY_PATH}",
            node.admin_port
        ))
        .send_signed()
        .await
        .map_err(string)?
        .error_for_status()
        .map_err(string)?
        .json()
        .await
        .map_err(string)
}

async fn wait_recovery(
    node: &TestNode,
    predicate: impl Fn(&KLogRecoveryReport) -> bool,
) -> Result<KLogRecoveryReport, String> {
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        let report = recovery(node).await?;
        if predicate(&report) {
            return Ok(report);
        }
        if Instant::now() > deadline {
            return Err(format!("Recovery condition not reached: {report:?}"));
        }
        sleep(Duration::from_millis(100)).await;
    }
}

struct AdminFile(PathBuf);

impl AdminFile {
    fn new(node: &TestNode, cluster: &str, key: usize) -> Result<Self, String> {
        let path = unique_tmp_path("admin.toml");
        security::write_admin_config(
            &path,
            &format!("http://127.0.0.1:{}", node.admin_port),
            node.node_id,
            cluster,
            key,
        )?;
        Ok(Self(path))
    }

    async fn run(&self, args: &[&str]) -> Result<serde_json::Value, String> {
        let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_klog_daemon"))
            .args(["admin", "--config"])
            .arg(&self.0)
            .args(args)
            .kill_on_drop(true)
            .output()
            .await
            .map_err(string)?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        serde_json::from_slice(&output.stdout).map_err(string)
    }
}

impl Drop for AdminFile {
    fn drop(&mut self) {
        if keep_test_data() {
            return;
        }
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(self.0.with_extension("pem"));
    }
}

fn request(id: u64) -> KLogAppendRequest {
    KLogAppendRequest {
        message: format!("recovery-{id}"),
        request_id: Some(format!("recovery-{id}")),
        timestamp: None,
        node_id: None,
        level: None,
        source: None,
        attrs: None,
    }
}

#[tokio::test]
async fn interrupted_learner_recovery_requires_authorized_current_plan() -> Result<(), String> {
    let ports = choose_unique_ports(3)?;
    let cluster = format!("recovery_join_{}", ports[0]);
    let mut first = spawn_node(1, ports[0], &cluster, true, &[], "voter").await?;
    wait_single_node_leader(ports[0], 1, Duration::from_secs(20)).await?;
    let mut second = spawn_node(
        2,
        ports[1],
        &cluster,
        false,
        &[format!("127.0.0.1:{}", ports[0])],
        "learner",
    )
    .await?;
    wait_recovery(&first, |r| r.learners.contains(&2) && r.membership_stable).await?;
    wait_recovery(&second, |r| {
        r.learners.contains(&2) && r.membership_stable && r.health.local_ready
    })
    .await?;
    let config = std::fs::read_to_string(&second.config_path).map_err(string)?;
    std::fs::write(
        &second.config_path,
        config.replace("target_role = \"learner\"", "target_role = \"voter\""),
    )
    .map_err(string)?;
    restart_node(&mut second).await?;
    sleep(Duration::from_secs(2)).await;
    let learner = recovery(&second).await?;
    assert!(learner.learners.contains(&2));
    assert!(
        learner
            .actions
            .iter()
            .any(|a| a.code == "review_learner_role"
                && a.executor == RecoveryExecutor::Administrator)
    );
    let admin = AdminFile::new(&first, &cluster, 0)?;
    for key in [33, 1001] {
        let denied = AdminFile::new(&first, &cluster, key)?
            .run(&["status"])
            .await
            .unwrap_err();
        assert!(denied.contains("403"), "{denied}");
    }
    let plan = admin.run(&["promote", "--node-id", "2"]).await?;
    assert_eq!(plan["outcome"], "plan_only");
    assert_eq!(recovery(&first).await?.voter_groups[0].len(), 1);
    let version = plan["plan"]["expected_membership"].as_u64().unwrap();
    let http = reqwest::Client::new();
    let response = http.post(format!("http://127.0.0.1:{}/klog/admin/add-learner?node_id=3&addr=127.0.0.1&port={}&blocking=false", first.admin_port, ports[2]))
        .send_signed().await.map_err(string)?;
    assert!(
        response.status().is_success(),
        "{}",
        response.text().await.unwrap()
    );
    wait_recovery(&first, |r| r.membership_stable && r.learners.contains(&3)).await?;
    let error = admin
        .run(&[
            "promote",
            "--node-id",
            "2",
            "--apply",
            "--expected-membership",
            &version.to_string(),
        ])
        .await
        .unwrap_err();
    assert!(error.contains("Stale membership"), "{error}");
    let response = http
        .post(format!(
            "http://127.0.0.1:{}/klog/admin/remove-learner?node_id=3&expected_membership={version}",
            first.admin_port
        ))
        .send_signed()
        .await
        .map_err(string)?;
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    assert!(recovery(&first).await?.learners.contains(&3));
    let response = http.post(format!("http://127.0.0.1:{}/klog/admin/promote-learner?node_id=2&expected_membership={version}", first.admin_port)).send_signed().await.map_err(string)?;
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);

    let report = wait_recovery(&first, |r| {
        r.health
            .replication
            .as_ref()
            .and_then(|p| p.get(&2))
            .copied()
            .flatten()
            >= r.health.last_applied.map(|id| id.index)
    })
    .await?;
    let committed = admin
        .run(&[
            "promote",
            "--node-id",
            "2",
            "--apply",
            "--expected-membership",
            &report.membership_version.unwrap().to_string(),
        ])
        .await?;
    assert_eq!(committed["outcome"], "committed");
    wait_cluster_membership(&ports[..2], &[1, 2], &[3], Duration::from_secs(20)).await?;
    let report = recovery(&first).await?;
    let proxy = common::fault_proxy::LostResponseProxy::start(first.admin_port).await?;
    let dropped = AdminFile::new(&first, &cluster, 0)?;
    let config = std::fs::read_to_string(&dropped.0).map_err(string)?;
    std::fs::write(
        &dropped.0,
        config.replace(
            &format!("http://127.0.0.1:{}", first.admin_port),
            &format!("http://127.0.0.1:{}", proxy.port),
        ),
    )
    .map_err(string)?;
    let error = dropped
        .run(&[
            "remove-learner",
            "--node-id",
            "3",
            "--apply",
            "--expected-membership",
            &report.membership_version.unwrap().to_string(),
        ])
        .await
        .unwrap_err();
    assert!(error.contains("outcome unknown"), "{error}");
    assert_eq!(proxy.posts.load(std::sync::atomic::Ordering::SeqCst), 1);
    wait_cluster_voters(&ports[..2], &[1, 2], Duration::from_secs(20)).await?;
    assert!(
        !admin.run(&["status"]).await?["nodes"]
            .as_object()
            .unwrap()
            .contains_key("3")
    );
    first.stop().await;
    second.stop().await;
    Ok(())
}

#[tokio::test]
async fn replacement_preserves_data_and_removed_node_does_not_rejoin() -> Result<(), String> {
    let ports = choose_unique_ports(4)?;
    let cluster = format!("recovery_replace_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    let leader = wait_consistent_leader_on_ports(&ports[..3], Duration::from_secs(25)).await?;
    let leader_idx = nodes.iter().position(|n| n.node_id == leader).unwrap();
    let old_idx = nodes.iter().position(|n| n.node_id != leader).unwrap();
    let old_id = nodes[old_idx].node_id;
    let rpc = security::rpc_client(&format!("127.0.0.1:{}", nodes[leader_idx].rpc_port), 9100);
    let original = rpc.append_log(request(1)).await.map_err(string)?.id;
    nodes[old_idx].stop().await;
    nodes.push(
        spawn_node(
            4,
            ports[3],
            &cluster,
            false,
            &[format!("127.0.0.1:{}", nodes[leader_idx].port)],
            "learner",
        )
        .await?,
    );
    let report = wait_recovery(&nodes[leader_idx], |r| {
        r.membership_stable
            && r.learners.contains(&4)
            && r.health
                .replication
                .as_ref()
                .and_then(|p| p.get(&4))
                .copied()
                .flatten()
                >= r.health.last_applied.map(|id| id.index)
    })
    .await?;
    let admin = AdminFile::new(&nodes[leader_idx], &cluster, 0)?;
    let plan = admin
        .run(&[
            "replace",
            "--old-node-id",
            &old_id.to_string(),
            "--new-node-id",
            "4",
        ])
        .await?;
    assert_eq!(plan["plan"]["quorum_before"], 2);
    assert_eq!(plan["plan"]["quorum_after"], 2);
    assert_eq!(plan["plan"]["retained_as_learner"], old_id);
    assert!(recovery(&nodes[leader_idx]).await?.voter_groups[0].contains(&old_id));
    admin
        .run(&[
            "replace",
            "--old-node-id",
            &old_id.to_string(),
            "--new-node-id",
            "4",
            "--apply",
            "--expected-membership",
            &report.membership_version.unwrap().to_string(),
        ])
        .await?;
    let changed = wait_recovery(&nodes[leader_idx], |r| {
        r.membership_stable && r.voter_groups[0].contains(&4) && r.learners.contains(&old_id)
    })
    .await?;
    assert_eq!(changed.voter_groups[0].len(), 3);
    let local = security::rpc_client(&format!("127.0.0.1:{}", nodes[3].rpc_port), 9101);
    assert_eq!(
        local
            .query_log(KLogQueryRequest::default())
            .await
            .map_err(string)?
            .items[0]
            .id,
        original
    );
    assert_eq!(
        local.append_log(request(1)).await.map_err(string)?.id,
        original
    );
    assert!(local.append_log(request(2)).await.map_err(string)?.id > original);
    admin
        .run(&[
            "remove-learner",
            "--node-id",
            &old_id.to_string(),
            "--apply",
            "--expected-membership",
            &changed.membership_version.unwrap().to_string(),
        ])
        .await?;
    restart_node(&mut nodes[old_idx]).await?;
    sleep(Duration::from_secs(2)).await;
    assert!(
        !recovery(&nodes[leader_idx])
            .await?
            .nodes
            .contains_key(&old_id)
    );
    for node in &mut nodes {
        node.stop().await;
    }
    Ok(())
}

#[tokio::test]
async fn transport_partition_heals_without_restart_bootstrap_or_membership_change()
-> Result<(), String> {
    use common::fault_proxy::RaftProxy;
    let ports = choose_unique_ports(6)?;
    let cluster = format!("recovery_partition_{}", ports[0]);
    let mut proxies = Vec::new();
    for i in 0..3 {
        proxies.push(RaftProxy::start(ports[i + 3], ports[i]).await?);
    }
    let mut nodes = Vec::new();
    nodes.push(spawn_node_with_raft_proxy(1, ports[0], &cluster, true, &[], ports[3]).await?);
    wait_single_node_leader(ports[0], 1, Duration::from_secs(20)).await?;
    for i in 1..3 {
        nodes.push(
            spawn_node_with_raft_proxy(
                i as u64 + 1,
                ports[i],
                &cluster,
                false,
                &[format!("127.0.0.1:{}", ports[0])],
                ports[i + 3],
            )
            .await?,
        );
    }
    wait_cluster_voters(&ports[..3], &[1, 2, 3], Duration::from_secs(25)).await?;
    let leader = wait_consistent_leader_on_ports(&ports[..3], Duration::from_secs(25)).await?;
    let leader_idx = nodes.iter().position(|n| n.node_id == leader).unwrap();
    let before = recovery(&nodes[leader_idx]).await?;
    let identities: Vec<_> = nodes
        .iter()
        .map(|n| std::fs::read(n.data_dir.join("identity.json")).unwrap())
        .collect();
    let pids: Vec<_> = nodes.iter().map(|n| n.child.id()).collect();
    let rpc = security::rpc_client(&format!("127.0.0.1:{}", nodes[leader_idx].rpc_port), 9200)
        .with_timeout(Duration::from_secs(2));
    let first = rpc.append_log(request(1)).await.map_err(string)?.id;
    for proxy in &proxies {
        proxy.set_enabled(false);
    }
    sleep(Duration::from_secs(2)).await;
    for node in &nodes {
        let report = wait_recovery(node, |r| !r.leader_quorum_confirmed).await?;
        assert!(report.health.live);
        assert_eq!(report.membership_version, before.membership_version);
        assert_eq!(report.required_quorums, vec![2]);
    }
    assert!(rpc.append_log(request(2)).await.is_err());
    let denied = AdminFile::new(&nodes[leader_idx], &cluster, 0)?
        .run(&["replace", "--old-node-id", "2", "--new-node-id", "4"])
        .await
        .unwrap_err();
    assert!(denied.contains("confirmed quorum"), "{denied}");
    for proxy in &proxies {
        proxy.set_enabled(true);
    }
    let new_leader = wait_consistent_leader_on_ports(&ports[..3], Duration::from_secs(30)).await?;
    let new_idx = nodes.iter().position(|n| n.node_id == new_leader).unwrap();
    wait_recovery(&nodes[new_idx], |r| r.leader_quorum_confirmed).await?;
    let writer = security::rpc_client(&format!("127.0.0.1:{}", nodes[new_idx].rpc_port), 9201);
    let retried = writer.append_log(request(2)).await.map_err(string)?.id;
    assert!(retried > first);
    for (i, node) in nodes.iter().enumerate() {
        assert_eq!(node.child.id(), pids[i]);
        assert_eq!(
            std::fs::read(node.data_dir.join("identity.json")).unwrap(),
            identities[i]
        );
        assert_eq!(
            recovery(node).await?.membership_version,
            before.membership_version
        );
        let local = security::rpc_client(&format!("127.0.0.1:{}", node.rpc_port), 9300 + i as u64);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let page = local
                .query_log(KLogQueryRequest::default())
                .await
                .map_err(string)?;
            if page.items.len() == 2 {
                assert_eq!(
                    page.items.iter().map(|v| v.id).collect::<Vec<_>>(),
                    vec![first, retried]
                );
                break;
            }
            assert!(Instant::now() < deadline, "local follower did not catch up");
            sleep(Duration::from_millis(100)).await;
        }
    }
    let response = send_request(
        reqwest::Client::new().get(format!(
            "http://127.0.0.1:{}{RECOVERY_PATH}",
            nodes[new_idx].inter_node_port
        )),
        Some(&security::signer(&cluster, 1, 0)),
        Some(new_leader),
    )
    .await
    .map_err(string)?;
    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
    for node in &mut nodes {
        node.stop().await;
    }
    Ok(())
}

#[tokio::test]
async fn disk_pressure_diagnosis_keeps_quorum_separate_from_write_readiness() -> Result<(), String>
{
    let port = choose_unique_ports(1)?[0];
    let cluster = format!("recovery_disk_{port}");
    let mut node = spawn_node(1, port, &cluster, true, &[], "voter").await?;
    wait_single_node_leader(port, 1, Duration::from_secs(20)).await?;
    let mut cfg: toml::Value =
        toml::from_str(&std::fs::read_to_string(&node.config_path).map_err(string)?)
            .map_err(string)?;
    cfg["storage"].as_table_mut().unwrap().insert(
        "disk".into(),
        toml::Value::Table(toml::map::Map::from_iter([
            ("min_free_bytes".into(), (1_i64 << 60).into()),
            ("resume_free_bytes".into(), (1_i64 << 61).into()),
        ])),
    );
    std::fs::write(&node.config_path, toml::to_string(&cfg).map_err(string)?).map_err(string)?;
    restart_node(&mut node).await?;
    let report = wait_recovery(&node, |r| r.leader_quorum_confirmed).await?;
    assert!(report.health.disk.blocked);
    assert!(!report.health.write_ready);
    assert!(report.actions.iter().any(
        |a| a.code == "restore_disk_capacity" && a.executor == RecoveryExecutor::Administrator
    ));
    assert!(
        report
            .actions
            .iter()
            .any(|a| a.code == "replicate" && a.executor == RecoveryExecutor::Automatic)
    );
    let response = reqwest::Client::new()
        .get(format!(
            "http://127.0.0.1:{}/klog/admin/ready",
            node.admin_port
        ))
        .send_signed()
        .await
        .map_err(string)?;
    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    node.stop().await;
    Ok(())
}
