use super::*;
use klog::network::KLogQueryRequest;
use klog::state_store::{KLogQuery, KLogQueryBudget, KLogStateStore, RocksDbStateStore};

#[derive(Clone, Copy, Debug)]
struct Transition {
    shrink: bool,
    remove_leader: bool,
}

const MATRIX: [Transition; 4] = [
    Transition {
        shrink: true,
        remove_leader: false,
    },
    Transition {
        shrink: true,
        remove_leader: true,
    },
    Transition {
        shrink: false,
        remove_leader: false,
    },
    Transition {
        shrink: false,
        remove_leader: true,
    },
];

impl Transition {
    fn old(self) -> BTreeSet<u64> {
        if self.shrink {
            [1, 2, 3, 4, 5].into()
        } else {
            [1, 2, 3].into()
        }
    }

    fn target(self, leader: u64) -> BTreeSet<u64> {
        let old = self.old();
        let others: Vec<_> = old.iter().copied().filter(|id| *id != leader).collect();
        if self.shrink {
            if self.remove_leader {
                others[..3].iter().copied().collect()
            } else {
                [leader, others[0], others[1]].into()
            }
        } else {
            let removed = if self.remove_leader {
                leader
            } else {
                others[0]
            };
            old.into_iter()
                .filter(|id| *id != removed)
                .chain([4])
                .collect()
        }
    }

    fn name(self) -> String {
        format!(
            "{}-{}",
            if self.shrink { "shrink" } else { "replace" },
            if self.remove_leader {
                "remove-leader"
            } else {
                "retain-leader"
            }
        )
    }
}

