use super::*;
use klog::auth::{KLogAccess, send_request};
use klog::capacity::{CAPACITY_PATH, KLogCapacityReport};
use klog::network::{KLogAppendRequest, KLogQueryRequest};
use std::sync::{Arc, Mutex};
use tokio::task::JoinSet;

pub fn configure(node: &TestNode) -> Result<(), String> {
    let mut cfg: toml::Value =
        toml::from_str(&std::fs::read_to_string(&node.config_path).map_err(error)?)
            .map_err(error)?;
    for (lane, capacity, principal) in [("client", 512, 256), ("forward", 128, 64)] {
        cfg["security"]["replay"][lane]["capacity"] = capacity.into();
        cfg["security"]["replay"][lane]["per_principal"] = principal.into();
    }
    let storage = cfg["storage"].as_table_mut().unwrap();
    storage.insert(
        "query".into(),
        toml::Value::try_from(klog::state_store::KLogQueryLimits {
            max_scan_rows: 16,
            max_scan_bytes: 1024 * 1024,
            max_response_bytes: 256 * 1024,
            timeout_ms: 1000,
        })
        .map_err(error)?,
    );
    storage.insert(
        "snapshots".into(),
        toml::Value::Table(toml::map::Map::from_iter([
            ("max_snapshot_bytes".into(), (16_i64 * 1024 * 1024).into()),
            ("max_temporary_bytes".into(), (64_i64 * 1024 * 1024).into()),
        ])),
    );
    cfg.as_table_mut().unwrap().insert(
        "raft".into(),
        toml::Value::Table(toml::map::Map::from_iter([
            ("election_timeout_min_ms".into(), 1000.into()),
            ("election_timeout_max_ms".into(), 2000.into()),
            ("heartbeat_interval_ms".into(), 100.into()),
            ("snapshot_policy".into(), "since_last:32".into()),
            ("max_in_snapshot_log_to_keep".into(), 1.into()),
            ("purge_batch_size".into(), 1.into()),
            ("snapshot_max_chunk_size_bytes".into(), 4096.into()),
            ("install_snapshot_timeout_ms".into(), 10000.into()),
        ])),
    );
    std::fs::write(&node.config_path, toml::to_string(&cfg).map_err(error)?).map_err(error)
}

#[derive(Clone, Default, serde::Serialize)]
pub struct LoadStats {
    pub requests: u64,
    pub scan_rejected: u64,
    pub cache_rejected: u64,
    pub unavailable: u64,
    pub max_ms: u64,
    pub unexpected: Option<String>,
}

