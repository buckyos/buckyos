#[path = "common/cleanup.rs"]
mod cleanup;
mod common;

use cleanup::{Ledger, Record, TTL_MS, check_page};
use common::*;
use klog::capacity::{CAPACITY_PATH, KLogCapacityReport};
use klog::error::KLogErrorCode;
use klog::health::{HEALTH_PATH, KLogHealthReport};
use klog::network::*;
use klog::state_store::{KLogMaintenanceState, KLogQueryBudget, KLogStateStore, RocksDbStateStore};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[derive(Clone, Debug, Serialize)]
struct Config {
    seconds: u64,
    rate: u64,
    keep: usize,
    cycles: u64,
    require_gc: bool,
}
impl Config {
    fn quick() -> Self {
        Self {
            seconds: 0,
            rate: 200,
            keep: 64,
            cycles: 3,
            require_gc: false,
        }
    }
    fn soak() -> Result<Self, String> {
        let number = |name: &str, default: u64| {
            std::env::var(name).map_or(Ok(default), |v| v.parse().map_err(error))
        };
        let config = Self {
            seconds: number("KLOG_CLEANUP_SECONDS", 900)?,
            rate: number("KLOG_CLEANUP_RATE", 10)?,
            keep: number("KLOG_CLEANUP_KEEP", 256)? as usize,
            cycles: 3,
            require_gc: true,
        };
        config.validate()?;
        Ok(config)
    }
    fn validate(&self) -> Result<(), String> {
        if self.require_gc
            && (!(660..=86400).contains(&self.seconds)
                || !(1..=50).contains(&self.rate)
                || self.seconds.saturating_mul(self.rate) > 200_000
                || !(64..=1024).contains(&self.keep))
        {
            return Err("cleanup soak requires 660..86400 seconds, 1..50 writes/s, 64..1024 retained entries, and seconds*rate <= 200000".into());
        }
        Ok(())
    }
}

struct Journal(std::sync::Mutex<std::fs::File>);
impl Journal {
    fn write(&self, value: Value) -> Result<(), String> {
        let mut file = self.0.lock().unwrap();
        serde_json::to_writer(&mut *file, &value).map_err(error)?;
        file.write_all(b"\n")
            .and_then(|()| file.flush())
            .map_err(error)
    }
}

fn configure(node: &TestNode) -> Result<(), String> {
    let mut cfg: toml::Value =
        toml::from_str(&std::fs::read_to_string(&node.config_path).map_err(error)?)
            .map_err(error)?;
    let storage = cfg["storage"].as_table_mut().unwrap();
    storage.insert("maintenance_interval_ms".into(), 50.into());
    storage.insert("maintenance_max_batches".into(), 1.into());
    storage.insert(
        "snapshots".into(),
        toml::Value::Table(toml::map::Map::from_iter([
            ("max_snapshot_bytes".into(), (16_i64 * 1024 * 1024).into()),
            ("max_temporary_bytes".into(), (64_i64 * 1024 * 1024).into()),
        ])),
    );
    let raft = cfg
        .as_table_mut()
        .unwrap()
        .entry("raft".to_owned())
        .or_insert_with(|| toml::Value::Table(Default::default()))
        .as_table_mut()
        .unwrap();
    raft.insert("snapshot_policy".into(), "since_last:64".into());
    raft.insert("max_in_snapshot_log_to_keep".into(), 1.into());
    raft.insert("purge_batch_size".into(), 1.into());
    std::fs::write(&node.config_path, toml::to_string(&cfg).map_err(error)?).map_err(error)
}

fn client(port: u16) -> klog::rpc::KLogClient {
    security::rpc_client(&format!("127.0.0.1:{port}"), 9001).with_timeout(Duration::from_secs(5))
}
async fn report<T: serde::de::DeserializeOwned>(port: u16, path: &str) -> Result<T, String> {
    reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}{path}"))
        .timeout(Duration::from_secs(3))
        .send_signed()
        .await
        .map_err(error)?
        .error_for_status()
        .map_err(error)?
        .json()
        .await
        .map_err(error)
}
async fn health(node: &TestNode) -> Result<KLogHealthReport, String> {
    report(node.admin_port, HEALTH_PATH).await
}
async fn capacity(node: &TestNode) -> Result<KLogCapacityReport, String> {
    report(node.admin_port, CAPACITY_PATH).await
}

