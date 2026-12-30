mod common;
#[path = "membership_pressure/support.rs"]
mod support;
#[path = "membership_pressure/transitions.rs"]
mod transitions;

use common::*;
use klog::health::{HEALTH_PATH, KLogHealthReport, READY_PATH};
use klog::recovery::{KLogRecoveryReport, RECOVERY_PATH};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Write;
use std::time::{Duration, Instant};

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

async fn report<T: serde::de::DeserializeOwned>(node: &TestNode, path: &str) -> Result<T, String> {
    reqwest::Client::new()
        .get(format!("http://127.0.0.1:{}{path}", node.admin_port))
        .timeout(Duration::from_secs(2))
        .send_signed()
        .await
        .map_err(error)?
        .json()
        .await
        .map_err(error)
}
async fn recovery(node: &TestNode) -> Result<KLogRecoveryReport, String> {
    report(node, RECOVERY_PATH).await
}
async fn health(node: &TestNode) -> Result<KLogHealthReport, String> {
    report(node, HEALTH_PATH).await
}

struct Evidence(std::sync::Mutex<std::fs::File>);
impl Evidence {
    fn write(&self, phase: &str, value: Value) -> Result<(), String> {
        let mut f = self.0.lock().unwrap();
        serde_json::to_writer(&mut *f, &json!({"phase":phase,"value":value})).map_err(error)?;
        f.write_all(b"\n").and_then(|()| f.flush()).map_err(error)
    }
}

fn groups() -> Vec<BTreeSet<u64>> {
    vec![[1, 2, 3].into(), [1, 2, 3, 4, 5].into()]
}
fn quorum(groups: &[BTreeSet<u64>], live: &BTreeSet<u64>) -> bool {
    !groups.is_empty()
        && groups
            .iter()
            .all(|group| group.intersection(live).count() > group.len() / 2)
}

async fn wait_joint(node: &TestNode, applied: bool) -> Result<KLogRecoveryReport, String> {
    wait_joint_for(node, &groups(), applied).await
}