pub struct Pressure {
    tasks: JoinSet<()>,
    counts: Arc<Mutex<[LoadStats; 3]>>,
}
impl Pressure {
    pub fn start(node: &TestNode, cluster: &str) -> Self {
        let counts = Arc::new(Mutex::new(Default::default()));
        let mut tasks = JoinSet::new();
        for (lane, port, signer, pause_ms) in [
            (0, node.rpc_port, security::signer(cluster, 1, 33), 5),
            (
                1,
                node.inter_node_port,
                security::signer(cluster, 1, 1001),
                5,
            ),
            (2, node.rpc_port, security::signer(cluster, 1, 0), 200),
        ] {
            let counts: Arc<Mutex<[LoadStats; 3]>> = counts.clone();
            let recipient = node.node_id;
            tasks.spawn(async move {
                let http = reqwest::Client::new();
                loop {
                    let started = Instant::now();
                    let response = send_request(
                        http.get(format!("http://127.0.0.1:{port}/klog/data/query"))
                            .query(&KLogQueryRequest {
                                attr_key: Some("absent".into()),
                                limit: Some(1),
                                ..Default::default()
                            })
                            .timeout(Duration::from_secs(2)),
                        Some(&signer),
                        Some(recipient),
                    )
                    .await;
                    let outcome = match response {
                        Ok(r) => {
                            let status = r.status().as_u16();
                            let retry = r.headers().get("retry-after").is_some();
                            let body = r.json::<Value>().await.unwrap_or(Value::Null);
                            (status, retry, body)
                        }
                        Err(_) => (0, false, Value::Null),
                    };
                    {
                        let mut all = counts.lock().unwrap();
                        let s = &mut all[lane];
                        s.requests += 1;
                        s.max_ms = s.max_ms.max(started.elapsed().as_millis() as u64);
                        match outcome.0 {
                            422 if outcome.2["error_code"] == "QUERY_BUDGET_EXCEEDED" => {
                                s.scan_rejected += 1
                            }
                            429 if outcome.1 && outcome.2["error_code"] == "OVERLOADED" => {
                                s.cache_rejected += 1
                            }
                            0 | 503 => s.unavailable += 1,
                            _ => {
                                s.unexpected
                                    .get_or_insert(format!("lane={lane}, response={outcome:?}"));
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(pause_ms)).await;
                }
            });
        }
        Self { tasks, counts }
    }
    pub fn stats(&self) -> [LoadStats; 3] {
        self.counts.lock().unwrap().clone()
    }
    pub async fn saturated(&self) -> Result<(), String> {
        self.wait_pressure(true).await
    }
    pub async fn saturated_existing_cache(&self) -> Result<(), String> {
        self.wait_pressure(false).await
    }
    async fn wait_pressure(&self, require_initial_scan: bool) -> Result<(), String> {
        let before = self.stats();
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            let stats = self.stats();
            for s in &stats {
                if let Some(e) = &s.unexpected {
                    return Err(e.clone());
                }
            }
            if stats.iter().zip(before.iter()).take(2).all(|(s, b)| {
                (!require_initial_scan || s.scan_rejected > 0)
                    && s.cache_rejected > b.cache_rejected
            }) && stats[2].scan_rejected > before[2].scan_rejected
            {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "pressure did not fill both caches: {}",
                    serde_json::to_string(&stats).unwrap()
                ));
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
    pub async fn stop(mut self) -> [LoadStats; 3] {
        self.tasks.abort_all();
        while self.tasks.join_next().await.is_some() {}
        self.stats()
    }
}

#[derive(serde::Serialize)]
pub struct SnapshotFiles {
    pub published_bytes: u64,
    pub published_count: usize,
    pub temporary_count: usize,
    pub receiving: bool,
}
pub fn snapshot_files(node: &TestNode) -> Result<SnapshotFiles, String> {
    let mut files = SnapshotFiles {
        published_bytes: 0,
        published_count: 0,
        temporary_count: 0,
        receiving: false,
    };
    for entry in std::fs::read_dir(node.data_dir.join("snapshots")).map_err(error)? {
        let entry = entry.map_err(error)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("snapshot_") {
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(error(e)),
            };
            files.published_bytes += metadata.len();
            files.published_count += 1;
        } else {
            files.temporary_count += 1;
            files.receiving |= name.starts_with(".snapshot_") && name.contains("_receive_");
        }
    }
    Ok(files)
}

pub async fn capacity(node: &TestNode) -> Result<KLogCapacityReport, String> {
    report(node, CAPACITY_PATH).await
}

pub async fn probe(node: &TestNode, evidence: &Evidence, phase: &str) -> Result<(), String> {
    let start = Instant::now();
    let h = health(node).await?;
    assert!(h.live, "fatal under pressure: {h:?}");
    for lane in [KLogAccess::Admin, KLogAccess::Raft] {
        assert_eq!(h.auth_cache[&lane].rejected, 0);
    }
    for stats in h.auth_cache.values() {
        assert!(stats.used <= stats.budget.capacity);
    }
    let c = capacity(node).await?;
    let budget = c
        .snapshots
        .as_ref()
        .ok_or("missing snapshot resource report")?;
    assert!(budget.peak_reserved_bytes <= budget.limits.max_temporary_bytes);
    assert!(start.elapsed() < Duration::from_secs(4));
    evidence.write(
        phase,
        json!({"health":h,"capacity":c,"elapsed_ms":start.elapsed().as_millis()}),
    )
}

pub async fn append(
    node: &TestNode,
    ledger: &mut Vec<(u64, String)>,
    count: usize,
) -> Result<(), String> {
    let client = security::rpc_client(&format!("127.0.0.1:{}", node.rpc_port), 9001)
        .with_timeout(Duration::from_secs(4));
    for _ in 0..count {
        let index = ledger.len();
        let message = format!("membership-{index}-{}", "x".repeat(1024));
        let response = client
            .append_log(KLogAppendRequest {
                message: message.clone(),
                request_id: Some(format!("membership-{index}")),
                timestamp: Some(index as u64 + 1),
                node_id: Some(99),
                level: None,
                source: Some("membership".into()),
                attrs: None,
            })
            .await
            .map_err(error)?;
        ledger.push((response.id, message));
    }
    Ok(())
}

pub async fn verify(node: &TestNode, ledger: &[(u64, String)]) -> Result<(), String> {
    let client = security::rpc_client(&format!("127.0.0.1:{}", node.rpc_port), 9001)
        .with_timeout(Duration::from_secs(3));
    let mut actual = Vec::new();
    loop {
        let rows = client
            .query_log(KLogQueryRequest {
                start_id: actual.last().map(|(id, _): &(u64, String)| id + 1),
                limit: Some(16),
                source: Some("membership".into()),
                ..Default::default()
            })
            .await
            .map_err(error)?;
        if rows.items.is_empty() {
            break;
        }
        actual.extend(rows.items.into_iter().map(|r| (r.id, r.message)));
        assert!(actual.len() <= ledger.len());
    }
    assert_eq!(actual, ledger);
    Ok(())
}

pub async fn cli(path: &std::path::Path, args: &[&str]) -> Result<(bool, Value, String), String> {
    let output = tokio::time::timeout(
        Duration::from_secs(8),
        tokio::process::Command::new(resolve_daemon_bin()?.0)
            .args(["admin", "--config"])
            .arg(path)
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(error)?
    .map_err(error)?;
    Ok((
        output.status.success(),
        serde_json::from_slice(&output.stdout).unwrap_or(Value::Null),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

pub async fn release(
    nodes: &mut [TestNode],
    target: usize,
    cluster: &str,
    evidence: &Evidence,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(42);
    loop {
        let h = health(&nodes[target]).await?;
        if [KLogAccess::Client, KLogAccess::Forward]
            .iter()
            .all(|lane| h.auth_cache[lane].used == 0)
        {
            break;
        }
        if Instant::now() > deadline {
            return Err(format!("auth leases did not expire: {:?}", h.auth_cache));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    evidence.write(
        "auth-expired",
        serde_json::to_value(health(&nodes[target]).await?).map_err(error)?,
    )?;
    for (port, signer) in [
        (nodes[target].rpc_port, security::signer(cluster, 1, 33)),
        (
            nodes[target].inter_node_port,
            security::signer(cluster, 1, 1001),
        ),
    ] {
        let response = send_request(
            reqwest::Client::new()
                .get(format!("http://127.0.0.1:{port}/klog/data/query?limit=1"))
                .timeout(Duration::from_secs(2)),
            Some(&signer),
            Some(nodes[target].node_id),
        )
        .await
        .map_err(error)?;
        assert_eq!(response.status().as_u16(), 200);
    }
    for node in nodes {
        let c = capacity(node).await?;
        let budget = c.snapshots.as_ref().unwrap();
        assert!(budget.peak_reserved_bytes <= budget.limits.max_temporary_bytes);
        let files = snapshot_files(node)?;
        assert_eq!(files.published_count, 1);
        assert_eq!(files.temporary_count, 0);
        assert_eq!(
            c.snapshots.as_ref().unwrap().reserved_bytes,
            files.published_bytes
        );
        assert_eq!(
            std::fs::read_dir(node.data_dir.join("state_store.rocks/.snapshot-work"))
                .map_err(error)?
                .count(),
            0
        );
        assert_eq!(
            std::fs::read_dir(node.data_dir.join("state_store.rocks/generations"))
                .map_err(error)?
                .count(),
            1
        );
        evidence.write(
            "released",
            json!({"node_id":node.node_id,"health":health(node).await?,"capacity":c,"snapshot_files":files,"live_scratch_entries":0,"live_generations":1}),
        )?;
        let pid = node.child.id().ok_or("missing process")?;
        assert!(
            tokio::process::Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status()
                .await
                .map_err(error)?
                .success()
        );
        let status = tokio::time::timeout(Duration::from_secs(10), node.child.wait())
            .await
            .map_err(error)?
            .map_err(error)?;
        assert!(status.success());
        assert_eq!(
            std::fs::read_dir(node.data_dir.join("state_store.rocks/.snapshot-work"))
                .map_err(error)?
                .count(),
            0
        );
        assert_eq!(
            std::fs::read_dir(node.data_dir.join("state_store.rocks/generations"))
                .map_err(error)?
                .count(),
            1
        );
    }
    Ok(())
}

pub async fn strong_read_refused(node: &TestNode) -> Result<(), String> {
    let response = reqwest::Client::new()
        .get(format!(
            "http://127.0.0.1:{}/klog/data/query?limit=1&strong_read=true",
            node.rpc_port
        ))
        .timeout(Duration::from_secs(3))
        .send_signed()
        .await
        .map_err(error)?;
    let status = response.status().as_u16();
    let body = response.json::<Value>().await.map_err(error)?;
    assert!(
        matches!(status, 409 | 502 | 503),
        "status={status}, body={body}"
    );
    assert!(
        matches!(
            body["error_code"].as_str(),
            Some("NOT_LEADER" | "LEADER_UNAVAILABLE" | "UNAVAILABLE")
        ),
        "{body}"
    );
    Ok(())
}