async fn write_one(port: u16, sequence: u64, journal: &Journal) -> Result<Record, String> {
    let rpc = client(port);
    let request = cleanup::request(sequence);
    let started_ms = now_ms();
    journal.write(
        json!({"event":"intent","sequence":sequence,"request":request,"at_ms":started_ms}),
    )?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match rpc.append_log(request.clone()).await {
            Ok(reply) => {
                let record = Record {
                    id: reply.id,
                    request,
                    started_ms,
                };
                journal.write(
                    json!({"event":"ack","sequence":sequence,"record":record,"at_ms":now_ms()}),
                )?;
                return Ok(record);
            }
            Err(e)
                if matches!(
                    e.error_code,
                    KLogErrorCode::Unavailable
                        | KLogErrorCode::Timeout
                        | KLogErrorCode::LeaderUnavailable
                ) =>
            {
                journal.write(json!({"event":"unknown","sequence":sequence,"error":e.to_string(),"at_ms":now_ms()}))?;
                if Instant::now() >= deadline {
                    return Err(format!("append {sequence} remains unknown: {e}"));
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            Err(e) => return Err(error(e)),
        }
    }
}

async fn cleanup_page<F, Fut>(
    request: &KLogQueryRequest,
    journal: &Journal,
    budget: Duration,
    mut query: F,
) -> Result<KLogQueryResponse, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<KLogQueryResponse, klog::rpc::KLogClientError>>,
{
    let deadline = tokio::time::Instant::now() + budget;
    let mut attempts = 0;
    loop {
        attempts += 1;
        let result = tokio::time::timeout_at(deadline, query())
            .await
            .map_err(|_| format!("cleanup query deadline exceeded after {attempts} attempts"))?;
        match result {
            Ok(page) => {
                if attempts > 1 {
                    journal.write(json!({"event":"query_recovered","request":request,"attempts":attempts,"at_ms":now_ms()}))?;
                }
                return Ok(page);
            }
            Err(e)
                if request.strong_read == Some(true)
                    && e.retryable
                    && matches!(
                        e.error_code,
                        KLogErrorCode::Unavailable
                            | KLogErrorCode::Timeout
                            | KLogErrorCode::LeaderUnavailable
                    ) =>
            {
                journal.write(json!({"event":"query_retry","request":request,"attempt":attempts,"error":e.to_string(),"at_ms":now_ms()}))?;
                if tokio::time::Instant::now() >= deadline {
                    return Err(format!("cleanup query deadline exceeded: {e}"));
                }
                tokio::time::sleep_until(
                    (tokio::time::Instant::now() + Duration::from_millis(30)).min(deadline),
                )
                .await;
                if tokio::time::Instant::now() >= deadline {
                    return Err(format!("cleanup query deadline exceeded: {e}"));
                }
            }
            Err(e) => return Err(error(e)),
        }
    }
}

async fn cleanup_anchor<F, Fut>(
    anchor: &Record,
    journal: &Journal,
    budget: Duration,
    mut append: F,
) -> Result<(), String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<KLogAppendResponse, klog::rpc::KLogClientError>>,
{
    let safe_until = anchor.started_ms.saturating_add(TTL_MS - 10_000);
    let remaining = safe_until.saturating_sub(now_ms());
    if remaining == 0 {
        return Err("cleanup dedup anchor outside safe TTL window".into());
    }
    let deadline = tokio::time::Instant::now() + budget.min(Duration::from_millis(remaining));
    let mut attempts = 0;
    loop {
        if tokio::time::Instant::now() >= deadline {
            return Err("cleanup dedup retry deadline exceeded".into());
        }
        attempts += 1;
        let reply = tokio::time::timeout_at(deadline, append())
            .await
            .map_err(|_| "cleanup dedup retry deadline exceeded")?;
        match reply {
            Ok(_) if now_ms() >= safe_until => {
                return Err("cleanup dedup anchor expired during retry".into());
            }
            Ok(reply) if reply.id != anchor.id => {
                return Err("trimmed request lost dedup protection before TTL".into());
            }
            Ok(_) => return Ok(()),
            Err(e)
                if e.retryable
                    && matches!(
                        e.error_code,
                        KLogErrorCode::Unavailable
                            | KLogErrorCode::Timeout
                            | KLogErrorCode::LeaderUnavailable
                    ) =>
            {
                journal.write(json!({"event":"anchor_retry","request_id":anchor.request.request_id,"expected_id":anchor.id,"attempt":attempts,"error":e.to_string(),"at_ms":now_ms()}))?;
                tokio::time::sleep_until(
                    (tokio::time::Instant::now() + Duration::from_millis(30)).min(deadline),
                )
                .await;
                if tokio::time::Instant::now() >= deadline {
                    return Err("cleanup dedup retry deadline exceeded".into());
                }
            }
            Err(e) => return Err(error(e)),
        }
    }
}

#[tokio::test]
async fn cleanup_anchor_retry_preserves_id_ttl_and_error_boundaries() -> Result<(), String> {
    let root = unique_tmp_path("cleanup_anchor_retry");
    std::fs::create_dir_all(&root).map_err(error)?;
    let journal = Journal(std::sync::Mutex::new(
        std::fs::File::create(root.join("history.jsonl")).map_err(error)?,
    ));
    let anchor = Record {
        id: 17,
        request: cleanup::request(1),
        started_ms: now_ms(),
    };
    let failure = |code, retryable| klog::rpc::KLogClientError {
        endpoint: "fixture".into(),
        method: "klog.log.append".into(),
        http_status: Some(200),
        error_code: code,
        message: "fixture".into(),
        retryable,
        leader_hint: None,
        trace_id: "fixture".into(),
    };
    let mut replies = std::collections::VecDeque::from([
        Err(failure(KLogErrorCode::LeaderUnavailable, true)),
        Ok(KLogAppendResponse { id: 17 }),
    ]);
    cleanup_anchor(&anchor, &journal, Duration::from_secs(1), || {
        std::future::ready(replies.pop_front().unwrap())
    })
    .await?;
    assert!(replies.is_empty());
    for (code, retryable) in [
        (KLogErrorCode::IdempotencyConflict, true),
        (KLogErrorCode::Unavailable, false),
    ] {
        let mut calls = 0;
        assert!(
            cleanup_anchor(&anchor, &journal, Duration::from_secs(1), || {
                calls += 1;
                std::future::ready(Err(failure(code, retryable)))
            })
            .await
            .is_err()
        );
        assert_eq!(calls, 1);
    }
    assert!(
        cleanup_anchor(&anchor, &journal, Duration::from_secs(1), || {
            std::future::ready(Ok(KLogAppendResponse { id: 18 }))
        })
        .await
        .is_err()
    );
    assert!(
        cleanup_anchor(
            &anchor,
            &journal,
            Duration::from_millis(5),
            std::future::pending
        )
        .await
        .is_err()
    );
    assert!(
        cleanup_anchor(&anchor, &journal, Duration::from_millis(5), || {
            std::future::ready(Err(failure(KLogErrorCode::Unavailable, true)))
        })
        .await
        .is_err()
    );
    let expired = Record {
        started_ms: 0,
        ..anchor
    };
    let mut calls = 0;
    assert!(
        cleanup_anchor(&expired, &journal, Duration::from_secs(1), || {
            calls += 1;
            std::future::ready(Ok(KLogAppendResponse { id: 17 }))
        })
        .await
        .is_err()
    );
    assert_eq!(calls, 0);
    drop(journal);
    std::fs::remove_dir_all(root).map_err(error)?;
    Ok(())
}

async fn verify_records(
    port: u16,
    records: &[Record],
    retained: u64,
    strong: bool,
    indexed: bool,
    journal: &Journal,
) -> Result<(), String> {
    let Some(last) = records.last() else {
        return Ok(());
    };
    let mut start = None;
    for batch in records.chunks(64) {
        let request = KLogQueryRequest {
            start_id: start,
            end_id: Some(last.id),
            limit: Some(batch.len()),
            strong_read: Some(strong),
            source: indexed.then(|| "cleanup".into()),
            level: indexed.then_some(klog::KLogLevel::Warn),
            ..Default::default()
        };
        let rpc = client(port);
        let page = cleanup_page(&request, journal, Duration::from_secs(20), || {
            rpc.query_log(request.clone())
        })
        .await?;
        check_page(batch, &page.items, retained, page.retained_through)?;
        start = Some(batch.last().unwrap().id + 1);
    }
    Ok(())
}

fn cleanup_retention_action(
    state: &KLogMaintenanceState,
    request: &KLogRetentionRequest,
) -> Result<bool, String> {
    if state.retention_target == request.through && state.retained_through <= request.through {
        return Ok(false);
    }
    if state.retention_target == request.expected_target
        && state.retained_through <= request.expected_target
    {
        return Ok(true);
    }
    Err(format!(
        "retention crossed authorized target or changed concurrently: {state:?}"
    ))
}

async fn cleanup_retention(
    ports: &[u16],
    request: &KLogRetentionRequest,
    journal: &Journal,
) -> Result<KLogMaintenanceState, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    tokio::time::timeout_at(deadline, async {
        let http = reqwest::Client::new();
        let mut attempt = 0;
        loop {
            let port = ports[attempt % ports.len()];
            attempt += 1;
            let url = format!("http://127.0.0.1:{port}/klog/admin/retention");
            let read = http.get(&url).timeout(Duration::from_secs(2)).send_signed().await;
            let response = match read {
                Ok(response) if response.status().is_success() => {
                    let state: KLogMaintenanceState = response.json().await.map_err(error)?;
                    if !cleanup_retention_action(&state, request)? {
                        if state.retained_through == request.through { return Ok(state); }
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        continue;
                    }
                    http.post(&url).json(request).timeout(Duration::from_secs(2)).send_signed().await
                }
                other => other,
            };
            match response {
                Ok(response) if response.status().is_success() => {
                    let state: KLogMaintenanceState = response.json().await.map_err(error)?;
                    if cleanup_retention_action(&state, request)? {
                        return Err("retention write acknowledged without target".into());
                    }
                    journal.write(json!({"event":"retention_accepted","state":state}))?;
                }
                Ok(response) if matches!(response.status().as_u16(), 412 | 503 | 504) => {
                    journal.write(json!({"event":"retention_unknown","port":port,"status":response.status().as_u16(),"body":response.text().await.map_err(error)?}))?;
                }
                Ok(response) => return Err(format!("retention failed: {}", response.status())),
                Err(e) if e.is_timeout() || e.is_connect() || e.is_request() => {
                    journal.write(json!({"event":"retention_unknown","port":port,"error":e.to_string()}))?;
                }
                Err(e) => return Err(error(e)),
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }).await.map_err(|_| "retention backlog failed to converge within 20 seconds".to_string())?
}

#[test]
fn cleanup_retention_reconciles_only_exact_target_and_preserves_cas() {
    let request = KLogRetentionRequest {
        through: 20,
        expected_target: 10,
    };
    let state = |target, retained| KLogMaintenanceState {
        retention_target: target,
        retained_through: retained,
        ..Default::default()
    };
    assert_eq!(cleanup_retention_action(&state(10, 10), &request), Ok(true));
    assert_eq!(
        cleanup_retention_action(&state(20, 10), &request),
        Ok(false)
    );
    assert_eq!(
        cleanup_retention_action(&state(20, 20), &request),
        Ok(false)
    );
    for (target, retained) in [(11, 10), (21, 20), (9, 9), (10, 11), (20, 21)] {
        assert!(cleanup_retention_action(&state(target, retained), &request).is_err());
    }
}

async fn clean_once(
    port: u16,
    admins: &[u16],
    ledger: &Mutex<Ledger>,
    keep: usize,
    journal: &Journal,
) -> Result<bool, String> {
    let (prefix, retained) = {
        let ledger = ledger.lock().await;
        (ledger.consumable(keep), ledger.retained)
    };
    if prefix.is_empty() {
        return Ok(false);
    }
    verify_records(port, &prefix, retained, true, false, journal).await?;
    let target = prefix.last().unwrap().id;
    journal.write(json!({"event":"consumed","ids":prefix.iter().map(|r|r.id).collect::<Vec<_>>(),"previous":retained,"target":target}))?;
    let request = KLogRetentionRequest {
        through: target,
        expected_target: retained,
    };
    cleanup_retention(admins, &request, journal).await?;
    ledger.lock().await.retire(&prefix, target)?;
    journal.write(json!({"event":"retention_converged","target":target}))?;
    Ok(true)
}

async fn wait_count(
    ledger: &Mutex<Ledger>,
    count: u64,
    seconds: u64,
    failures: &Mutex<Vec<String>>,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(e) = failures.lock().await.first() {
            return Err(e.clone());
        }
        if ledger.lock().await.total >= count {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!("writer did not reach {count}"));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_position(
    node: &TestNode,
    goal: u64,
    snapshot_after: Option<u64>,
) -> Result<KLogHealthReport, String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let h = health(node).await?;
        if h.raft_error.is_some() {
            return Err(format!("Raft failed: {h:?}"));
        }
        if h.last_applied.is_some_and(|id| id.index >= goal)
            && snapshot_after.is_none_or(|old| h.snapshot.is_some_and(|id| id.index > old))
        {
            return Ok(h);
        }
        if Instant::now() >= deadline {
            return Err(format!("follower did not recover: {h:?}"));
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

#[cfg(unix)]
fn disk_usage(path: &Path, seen: &mut BTreeSet<(u64, u64)>) -> Result<(u64, u64), String> {
    use std::os::unix::fs::MetadataExt;
    let mut logical = 0;
    let mut allocated = 0;
    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(e) => return Err(error(e)),
    };
    for entry in entries {
        let entry = entry.map_err(error)?;
        let metadata = match entry.path().symlink_metadata() {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(error(e)),
        };
        if metadata.is_symlink() {
            return Err("unexpected symlink in test data directory".into());
        }
        if metadata.is_dir() {
            match disk_usage(&entry.path(), seen) {
                Ok((l, a)) => {
                    logical += l;
                    allocated += a;
                }
                Err(e) => return Err(e),
            }
        } else {
            logical += metadata.len();
            if seen.insert((metadata.dev(), metadata.ino())) {
                allocated += metadata.blocks() * 512;
            }
        }
    }
    Ok((logical, allocated))
}

#[cfg(not(unix))]
fn disk_usage(_path: &Path, _seen: &mut BTreeSet<(u64, u64)>) -> Result<(u64, u64), String> {
    Err("KLOG_TEST_NOT_RUN: cleanup resource probe requires Unix".into())
}

async fn settled_capacity(node: &TestNode) -> Result<KLogCapacityReport, String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let report = capacity(node).await?;
        match &report.state {
            klog::capacity::KLogCapacitySample::Ready { .. } => return Ok(report),
            klog::capacity::KLogCapacitySample::Error { message } => return Err(message.clone()),
            _ if Instant::now() >= deadline => {
                return Err("capacity did not become readable".into());
            }
            _ => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
}

async fn sample(node: &TestNode) -> Result<Value, String> {
    let pid = node.child.id().ok_or("missing live child PID")?;
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).map_err(error)?;
    let rss = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|line| line.split_whitespace().next())
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or("missing RSS sample")?
        * 1024;
    let path = node.data_dir.clone();
    let (logical, allocated) =
        tokio::task::spawn_blocking(move || disk_usage(&path, &mut BTreeSet::new()))
            .await
            .map_err(error)??;
    let report = settled_capacity(node).await?;
    let budget = report.snapshots.as_ref().ok_or("missing snapshot budget")?;
    if rss > 768 * 1024 * 1024
        || allocated > 512 * 1024 * 1024
        || budget.reserved_bytes > budget.limits.max_temporary_bytes
        || budget.peak_reserved_bytes > budget.limits.max_temporary_bytes
    {
        return Err("cleanup resource ceiling exceeded".into());
    }
    if matches!(
        report.state,
        klog::capacity::KLogCapacitySample::Error { .. }
    ) {
        return Err("capacity state read failed".into());
    }
    Ok(
        json!({"node":node.node_id,"rss_bytes":rss,"logical_bytes":logical,"allocated_bytes":allocated,"capacity":report,"at_ms":now_ms()}),
    )
}

async fn verify_nodes(
    nodes: &[TestNode],
    leader: usize,
    ledger: &Mutex<Ledger>,
    journal: &Journal,
) -> Result<Value, String> {
    let (rows, retained, retired, total, anchor) = {
        let l = ledger.lock().await;
        (
            l.live.iter().cloned().collect::<Vec<_>>(),
            l.retained,
            l.retired,
            l.total,
            l.anchor.clone(),
        )
    };
    if rows.is_empty() {
        return Err("no protected tail to verify".into());
    }
    let goal = health(&nodes[leader])
        .await?
        .last_applied
        .ok_or("missing leader applied")?
        .index;
    let mut samples = Vec::new();
    for node in nodes {
        wait_position(node, goal, None).await?;
        verify_records(node.rpc_port, &rows, retained, false, false, journal).await?;
        verify_records(node.rpc_port, &rows, retained, false, true, journal).await?;
        if retained > 0 {
            let e = client(node.rpc_port)
                .query_log(KLogQueryRequest {
                    start_id: Some(retained),
                    ..Default::default()
                })
                .await
                .expect_err("trimmed range must be rejected");
            if e.error_code != KLogErrorCode::LogTrimmed {
                return Err(format!("unexpected trimmed response: {e}"));
            }
        }
        let meta = client(node.rpc_port)
            .query_meta(KLogMetaQueryRequest {
                key: Some("cleanup/sentinel".into()),
                ..Default::default()
            })
            .await
            .map_err(error)?;
        if meta.items.len() != 1
            || meta.items[0].value != "never-retire-meta"
            || meta.items[0].revision != 1
            || meta.revision != 1
        {
            return Err("retention changed protected metadata".into());
        }
        let c = settled_capacity(node).await?;
        let state = c.state.as_ready().ok_or("missing settled capacity state")?;
        if state.retention_pending
            || state.retention.retained_through != retained
            || state.retention.retention_target != retained
            || state.retention.logs_removed != retired
        {
            return Err(format!(
                "retention counters or progress mismatch: {state:?}"
            ));
        }
        if let Some(anchor) = &anchor
            && now_ms().saturating_sub(anchor.started_ms) < TTL_MS - 10_000
        {
            let rpc = client(node.rpc_port);
            cleanup_anchor(anchor, journal, Duration::from_secs(15), || {
                rpc.append_log(anchor.request.clone())
            })
            .await?;
        }
        samples.push(sample(node).await?);
    }
    let result = json!({"total":total,"retired":retired,"retained_through":retained,"verified_live":rows.len(),"nodes":samples});
    journal.write(json!({"event":"verified","result":result}))?;
    Ok(result)
}

async fn run(config: Config) -> Result<(), String> {
    require_localhost()?;
    if !cfg!(target_os = "linux") {
        return Err("KLOG_TEST_NOT_RUN: cleanup resource probe requires Linux".into());
    }
    config.validate()?;
    let root = unique_tmp_path("retention_cleanup");
    std::fs::create_dir_all(&root).map_err(error)?;
    let journal = Arc::new(Journal(std::sync::Mutex::new(
        std::fs::File::create(root.join("cleanup-history.jsonl")).map_err(error)?,
    )));
    let result = run_inner(config.clone(), &root, journal.clone()).await;
    journal
        .write(json!({"event":"outcome","passed":result.is_ok(),"error":result.as_ref().err()}))?;
    if result.is_ok() && !keep_test_data() {
        std::fs::remove_dir_all(&root).map_err(error)?;
    }
    result
}

async fn run_inner(config: Config, root: &Path, journal: Arc<Journal>) -> Result<(), String> {
    let ports = choose_unique_ports(3)?;
    let cluster = format!("cleanup_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    for node in &mut nodes {
        configure(node)?;
        restart_node(node).await?;
    }
    let elected = wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
    let leader = nodes.iter().position(|n| n.node_id == elected).unwrap();
    let lagger = nodes.iter().position(|n| n.node_id != elected).unwrap();
    let rpc = nodes[leader].rpc_port;
    let admins = nodes.iter().map(|n| n.admin_port).collect::<Vec<_>>();
    client(rpc)
        .put_meta(KLogMetaPutRequest {
            key: "cleanup/sentinel".into(),
            value: "never-retire-meta".into(),
            expected_revision: Some(0),
        })
        .await
        .map_err(error)?;
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    for sequence in 1..=config.keep as u64 + 256 {
        ledger
            .lock()
            .await
            .acknowledge(write_one(rpc, sequence, &journal).await?)?;
    }
    let goal = health(&nodes[leader]).await?.last_applied.unwrap().index;
    for node in &nodes {
        wait_position(node, goal, None).await?;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let control = Arc::new(Mutex::new(()));
    let failures = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn({
        let (ledger, stop, journal, failures) = (
            ledger.clone(),
            stop.clone(),
            journal.clone(),
            failures.clone(),
        );
        let rate = config.rate;
        async move {
            let result = async {
                let mut sequence = ledger.lock().await.total + 1;
                let mut timer = tokio::time::interval(Duration::from_secs_f64(1.0 / rate as f64));
                timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                while !stop.load(Ordering::Relaxed) {
                    timer.tick().await;
                    let record = write_one(rpc, sequence, &journal).await?;
                    ledger.lock().await.acknowledge(record)?;
                    sequence += 1;
                    if sequence > 205_000 {
                        return Err("cleanup total write budget exceeded".into());
                    }
                }
                Ok::<_, String>(())
            }
            .await;
            if let Err(e) = &result {
                failures.lock().await.push(e.clone());
            }
            result
        }
    });
    tasks.spawn({
        let (ledger, stop, journal, failures, control) = (
            ledger.clone(),
            stop.clone(),
            journal.clone(),
            failures.clone(),
            control.clone(),
        );
        let keep = config.keep;
        let admins = admins.clone();
        async move {
            let result = async {
                while !stop.load(Ordering::Relaxed) {
                    {
                        let _guard = control.lock().await;
                        clean_once(rpc, &admins, &ledger, keep, &journal).await?;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Ok::<_, String>(())
            }
            .await;
            if let Err(e) = &result {
                failures.lock().await.push(e.clone());
            }
            result
        }
    });
    let began = Instant::now();
    let mut windows = Vec::new();
    let mut recovery_cleaned = 0;
    let mut restart_cleaned = 0;
    let mut recovery_written = 0;
    let mut restart_written = 0;
    let exercise = async {
        let mut round = 0;
        loop {
            let old = health(&nodes[lagger]).await?.last_applied.unwrap().index;
            nodes[lagger].stop().await;
            let before = ledger.lock().await.total;
            wait_count(&ledger, before + 256, 256 / config.rate + 40, &failures).await?;
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                if health(&nodes[leader])
                    .await?
                    .purged
                    .is_some_and(|id| id.index > old)
                {
                    break;
                }
                if Instant::now() > deadline {
                    return Err("offline follower did not cross the purge boundary".into());
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            let goal = health(&nodes[leader]).await?.last_applied.unwrap().index;
            let recovery_before = ledger.lock().await.total;
            let recovery_retired = ledger.lock().await.retired;
            restart_node(&mut nodes[lagger]).await?;
            let installed = wait_position(&nodes[lagger], goal, Some(old)).await?;
            let recovery_writes = ledger.lock().await.total - recovery_before;
            let recovery_gc = ledger.lock().await.retired - recovery_retired;
            recovery_cleaned += recovery_gc;
            recovery_written += recovery_writes;
            journal.write(json!({
                "event":"snapshot_catchup", "round":round, "offline_applied":old,
                "installed":installed.snapshot, "writes_during_recovery":recovery_writes,
                "retired_during_recovery":recovery_gc
            }))?;
            let restart_before = ledger.lock().await.total;
            let restart_retired = ledger.lock().await.retired;
            restart_node(&mut nodes[lagger]).await?;
            wait_position(&nodes[lagger], goal, None).await?;
            let restart_writes = ledger.lock().await.total - restart_before;
            let restart_gc = ledger.lock().await.retired - restart_retired;
            restart_cleaned += restart_gc;
            restart_written += restart_writes;
            journal.write(json!({
                "event":"restarted", "round":round, "writes_during_restart":restart_writes,
                "retired_during_restart":restart_gc
            }))?;
            let window = {
                let _guard = control.lock().await;
                verify_nodes(&nodes, leader, &ledger, &journal).await?
            };
            windows.push(window);
            cleanup::resource_trends(&windows)?;
            round += 1;
            if round >= config.cycles && began.elapsed() >= Duration::from_secs(config.seconds) {
                break;
            }
        }
        Ok::<_, String>(())
    }
    .await;
    stop.store(true, Ordering::Relaxed);
    while let Some(joined) = tasks.join_next().await {
        joined.map_err(error)??;
    }
    exercise?;
    if recovery_cleaned == 0
        || restart_cleaned == 0
        || recovery_written == 0
        || restart_written == 0
    {
        return Err(
            "no acknowledged writes or retention progress overlapped recovery/restart".into(),
        );
    }
    if let Some(e) = failures.lock().await.first() {
        return Err(e.clone());
    }
    while clean_once(rpc, &admins, &ledger, config.keep, &journal).await? {}
    let final_state = verify_nodes(&nodes, leader, &ledger, &journal).await?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let mut settled = true;
        for node in &nodes {
            let c = capacity(node).await?;
            settled &= c.state.as_ready().is_some_and(|s| {
                !s.retention_pending
                    && s.expired_requests_sampled == 0
                    && !s.expired_requests_has_more
            });
        }
        if settled {
            break;
        }
        if Instant::now() > deadline {
            return Err("expired-request backlog failed to converge".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let gc = settled_capacity(&nodes[leader])
        .await?
        .state
        .as_ready()
        .ok_or("missing final capacity")?
        .retention
        .dedup_removed;
    if config.require_gc && (began.elapsed() < Duration::from_secs(config.seconds) || gc == 0) {
        return Err("real TTL GC was not observed for the required duration".into());
    }
    let mut all_windows = windows.clone();
    all_windows.push(final_state.clone());
    let trends = cleanup::resource_trends(&all_windows)?;
    let (expected_rows, expected_retained, expected_removed, total) = {
        let l = ledger.lock().await;
        (
            l.live.iter().cloned().collect::<Vec<_>>(),
            l.retained,
            l.retired,
            l.total,
        )
    };
    if expected_rows.len() != config.keep || total != expected_removed + config.keep as u64 {
        return Err("final retained working set differs from keep budget".into());
    }
    let dedup_limit =
        total.min(config.rate * (TTL_MS / 1000 + 1) + cleanup::MAX_PENDING as u64) as usize;
    let mut stopped = Vec::new();
    for node in &mut nodes {
        let pid = node.child.id().ok_or("missing child to stop")?;
        if !tokio::process::Command::new("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .status()
            .await
            .map_err(error)?
            .success()
        {
            return Err("SIGTERM failed".into());
        }
        let exit = tokio::time::timeout(Duration::from_secs(10), node.child.wait())
            .await
            .map_err(error)?
            .map_err(error)?;
        if !exit.success() {
            return Err(format!("unclean final shutdown: {exit}"));
        }
        let stage = node.data_dir.join("state_store.rocks/.snapshot-work");
        let generations = node.data_dir.join("state_store.rocks/generations");
        if std::fs::read_dir(stage).map_err(error)?.count() != 0
            || std::fs::read_dir(generations).map_err(error)?.count() != 1
        {
            return Err("snapshot scratch or retired generation leaked".into());
        }
        let path = node.data_dir.join("state_store.rocks");
        let expected = expected_rows.clone();
        let runtime = tokio::runtime::Handle::current();
        let dedup_count = tokio::task::spawn_blocking(move || {
            runtime.block_on(async move {
                let store = RocksDbStateStore::open(path)?;
                let meta = store
                    .load_state_machine_meta()
                    .await
                    .map_err(error)?
                    .ok_or("missing reopened state")?;
                if meta.maintenance.retained_through != expected_retained
                    || meta.maintenance.retention_target != expected_retained
                    || meta.maintenance.logs_removed != expected_removed
                {
                    return Err("cleanup state changed across final reopen".into());
                }
                let rows = store
                    .query(
                        klog::state_store::KLogQuery {
                            limit: expected.len() + 1,
                            ..Default::default()
                        },
                        &mut KLogQueryBudget::new(Default::default()),
                    )
                    .await
                    .map_err(error)?;
                check_page(
                    &expected,
                    &rows,
                    expected_retained,
                    meta.maintenance.retained_through,
                )?;
                let keys = store
                    .expired_requests(u64::MAX, dedup_limit + 1)
                    .await
                    .map_err(error)?;
                if keys.len() > dedup_limit {
                    return Err("dedup working set exceeded rate/TTL allowance".into());
                }
                Ok::<_, String>(keys.len())
            })
        })
        .await
        .map_err(error)??;
        stopped.push(json!({"node":node.node_id,"clean_shutdown":true,"scratch_entries":0,"generations":1,
            "reopened_live_count":expected_rows.len(),"dedup_count":dedup_count,"dedup_limit":dedup_limit}));
    }
    let output = json!({"schema_version":1,"status":"passed","config":config,"elapsed_seconds":began.elapsed().as_secs_f64(),
        "cycles":windows.len(),"gc_removed":gc,"gc_scope":if config.require_gc {"real wall clock"} else {"TTL protection only; expiry tested by logical-clock model"},
        "windows":windows,"final":final_state,"shutdown":stopped,"resource_trends":trends,"overlap_retired":{"recovery":recovery_cleaned,"restart":restart_cleaned},"overlap_writes":{"recovery":recovery_written,"restart":restart_written},"resource_scope":"phase samples only; ceilings are test guards, not production SLO or proof of a plateau"});
    std::fs::write(
        root.join("cleanup-report.json"),
        serde_json::to_vec_pretty(&output).map_err(error)?,
    )
    .map_err(error)?;
    println!(
        "KLOG_CLEANUP_RESULT {}",
        json!({"report":root.join("cleanup-report.json"),"cycles":output["cycles"],"gc_removed":gc})
    );
    Ok(())
}

#[tokio::test]
async fn retention_gc_snapshot_recovery_cycles() -> Result<(), String> {
    run(Config::quick()).await
}

#[tokio::test]
#[ignore = "manual cleanup soak crosses the real five-minute dedup TTL"]
async fn retention_gc_cleanup_soak() -> Result<(), String> {
    run(Config::soak()?).await
}

#[test]
fn cleanup_soak_config_rejects_short_or_unbounded_runs() {
    let mut c = Config {
        seconds: 660,
        rate: 10,
        keep: 256,
        cycles: 3,
        require_gc: true,
    };
    assert!(c.validate().is_ok());
    c.seconds = 300;
    assert!(c.validate().is_err());
    c.seconds = 86400;
    assert!(c.validate().is_err());
    c.rate = 1;
    assert!(c.validate().is_ok());
    c.keep = 4096;
    assert!(c.validate().is_err());
}

#[tokio::test]
async fn cleanup_query_retries_only_transient_errors_within_budget() -> Result<(), String> {
    let root = unique_tmp_path("cleanup_query_retry");
    std::fs::create_dir_all(&root).map_err(error)?;
    let journal = Journal(std::sync::Mutex::new(
        std::fs::File::create(root.join("cleanup-history.jsonl")).map_err(error)?,
    ));
    let request = KLogQueryRequest {
        strong_read: Some(true),
        ..Default::default()
    };
    let failure = |code, retryable| klog::rpc::KLogClientError {
        endpoint: "fixture".into(),
        method: "klog.log.query".into(),
        http_status: Some(200),
        error_code: code,
        message: "fixture error".into(),
        retryable,
        leader_hint: None,
        trace_id: "fixture".into(),
    };
    let page: KLogQueryResponse =
        serde_json::from_value(json!({"items":[],"next_id":null,"retained_through":0}))
            .map_err(error)?;
    let mut responses = std::collections::VecDeque::from([
        Err(failure(KLogErrorCode::Unavailable, true)),
        Ok(page),
    ]);
    let result = cleanup_page(&request, &journal, Duration::from_secs(1), || {
        std::future::ready(responses.pop_front().expect("unexpected retry"))
    })
    .await?;
    assert!(result.items.is_empty());
    assert!(responses.is_empty());
    for (code, retryable, strong) in [
        (KLogErrorCode::LogTrimmed, true, true),
        (KLogErrorCode::Unavailable, false, true),
        (KLogErrorCode::Unavailable, true, false),
    ] {
        let mut calls = 0;
        let request = KLogQueryRequest {
            strong_read: Some(strong),
            ..Default::default()
        };
        assert!(
            cleanup_page(&request, &journal, Duration::from_secs(1), || {
                calls += 1;
                std::future::ready(Err(failure(code, retryable)))
            })
            .await
            .is_err()
        );
        assert_eq!(calls, 1);
    }
    let exhausted = cleanup_page(&request, &journal, Duration::from_millis(10), || {
        std::future::ready(Err(failure(KLogErrorCode::Unavailable, true)))
    })
    .await
    .unwrap_err();
    assert!(exhausted.contains("deadline exceeded"));
    let hanging = cleanup_page(&request, &journal, Duration::from_millis(10), || {
        std::future::pending()
    })
    .await
    .unwrap_err();
    assert!(hanging.contains("deadline exceeded"));
    let events: Vec<Value> = std::fs::read_to_string(root.join("cleanup-history.jsonl"))
        .map_err(error)?
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(
        events
            .iter()
            .filter(|r| r["event"] == "query_retry")
            .count(),
        2
    );
    assert_eq!(
        events
            .iter()
            .filter(|r| r["event"] == "query_recovered")
            .count(),
        1
    );
    drop(journal);
    std::fs::remove_dir_all(root).map_err(error)?;
    Ok(())
}