async fn wait_joint_for(
    node: &TestNode,
    groups: &[BTreeSet<u64>],
    applied: bool,
) -> Result<KLogRecoveryReport, String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let r = recovery(node).await?;
        if r.voter_groups == groups
            && !r.membership_stable
            && r.required_quorums == groups.iter().map(|g| g.len() / 2 + 1).collect::<Vec<_>>()
            && r.health
                .last_applied
                .map(|id| id.index)
                .zip(r.membership_version)
                .is_some_and(|(a, m)| (a >= m) == applied)
        {
            return Ok(r);
        }
        if Instant::now() >= deadline {
            return Err(format!("joint/applied={applied} not observed: {r:?}"));
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn change(node: &TestNode, version: u64, voters: &str) -> Result<(u16, String), String> {
    let r = reqwest::Client::new()
        .post(format!(
            "http://127.0.0.1:{}/klog/admin/change-membership",
            node.admin_port
        ))
        .query(&[
            ("expected_membership", version.to_string()),
            ("voters", voters.to_string()),
            ("retain", "true".into()),
        ])
        .timeout(Duration::from_secs(7))
        .send_signed()
        .await
        .map_err(error)?;
    Ok((r.status().as_u16(), r.text().await.map_err(error)?))
}

#[test]
fn joint_quorum_requires_majority_of_each_group() {
    assert!(!quorum(&groups(), &[1, 2].into()));
    assert!(!quorum(&groups(), &[1, 4, 5].into()));
    assert!(quorum(&groups(), &[1, 2, 4].into()));
    assert!(!quorum(&[], &[1, 2, 3].into()));
}

#[tokio::test]
async fn joint_membership_resumes_after_restart_and_leader_loss_under_pressure()
-> Result<(), String> {
    require_localhost()?;
    let root = unique_tmp_path("membership_pressure");
    std::fs::create_dir_all(&root).map_err(error)?;
    let evidence = Evidence(std::sync::Mutex::new(
        std::fs::File::create(root.join("membership-events.jsonl")).map_err(error)?,
    ));
    let ports = choose_unique_ports(6)?;
    let proxy =
        common::fault_proxy::RaftProxy::start_throttled(ports[5], ports[4], Duration::ZERO).await?;
    let cluster = format!("membership_pressure_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    nodes.push(
        spawn_node(
            4,
            ports[3],
            &cluster,
            false,
            &[format!("127.0.0.1:{}", ports[0])],
            "learner",
        )
        .await?,
    );
    nodes.push(
        spawn_learner_with_raft_proxy(
            5,
            ports[4],
            &cluster,
            false,
            &[format!("127.0.0.1:{}", ports[0])],
            ports[5],
        )
        .await?,
    );
    let ports = &ports[..5];
    wait_cluster_membership(ports, &[1, 2, 3], &[4, 5], Duration::from_secs(30)).await?;
    for node in &mut nodes {
        node.stop().await;
        support::configure(node)?;
    }
    for node in &mut nodes {
        restart_node(node).await?;
    }
    wait_cluster_membership(ports, &[1, 2, 3], &[4, 5], Duration::from_secs(30)).await?;
    let id = wait_consistent_leader_on_ports(&ports[..3], Duration::from_secs(30)).await?;
    let leader = nodes.iter().position(|n| n.node_id == id).unwrap();
    let others: Vec<_> = (0..3).filter(|n| *n != leader).collect();
    let survivor = others[0];
    let offline = others[1];
    let mut ledger = Vec::new();
    support::append(&nodes[leader], &mut ledger, 48).await?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let h = health(&nodes[leader]).await?;
        if nodes.iter().filter(|n| n.node_id != id).all(|n| {
            h.replication
                .as_ref()
                .and_then(|r| r.get(&n.node_id))
                .and_then(|n| *n)
                >= h.last_applied.map(|id| id.index)
        }) {
            break;
        }
        if Instant::now() > deadline {
            return Err("replicas did not catch up before membership fault injection".into());
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let pressure = support::Pressure::start(&nodes[survivor], &cluster);
    pressure.saturated().await?;
    support::probe(&nodes[survivor], &evidence, "pressure-before-joint").await?;
    let before = recovery(&nodes[leader]).await?;
    evidence.write(
        "stable-before",
        serde_json::to_value(&before).map_err(error)?,
    )?;
    for index in [offline, 3, 4] {
        nodes[index].stop().await;
    }
    proxy.set_delay(Duration::from_millis(4));
    let port = nodes[leader].admin_port;
    let version = before.membership_version.unwrap();
    let pending = tokio::spawn(async move {
        reqwest::Client::new()
            .post(format!(
                "http://127.0.0.1:{port}/klog/admin/change-membership"
            ))
            .query(&[
                ("voters", "1,2,3,4,5".to_string()),
                ("expected_membership", version.to_string()),
            ])
            .timeout(Duration::from_secs(7))
            .send_signed()
            .await
    });
    let joint = wait_joint(&nodes[leader], false).await?;
    let offline_log_upper_bound = joint
        .membership_version
        .unwrap()
        .checked_sub(1)
        .ok_or("joint membership has no preceding log position")?;
    evidence.write(
        "joint-old-majority-only",
        serde_json::to_value(&joint).map_err(error)?,
    )?;
    assert!(!joint.leader_quorum_confirmed);
    assert!(!quorum(
        &joint.voter_groups,
        &[nodes[leader].node_id, nodes[survivor].node_id].into()
    ));
    let replicated = wait_joint(&nodes[survivor], false).await?;
    assert_eq!(replicated.membership_version, joint.membership_version);
    evidence.write(
        "joint-before-follower-restart",
        serde_json::to_value(&replicated).map_err(error)?,
    )?;
    support::probe(&nodes[survivor], &evidence, "old-majority-control").await?;
    let unavailable: KLogHealthReport = report(&nodes[leader], READY_PATH).await?;
    assert_eq!(unavailable.ready, Some(false));
    support::strong_read_refused(&nodes[leader]).await?;
    restart_node(&mut nodes[survivor]).await?;
    let restored = wait_joint(&nodes[survivor], false).await?;
    assert_eq!(restored.membership_version, joint.membership_version);
    evidence.write(
        "joint-after-follower-restart",
        serde_json::to_value(&restored).map_err(error)?,
    )?;
    nodes[leader].stop().await;
    let response = pending.await.map_err(error)?;
    if let Ok(response) = response {
        assert!(!response.status().is_success());
    }
    for index in [offline, 3] {
        restart_node(&mut nodes[index]).await?;
    }
    let active = [ports[survivor], ports[offline], ports[3]];
    let deadline = Instant::now() + Duration::from_secs(20);
    let next = loop {
        let elected = wait_consistent_leader_on_ports(
            &active,
            deadline.saturating_duration_since(Instant::now()),
        )
        .await?;
        if elected != id {
            let index = nodes.iter().position(|n| n.node_id == elected).unwrap();
            let h = health(&nodes[index]).await?;
            if h.server_state == "Leader" && h.current_term > before.health.current_term {
                break index;
            }
        }
        if Instant::now() >= deadline {
            return Err("replacement leader was not observed".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let committed = wait_joint(&nodes[next], true).await?;
    evidence.write(
        "joint-after-leader-loss",
        serde_json::to_value(&committed).map_err(error)?,
    )?;
    assert!(committed.leader_quorum_confirmed);
    assert!(quorum(
        &committed.voter_groups,
        &[nodes[survivor].node_id, nodes[offline].node_id, 4].into()
    ));
    let ready: KLogHealthReport = report(&nodes[next], READY_PATH).await?;
    assert_eq!(ready.ready, Some(true));
    assert!(
        committed
            .actions
            .iter()
            .any(|a| a.code == "review_joint_membership")
    );
    pressure.saturated().await?;
    support::append(&nodes[next], &mut ledger, 48).await?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let h = health(&nodes[next]).await?;
        if h.purged
            .is_some_and(|id| id.index > offline_log_upper_bound)
        {
            break;
        }
        if Instant::now() > deadline {
            return Err("leader did not purge beyond offline follower".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    restart_node(&mut nodes[4]).await?;
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut throttled = true;
    let mut overlap: Option<(u64, u64, u64)> = None;
    let mut overlap_verified = false;
    loop {
        let h = health(&nodes[4]).await?;
        let c = support::capacity(&nodes[4]).await?;
        let used = c.snapshots.as_ref().unwrap().reserved_bytes;
        let stats = pressure.stats();
        let files = support::snapshot_files(&nodes[4])?;
        if files.receiving
            && used > files.published_bytes
            && h.snapshot
                .is_none_or(|id| id.index <= offline_log_upper_bound)
        {
            if let Some(before) = overlap {
                overlap_verified |= stats[0].cache_rejected > before.0
                    && stats[1].cache_rejected > before.1
                    && stats[2].scan_rejected > before.2;
            } else {
                overlap = Some((
                    stats[0].cache_rejected,
                    stats[1].cache_rejected,
                    stats[2].scan_rejected,
                ));
            }
            support::probe(&nodes[next], &evidence, "joint-snapshot-pressure").await?;
        }
        if throttled
            && h.snapshot
                .is_some_and(|id| id.index > offline_log_upper_bound)
        {
            proxy.set_delay(Duration::ZERO);
            throttled = false;
            evidence.write(
                "joint-snapshot-arrived",
                serde_json::to_value(&h).map_err(error)?,
            )?;
        }
        if h.snapshot
            .is_some_and(|id| id.index > offline_log_upper_bound)
            && h.last_applied >= health(&nodes[next]).await?.last_applied
        {
            evidence.write("joint-snapshot-installed",json!({"offline_log_upper_bound":offline_log_upper_bound,"health":h,"capacity":c,"overlap_verified":overlap_verified,"load":stats}))?;
            break;
        }
        if Instant::now() > deadline {
            return Err(format!("joint snapshot catchup timed out: {h:?}"));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        overlap_verified,
        "snapshot receive and query/cache pressure did not overlap"
    );
    let restored_joint = wait_joint(&nodes[4], true).await?;
    assert_eq!(
        restored_joint.membership_version,
        committed.membership_version
    );
    evidence.write(
        "snapshot-membership-restored",
        serde_json::to_value(&restored_joint).map_err(error)?,
    )?;
    let other_old = if next == survivor { offline } else { survivor };
    nodes[other_old].stop().await;
    let active_old = if other_old == survivor {
        offline
    } else {
        survivor
    };
    assert!(!quorum(
        &groups(),
        &[nodes[active_old].node_id, 4, 5].into()
    ));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let r = recovery(&nodes[next]).await?;
        if !r.leader_quorum_confirmed {
            evidence.write(
                "joint-new-majority-only",
                serde_json::to_value(&r).map_err(error)?,
            )?;
            break;
        }
        if Instant::now() > deadline {
            return Err("new-only majority incorrectly has quorum".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    support::probe(&nodes[next], &evidence, "new-majority-control").await?;
    let unavailable: KLogHealthReport = report(&nodes[next], READY_PATH).await?;
    assert_eq!(unavailable.ready, Some(false));
    support::strong_read_refused(&nodes[next]).await?;
    let refused = change(
        &nodes[next],
        committed.membership_version.unwrap(),
        "1,2,3,4,5",
    )
    .await?;
    assert_ne!(refused.0, 200);
    restart_node(&mut nodes[other_old]).await?;
    let active = [ports[survivor], ports[offline], ports[3], ports[4]];
    let elected = wait_consistent_leader_on_ports(&active, Duration::from_secs(20)).await?;
    let next = nodes.iter().position(|n| n.node_id == elected).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let committed = loop {
        let r = wait_joint(&nodes[next], true).await?;
        if r.leader_quorum_confirmed {
            break r;
        }
        if Instant::now() > deadline {
            return Err("joint quorum did not recover".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    for (version, target) in [
        (version, "1,2,3,4,5"),
        (committed.membership_version.unwrap(), "1,2,3"),
    ] {
        let (status, body) = change(&nodes[next], version, target).await?;
        assert_eq!(status, 409, "{body}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).map_err(error)?["error_code"],
            "VERSION_CONFLICT"
        );
    }
    let admin_path = root.join("admin.toml");
    security::write_admin_config(
        &admin_path,
        &format!("http://127.0.0.1:{}", nodes[next].admin_port),
        nodes[next].node_id,
        &cluster,
        0,
    )?;
    let plan = support::cli(&admin_path, &["resume-membership"]).await?;
    assert!(plan.0, "{}", plan.2);
    evidence.write("resume-plan", plan.1.clone())?;
    assert_eq!(plan.1["plan"]["voter_groups_before"], json!(groups()));
    assert_eq!(plan.1["plan"]["required_quorums_before"], json!([2, 3]));
    assert_eq!(
        recovery(&nodes[next]).await?.membership_version,
        committed.membership_version
    );
    let stale = support::cli(
        &admin_path,
        &[
            "resume-membership",
            "--apply",
            "--expected-membership",
            &version.to_string(),
        ],
    )
    .await?;
    assert!(!stale.0 && stale.2.contains("Stale membership"));
    let expected = committed.membership_version.unwrap().to_string();
    let applied = support::cli(
        &admin_path,
        &[
            "resume-membership",
            "--apply",
            "--expected-membership",
            &expected,
        ],
    )
    .await?;
    assert!(applied.0, "{}", applied.2);
    evidence.write("resumed", applied.1)?;
    assert!(
        !support::cli(
            &admin_path,
            &[
                "resume-membership",
                "--apply",
                "--expected-membership",
                &expected
            ]
        )
        .await?
        .0
    );
    restart_node(&mut nodes[leader]).await?;
    wait_cluster_membership(ports, &[1, 2, 3, 4, 5], &[], Duration::from_secs(30)).await?;
    let stats = pressure.stop().await;
    for s in &stats {
        assert!(s.unexpected.is_none(), "{:?}", s.unexpected);
    }
    evidence.write("pressure-stopped", json!(stats))?;
    support::append(&nodes[next], &mut ledger, 1).await?;
    let applied = health(&nodes[next]).await?.last_applied;
    for node in &nodes {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let h = health(node).await?;
            if h.local_ready && h.last_applied >= applied {
                break;
            }
            if Instant::now() > deadline {
                return Err(format!("uniform membership not applied: {h:?}"));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        support::verify(node, &ledger).await?;
    }
    support::release(&mut nodes, survivor, &cluster, &evidence).await?;
    std::fs::write(root.join("membership-report.json"),serde_json::to_vec_pretty(&json!({"status":"passed","acknowledged_rows":ledger.len(),"quorums":[2,3],"snapshot_overlap":overlap_verified,"load":stats,"released_nodes":5})).map_err(error)?).map_err(error)?;
    Ok(())
}