fn csv(ids: &BTreeSet<u64>) -> String {
    ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

fn ports(nodes: &[TestNode], ids: &BTreeSet<u64>) -> Vec<u16> {
    nodes
        .iter()
        .filter(|n| ids.contains(&n.node_id))
        .map(|n| n.port)
        .collect()
}

async fn leader(nodes: &[TestNode], live: &BTreeSet<u64>) -> Result<usize, String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(id) =
            wait_consistent_leader_on_ports(&ports(nodes, live), Duration::from_secs(5)).await
            && live.contains(&id)
        {
            let index = nodes
                .iter()
                .position(|n| n.node_id == id)
                .ok_or("unknown leader")?;
            if health(&nodes[index]).await?.server_state == "Leader" {
                return Ok(index);
            }
        }
        if Instant::now() > deadline {
            let mut states = Vec::new();
            for node in nodes.iter().filter(|n| live.contains(&n.node_id)) {
                states.push(health(node).await.map(|h| json!({"id":h.node_id,"leader":h.current_leader,"state":h.server_state,"term":h.current_term,"membership":h.membership_log_id,"applied":h.last_applied,"fatal":h.raft_error})));
            }
            return Err(format!("no live elected leader in {live:?}: {states:?}"));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn stable(nodes: &[TestNode], voters: &BTreeSet<u64>) -> Result<(), String> {
    let learners = (1..=5)
        .filter(|id| !voters.contains(id))
        .collect::<Vec<_>>();
    wait_cluster_membership(
        &nodes.iter().map(|n| n.port).collect::<Vec<_>>(),
        &voters.iter().copied().collect::<Vec<_>>(),
        &learners,
        Duration::from_secs(25),
    )
    .await?;
    for node in nodes {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let r = recovery(node).await?;
            if r.membership_stable
                && r.voter_groups == vec![voters.clone()]
                && r.health.last_applied.map(|l| l.index) >= r.membership_version
            {
                break;
            }
            if Instant::now() > deadline {
                return Err(format!("stable configuration not applied: {r:?}"));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    Ok(())
}

async fn caught_up(nodes: &[TestNode], index: usize) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let h = health(&nodes[index]).await?;
        if nodes
            .iter()
            .filter(|n| n.node_id != nodes[index].node_id)
            .all(|n| {
                h.replication
                    .as_ref()
                    .and_then(|r| r.get(&n.node_id))
                    .copied()
                    .flatten()
                    >= h.last_applied.map(|l| l.index)
            })
        {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!("replicas not caught up: {h:?}"));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn no_quorum(node: &TestNode, evidence: &Evidence, phase: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let r = recovery(node).await?;
        if !r.leader_quorum_confirmed {
            break;
        }
        if Instant::now() > deadline {
            return Err(format!("single-sided majority gained quorum: {r:?}"));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        report::<KLogHealthReport>(node, READY_PATH).await?.ready,
        Some(false)
    );
    support::strong_read_refused(node).await?;
    support::probe(node, evidence, phase).await
}

async fn verify_tail(node: &TestNode, rows: &[(u64, String)], strong: bool) -> Result<(), String> {
    let client = security::rpc_client(&format!("127.0.0.1:{}", node.rpc_port), 9001)
        .with_timeout(Duration::from_secs(4));
    for batch in rows.chunks(16) {
        let result = client
            .query_log(KLogQueryRequest {
                start_id: Some(batch[0].0),
                limit: Some(batch.len()),
                strong_read: Some(strong),
                source: Some("membership".into()),
                ..Default::default()
            })
            .await
            .map_err(error)?;
        assert_eq!(
            result
                .items
                .iter()
                .map(|r| (r.id, r.message.clone()))
                .collect::<Vec<_>>(),
            batch
        );
    }
    Ok(())
}

async fn cycle(
    nodes: &mut [TestNode],
    cluster: &str,
    root: &std::path::Path,
    evidence: &Evidence,
    ledger: &mut Vec<(u64, String)>,
    spec: Transition,
) -> Result<Value, String> {
    let all = (1..=5).collect::<BTreeSet<_>>();
    let old = spec.old();
    let initial = leader(nodes, &all).await?;
    let before = recovery(&nodes[initial]).await?;
    if before.voter_groups != vec![old.clone()] {
        let response = change(
            &nodes[initial],
            before.membership_version.unwrap(),
            &csv(&old),
        )
        .await;
        evidence.write(
            "prepare-membership",
            json!({"response":response,"target":old}),
        )?;
        stable(nodes, &old).await?;
    }
    let current = leader(nodes, &all).await?;
    if !old.contains(&nodes[current].node_id) {
        nodes[current].stop().await;
        leader(nodes, &old).await?;
        restart_node(&mut nodes[current]).await?;
        stable(nodes, &old).await?;
    }
    let initial = leader(nodes, &old).await?;
    caught_up(nodes, initial).await?;
    let initial_id = nodes[initial].node_id;
    let target = spec.target(initial_id);
    let groups = vec![old.clone(), target.clone()];
    let removed: BTreeSet<_> = old.difference(&target).copied().collect();
    assert_eq!(removed.contains(&initial_id), spec.remove_leader);
    let retained = if spec.remove_leader {
        *old.intersection(&target).next().unwrap()
    } else {
        initial_id
    };
    let live: BTreeSet<_> = removed.iter().copied().chain([retained]).collect();
    assert!(live.contains(&initial_id));
    assert!(quorum(std::slice::from_ref(&old), &live));
    assert!(!quorum(&groups, &live));
    let survivor = nodes
        .iter()
        .position(|n| live.contains(&n.node_id) && n.node_id != initial_id)
        .unwrap();
    let pressure = support::Pressure::start(&nodes[survivor], cluster);
    pressure.saturated_existing_cache().await?;
    let before = recovery(&nodes[initial]).await?;
    evidence.write("transition-start", json!({"kind":spec.name(),"leader":initial_id,"groups":groups,"old_only_live":live,"before":before}))?;
    for node in nodes.iter_mut().filter(|n| !live.contains(&n.node_id)) {
        node.stop().await;
    }
    let port = nodes[initial].admin_port;
    let version = before.membership_version.unwrap();
    let target_csv = csv(&target);
    let pending = tokio::spawn(async move {
        reqwest::Client::new()
            .post(format!(
                "http://127.0.0.1:{port}/klog/admin/change-membership"
            ))
            .query(&[
                ("expected_membership", version.to_string()),
                ("voters", target_csv),
            ])
            .timeout(Duration::from_secs(7))
            .send_signed()
            .await
    });
    let joint = wait_joint_for(&nodes[initial], &groups, false).await?;
    let replicated = wait_joint_for(&nodes[survivor], &groups, false).await?;
    assert_eq!(joint.membership_version, replicated.membership_version);
    evidence.write("joint-replicated-before-interruption", json!(replicated))?;
    no_quorum(&nodes[initial], evidence, "old-only-majority").await?;
    restart_node(&mut nodes[survivor]).await?;
    let restored = wait_joint_for(&nodes[survivor], &groups, false).await?;
    assert_eq!(joint.membership_version, restored.membership_version);
    evidence.write("joint-restarted", json!(restored))?;
    nodes[initial].stop().await;
    if let Ok(response) = pending.await.map_err(error)? {
        assert!(!response.status().is_success());
    }
    for node in nodes.iter_mut().filter(|n| !live.contains(&n.node_id)) {
        restart_node(node).await?;
    }
    let active: BTreeSet<_> = all.iter().copied().filter(|id| *id != initial_id).collect();
    assert!(quorum(&groups, &active));
    let next = leader(nodes, &active).await?;
    let committed = wait_joint_for(&nodes[next], &groups, true).await?;
    assert!(committed.health.current_term > before.health.current_term);
    assert!(committed.leader_quorum_confirmed);
    assert_eq!(committed.membership_version, joint.membership_version);
    evidence.write("joint-new-leader", json!(committed))?;
    pressure.saturated_existing_cache().await?;
    let first = ledger.len();
    support::append(&nodes[next], ledger, 32).await?;
    let bound = joint.membership_version.unwrap();
    let expected = health(&nodes[next]).await?.last_applied;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if health(&nodes[next])
            .await?
            .purged
            .is_some_and(|l| l.index > bound)
        {
            break;
        }
        if Instant::now() > deadline {
            return Err("purge did not force old leader snapshot recovery".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    restart_node(&mut nodes[initial]).await?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let h = health(&nodes[initial]).await?;
        if h.snapshot.is_some_and(|l| l.index > bound) && h.last_applied >= expected {
            evidence.write(
                "old-leader-snapshot-restored",
                json!({"offline_bound":bound,"health":h}),
            )?;
            break;
        }
        if Instant::now() > deadline {
            return Err(format!("old leader did not install new snapshot: {h:?}"));
        }
        support::probe(&nodes[next], evidence, "snapshot-recovery-control").await?;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        wait_joint_for(&nodes[initial], &groups, true)
            .await?
            .membership_version,
        joint.membership_version
    );
    pressure.saturated_existing_cache().await?;
    for node in nodes.iter_mut().filter(|n| !target.contains(&n.node_id)) {
        node.stop().await;
    }
    let witness = leader(nodes, &target).await?;
    for node in nodes.iter_mut().filter(|n| !target.contains(&n.node_id)) {
        restart_node(node).await?;
    }
    caught_up(nodes, witness).await?;
    let witness_id = nodes[witness].node_id;
    let new_only: BTreeSet<_> = if spec.shrink {
        [
            witness_id,
            *target.iter().find(|id| **id != witness_id).unwrap(),
        ]
        .into()
    } else {
        let old_side = if old.contains(&witness_id) {
            witness_id
        } else {
            *old.intersection(&target).next().unwrap()
        };
        target.difference(&old).copied().chain([old_side]).collect()
    };
    assert!(new_only.contains(&witness_id));
    assert!(quorum(std::slice::from_ref(&target), &new_only));
    assert!(!quorum(&groups, &new_only));
    for node in nodes.iter_mut().filter(|n| !new_only.contains(&n.node_id)) {
        node.stop().await;
    }
    no_quorum(&nodes[witness], evidence, "new-only-majority").await?;
    assert_ne!(change(&nodes[witness], bound, &csv(&target)).await?.0, 200);
    for node in nodes.iter_mut().filter(|n| !new_only.contains(&n.node_id)) {
        restart_node(node).await?;
    }
    let next = leader(nodes, &all).await?;
    let committed = wait_joint_for(&nodes[next], &groups, true).await?;
    assert_eq!(committed.membership_version, joint.membership_version);
    for (v, ids) in [(version, &target), (bound, &old)] {
        let (status, body) = change(&nodes[next], v, &csv(ids)).await?;
        assert_eq!(status, 409, "{body}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).map_err(error)?["error_code"],
            "VERSION_CONFLICT"
        );
    }
    let admin = root.join("admin.toml");
    security::write_admin_config(
        &admin,
        &format!("http://127.0.0.1:{}", nodes[next].admin_port),
        nodes[next].node_id,
        cluster,
        0,
    )?;
    let plan = support::cli(&admin, &["resume-membership"]).await?;
    assert!(plan.0, "{}", plan.2);
    assert_eq!(plan.1["plan"]["voter_groups_before"], json!(groups));
    assert_eq!(
        recovery(&nodes[next]).await?.membership_version,
        Some(bound)
    );
    let stale = support::cli(
        &admin,
        &[
            "resume-membership",
            "--apply",
            "--expected-membership",
            &version.to_string(),
        ],
    )
    .await?;
    assert!(
        !stale.0 && stale.2.contains("Stale membership"),
        "{stale:?}"
    );
    let response = support::cli(
        &admin,
        &[
            "resume-membership",
            "--apply",
            "--expected-membership",
            &bound.to_string(),
        ],
    )
    .await?;
    evidence.write("resume-response", json!(response))?;
    stable(nodes, &target).await?;
    let final_leader = leader(nodes, &all).await?;
    let final_version = recovery(&nodes[final_leader])
        .await?
        .membership_version
        .unwrap();
    assert!(final_version > bound);
    evidence.write(
        "resume-reconciled",
        json!({"cli":response,"final_version":final_version,"target":target}),
    )?;
    assert_ne!(
        change(&nodes[final_leader], bound, &csv(&target)).await?.0,
        200
    );
    for node in nodes.iter_mut().filter(|n| removed.contains(&n.node_id)) {
        node.stop().await;
    }
    let final_leader = leader(nodes, &target).await?;
    for node in nodes.iter_mut().filter(|n| removed.contains(&n.node_id)) {
        restart_node(node).await?;
    }
    stable(nodes, &target).await?;
    for node in nodes.iter().filter(|n| removed.contains(&n.node_id)) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let r = recovery(node).await?;
            assert_eq!(r.membership_version, Some(final_version));
            assert!(!r.voter_groups.iter().any(|g| g.contains(&node.node_id)));
            if r.health.server_state == "Learner"
                && r.health.current_leader == Some(nodes[final_leader].node_id)
            {
                break;
            }
            if Instant::now() > deadline {
                return Err(format!("removed voter did not follow new leader: {r:?}"));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    let stats = pressure.stop().await;
    for s in &stats {
        assert!(s.unexpected.is_none(), "{:?}", s.unexpected);
    }
    caught_up(nodes, final_leader).await?;
    let applied = health(&nodes[final_leader]).await?.last_applied;
    for node in nodes.iter() {
        let deadline = Instant::now() + Duration::from_secs(15);
        while health(node).await?.last_applied < applied {
            if Instant::now() > deadline {
                return Err(format!(
                    "replica {} did not apply confirmed history",
                    node.node_id
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        verify_tail(
            node,
            &ledger[first..],
            node.node_id == nodes[final_leader].node_id,
        )
        .await?;
    }
    let result = json!({"kind":spec.name(),"initial_leader":initial_id,"old":old,"target":target,
        "joint_version":bound,"final_version":final_version,"snapshot_restored":true,
        "removed_restarted":removed,"verified_rows":ledger.len()-first,"load":stats});
    evidence.write("cycle-passed", result.clone())?;
    Ok(result)
}

async fn resources(nodes: &[TestNode], evidence: &Evidence) -> Result<Vec<Value>, String> {
    let mut samples = Vec::new();
    for node in nodes {
        let status = std::fs::read_to_string(format!(
            "/proc/{}/status",
            node.child.id().ok_or("missing daemon")?
        ))
        .map_err(error)?;
        let rss = status
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .and_then(|l| l.split_whitespace().next())
            .ok_or("missing RSS")?
            .parse::<u64>()
            .map_err(error)?
            * 1024;
        let output = tokio::process::Command::new("du")
            .args(["-sk"])
            .arg(&node.data_dir)
            .output()
            .await
            .map_err(error)?;
        if !output.status.success() {
            return Err("data disk sampling failed".into());
        }
        let disk = std::str::from_utf8(&output.stdout)
            .map_err(error)?
            .split_whitespace()
            .next()
            .ok_or("missing allocated bytes")?
            .parse::<u64>()
            .map_err(error)?
            * 1024;
        assert!(rss <= 768 * 1024 * 1024, "node {} RSS {rss}", node.node_id);
        assert!(
            disk <= 1024 * 1024 * 1024,
            "node {} disk {disk}",
            node.node_id
        );
        support::probe(node, evidence, "cycle-resource-control").await?;
        samples.push(json!({"node":node.node_id,"rss_bytes":rss,"allocated_bytes":disk}));
    }
    evidence.write("resource-samples", json!(samples))?;
    Ok(samples)
}

async fn verify_reopened(
    node: &TestNode,
    ledger: &[(u64, String)],
    expected: &KLogRecoveryReport,
) -> Result<(), String> {
    let store = RocksDbStateStore::open(node.data_dir.join("state_store.rocks"))?;
    let meta = store
        .load_state_machine_meta()
        .await
        .map_err(error)?
        .ok_or("missing reopened metadata")?;
    assert_eq!(
        meta.last_membership.log_id().map(|l| l.index),
        expected.membership_version
    );
    assert_eq!(
        meta.last_membership.membership().get_joint_config(),
        &expected.voter_groups
    );
    assert!(meta.last_applied_log_id >= expected.health.last_applied);
    let mut offset = 0_usize;
    loop {
        let rows = store
            .query(
                KLogQuery {
                    start_id: offset.checked_sub(1).map(|i| ledger[i].0 + 1),
                    limit: 256,
                    ..Default::default()
                },
                &mut KLogQueryBudget::new(Default::default()),
            )
            .await
            .map_err(error)?;
        if offset == ledger.len() {
            assert!(rows.is_empty());
            break;
        }
        assert!(!rows.is_empty());
        for row in rows {
            assert_eq!(ledger.get(offset), Some(&(row.id, row.message)));
            offset += 1;
        }
    }
    Ok(())
}

async fn run(seconds: u64) -> Result<(), String> {
    require_localhost()?;
    if !cfg!(target_os = "linux") {
        return Err("KLOG_TEST_NOT_RUN: membership resource sampling requires Linux".into());
    }
    let root = unique_tmp_path("membership_transitions");
    std::fs::create_dir_all(&root).map_err(error)?;
    let evidence = Evidence(std::sync::Mutex::new(
        std::fs::File::create(root.join("membership-events.jsonl")).map_err(error)?,
    ));
    let ports = choose_unique_ports(5)?;
    let cluster = format!("membership_transitions_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    for id in 4..=5 {
        nodes.push(
            spawn_node(
                id,
                ports[id as usize - 1],
                &cluster,
                false,
                &[format!("127.0.0.1:{}", ports[0])],
                "learner",
            )
            .await?,
        );
    }
    wait_cluster_membership(&ports, &[1, 2, 3], &[4, 5], Duration::from_secs(25)).await?;
    for node in &mut nodes {
        node.stop().await;
        support::configure(node)?;
        let mut cfg: toml::Value =
            toml::from_str(&std::fs::read_to_string(&node.config_path).map_err(error)?)
                .map_err(error)?;
        cfg["storage"]["snapshots"]["max_snapshot_bytes"] = (128_i64 * 1024 * 1024).into();
        cfg["storage"]["snapshots"]["max_temporary_bytes"] = (512_i64 * 1024 * 1024).into();
        std::fs::write(&node.config_path, toml::to_string(&cfg).map_err(error)?).map_err(error)?;
    }
    for node in &mut nodes {
        restart_node(node).await?;
    }
    let initial = leader(&nodes, &[1, 2, 3].into()).await?;
    let mut ledger = Vec::new();
    support::append(&nodes[initial], &mut ledger, 48).await?;
    let started = Instant::now();
    let baseline = resources(&nodes, &evidence).await?;
    let mut counts = [0; 4];
    let mut cycles = 0;
    while cycles < 4 || started.elapsed() < Duration::from_secs(seconds) {
        assert!(
            cycles < 1440,
            "membership campaign exceeded bounded cycle count"
        );
        let cycle_started = Instant::now();
        let index = cycles % 4;
        cycle(
            &mut nodes,
            &cluster,
            &root,
            &evidence,
            &mut ledger,
            MATRIX[index],
        )
        .await
        .map_err(|e| format!("cycle={cycles} {}: {e}", MATRIX[index].name()))?;
        counts[index] += 1;
        cycles += 1;
        resources(&nodes, &evidence).await?;
        if seconds != 0 {
            let pause_until = cycle_started + Duration::from_secs(60);
            let pressure = support::Pressure::start(&nodes[0], &cluster);
            while Instant::now() < pause_until && started.elapsed() < Duration::from_secs(seconds) {
                support::probe(&nodes[0], &evidence, "steady-control").await?;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            for stats in pressure.stop().await {
                assert!(stats.unexpected.is_none());
            }
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    let final_samples = resources(&nodes, &evidence).await?;
    let deadline = Instant::now() + Duration::from_secs(42);
    loop {
        let mut expired = true;
        for node in &nodes {
            let h = health(node).await?;
            expired &= [
                klog::auth::KLogAccess::Client,
                klog::auth::KLogAccess::Forward,
            ]
            .iter()
            .all(|lane| h.auth_cache[lane].used == 0);
        }
        if expired {
            evidence.write("all-auth-expired", json!({"nodes":5}))?;
            break;
        }
        if Instant::now() > deadline {
            return Err("Client/Forward leases did not expire on every replica".into());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let mut final_membership = Vec::new();
    for node in &nodes {
        final_membership.push(recovery(node).await?);
    }
    support::release(&mut nodes, 0, &cluster, &evidence).await?;
    for (node, expected) in nodes.iter().zip(&final_membership) {
        verify_reopened(node, &ledger, expected).await?;
    }
    let result = json!({"schema_version":1,"status":"passed","scope":"membership-transitions",
        "seconds":seconds,"elapsed_seconds":elapsed,"cycles":cycles,"matrix_counts":counts,
        "acknowledged_rows":ledger.len(),"reopened_nodes":5,"released_nodes":5,
        "baseline":baseline,"final":final_samples,"resource_scope":"phase samples; growing log history, not a steady-state plateau"});
    std::fs::write(
        root.join("membership-report.json"),
        serde_json::to_vec_pretty(&result).map_err(error)?,
    )
    .map_err(error)?;
    Ok(())
}

#[tokio::test]
async fn shrink_replace_interruptions_under_pressure() -> Result<(), String> {
    run(0).await
}

#[tokio::test]
#[ignore = "manual local membership soak; set KLOG_MEMBERSHIP_SECONDS and runner timeout"]
async fn membership_transition_soak() -> Result<(), String> {
    let seconds = std::env::var("KLOG_MEMBERSHIP_SECONDS")
        .unwrap_or_else(|_| "3600".into())
        .parse::<u64>()
        .map_err(error)?;
    if !(300..=86400).contains(&seconds) {
        return Err("KLOG_MEMBERSHIP_SECONDS must be 300..=86400".into());
    }
    run(seconds).await
}

#[test]
fn joint_quorum_shrink_replace_matrix() {
    for spec in MATRIX {
        for leader in spec.old() {
            let old = spec.old();
            let target = spec.target(leader);
            assert_eq!(target.len(), 3);
            assert_eq!(target.contains(&leader), !spec.remove_leader);
            assert_eq!(
                old.difference(&target).count(),
                if spec.shrink { 2 } else { 1 }
            );
            let retained = if spec.remove_leader {
                *old.intersection(&target).next().unwrap()
            } else {
                leader
            };
            let live = old.difference(&target).copied().chain([retained]).collect();
            assert!(quorum(std::slice::from_ref(&old), &live));
            assert!(!quorum(&[old.clone(), target], &live));
        }
    }
}
