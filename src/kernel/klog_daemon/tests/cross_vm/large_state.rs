use super::*;
use klog::capacity::{CAPACITY_PATH, KLogCapacityReport};
use klog::error::KLogErrorCode;
use klog::network::{
    KLogMetaDeleteRequest, KLogMetaPutRequest, KLogMetaQueryRequest, KLogMetaQueryResponse,
};
use klog::rpc::{KLogClient, KLogClientError};
use klog::{KLogEntry, KLogMetaEntry};
use rand::{Rng, SeedableRng};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[allow(dead_code)]
#[path = "../../src/bin/klog_bench/stats.rs"]
mod stats;
use stats::LatencyHistogram;

const META_KEYS: u64 = 1_000;
const SNAPSHOT_INTERVAL: u64 = 5_000;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scale {
    TwentyK,
    HundredK,
    FiveHundredK,
    Soak,
}
impl Scale {
    fn catchup_seconds(self) -> u64 {
        if self.entries() == 500_000 { 600 } else { 120 }
    }
    fn entries(self) -> u64 {
        match self {
            Self::TwentyK => 20_000,
            Self::HundredK => 100_000,
            Self::FiveHundredK | Self::Soak => 500_000,
        }
    }
    fn concurrent_entries(self) -> u64 {
        match self {
            Self::TwentyK => 3_968,
            Self::HundredK => 32_768,
            Self::FiveHundredK | Self::Soak => 131_072,
        }
    }
    fn snapshot_bytes(self) -> u64 {
        (match self {
            Self::TwentyK => 128,
            Self::HundredK => 256,
            Self::FiveHundredK | Self::Soak => 2048,
        }) * 1024
            * 1024
    }
    fn temporary_bytes(self) -> u64 {
        (match self {
            Self::TwentyK => 512,
            Self::HundredK => 1024,
            Self::FiveHundredK | Self::Soak => 8192,
        }) * 1024
            * 1024
    }
}
#[path = "snapshot_cycles.rs"]
mod cycles;
#[path = "soak.rs"]
pub(super) mod soak;

type Journal = Arc<Mutex<fs::File>>;

pub(super) fn configure(config: &mut toml::Value, scale: Scale) {
    config["storage"].as_table_mut().unwrap().insert(
        "snapshots".into(),
        toml::Value::Table(toml::map::Map::from_iter([
            (
                "max_snapshot_bytes".into(),
                (scale.snapshot_bytes() as i64).into(),
            ),
            (
                "max_temporary_bytes".into(),
                (scale.temporary_bytes() as i64).into(),
            ),
        ])),
    );
    let raft = config
        .as_table_mut()
        .unwrap()
        .entry("raft")
        .or_insert_with(|| toml::Value::Table(Default::default()))
        .as_table_mut()
        .unwrap();
    for (key, value) in [
        (
            "snapshot_policy",
            format!("since_last:{SNAPSHOT_INTERVAL}").into(),
        ),
        ("max_in_snapshot_log_to_keep", 1.into()),
        ("purge_batch_size", 1.into()),
        (
            "install_snapshot_timeout_ms",
            if scale.entries() == 500_000 {
                300000.into()
            } else {
                30000.into()
            },
        ),
        ("election_timeout_min_ms", 1000.into()),
        ("election_timeout_max_ms", 2000.into()),
        ("heartbeat_interval_ms", 250.into()),
    ] {
        raft.insert(key.into(), value);
    }
}

fn payload(seq: u64) -> String {
    let mut rng = rand::rngs::StdRng::seed_from_u64(seq);
    let mut bytes = [0_u8; 1024];
    rng.fill(&mut bytes);
    for byte in &mut bytes {
        *byte = b'!' + *byte % 90;
    }
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn request(run: &str, seq: u64) -> KLogAppendRequest {
    KLogAppendRequest {
        message: payload(seq),
        request_id: Some(format!("{run}-large-{seq}")),
        timestamp: Some(seq),
        node_id: Some(9001),
        level: Some(klog::KLogLevel::Info),
        source: Some("vm-large".into()),
        attrs: Some(BTreeMap::from([("sequence".into(), seq.to_string())])),
    }
}

fn journal(file: &Journal, value: Value) -> Result<(), String> {
    let mut file = file.lock().map_err(error)?;
    writeln!(file, "{value}").map_err(error)?;
    file.sync_data().map_err(error)
}

#[derive(Clone, Default)]
struct Ledger {
    logs: BTreeMap<u64, u64>,
    sequences: BTreeMap<u64, u64>,
    meta: BTreeMap<String, (String, u64)>,
    revision: u64,
    conflicts: u64,
}

impl Ledger {
    fn acknowledge(&mut self, id: u64, seq: u64) -> Result<(), String> {
        if self.logs.get(&id).is_some_and(|old| *old != seq)
            || self.sequences.get(&seq).is_some_and(|old| *old != id)
        {
            return Err("acknowledged request has inconsistent ID/content".into());
        }
        self.logs.insert(id, seq);
        self.sequences.insert(seq, id);
        Ok(())
    }

    fn check_log(&self, run: &str, entry: &KLogEntry) -> Result<(), String> {
        let seq = *self.logs.get(&entry.id).ok_or("unexpected log ID")?;
        let expected = request(run, seq);
        if entry.message != expected.message
            || entry.request_id != expected.request_id
            || entry.timestamp != seq
            || entry.node_id != 9001
            || entry.level != klog::KLogLevel::Info
            || entry.source != expected.source
            || entry.attrs != expected.attrs.unwrap()
        {
            return Err(format!("full log contents differ at {}", entry.id));
        }
        Ok(())
    }

    fn check_meta(&self, actual: &[KLogMetaEntry], revision: u64) -> Result<(), String> {
        let mapped: BTreeMap<_, _> = actual
            .iter()
            .map(|item| (item.key.clone(), (item.value.clone(), item.revision)))
            .collect();
        if revision != self.revision
            || mapped.len() != actual.len()
            || mapped != self.meta
            || actual.windows(2).any(|items| items[0].key >= items[1].key)
        {
            return Err(
                "meta key/value/revision history differs from successful CAS operations".into(),
            );
        }
        Ok(())
    }
}

fn conflict(result: KLogClientError) -> Result<(), String> {
    if result.error_code != KLogErrorCode::VersionConflict || result.retryable {
        return Err(format!("unexpected CAS outcome: {result}"));
    }
    Ok(())
}

fn retry_meta_error(error: &KLogClientError) -> bool {
    error.retryable
        && matches!(
            error.error_code,
            KLogErrorCode::LeaderUnavailable | KLogErrorCode::NotLeader | KLogErrorCode::Overloaded
        )
}

async fn retry_meta_conflict<
    T: std::fmt::Debug,
    F: std::future::Future<Output = Result<T, KLogClientError>>,
    R: std::future::Future<Output = Result<KLogMetaQueryResponse, KLogClientError>>,
>(
    file: &Journal,
    phase: &str,
    expected: MetaTransition<'_>,
    retried: &AtomicU64,
    mut call: impl FnMut() -> F,
    mut read: impl FnMut() -> R,
) -> Result<(), String> {
    timeout(Duration::from_secs(30), async {
        let mut uncertain = false;
        for attempt in 0..128 {
            let response = call().await;
            journal(file, json!({"event":"meta-conflict-attempt","phase":phase,"key":expected.key,"attempt":attempt,"response":format!("{response:?}")}))?;
            let failure = response.err().ok_or("stale CAS unexpectedly succeeded")?;
            let rejected = failure.error_code == KLogErrorCode::VersionConflict && !failure.retryable;
            if !rejected && !retry_meta_error(&failure) && !uncertain_meta(&failure) {
                return Err(format!("unexpected CAS rejection outcome: {failure}"));
            }
            uncertain |= uncertain_meta(&failure);
            if uncertain {
                let observed = loop {
                    let response = read().await;
                    journal(file, json!({"event":"meta-conflict-read","phase":phase,"key":expected.key,"response":format!("{response:?}")}))?;
                    match response {
                        Ok(observed) => break observed,
                        Err(e) if retry_meta_error(&e) || uncertain_meta(&e) => sleep(Duration::from_millis(250)).await,
                        Err(e) => return Err(error(e)),
                    }
                };
                if expected.confirm(&observed)? != Confirmation::Unchanged {
                    return Err("rejected CAS changed the value or global revision".into());
                }
            }
            if rejected {
                if uncertain { retried.fetch_add(1, Ordering::Relaxed); }
                journal(file, json!({"event":"meta-conflict","phase":phase,"key":expected.key,"after_unknown":uncertain,"error":failure.to_string()}))?;
                return Ok(());
            }
            sleep(Duration::from_millis(250)).await;
        }
        Err("CAS rejection retry budget exhausted".into())
    }).await.map_err(|_| "CAS rejection deadline expired without explicit conflict".to_string())?
}

fn uncertain_meta(error: &KLogClientError) -> bool {
    error.retryable
        && matches!(
            error.error_code,
            KLogErrorCode::Timeout | KLogErrorCode::Unavailable
        )
}

#[derive(Debug, PartialEq, Eq)]
enum Confirmation {
    Unchanged,
    Applied,
    OtherWinner,
}

struct MetaTransition<'a> {
    key: &'a str,
    before: Option<(&'a str, u64)>,
    after: Option<(&'a str, u64)>,
    revision: u64,
}

impl MetaTransition<'_> {
    fn confirm(&self, observed: &KLogMetaQueryResponse) -> Result<Confirmation, String> {
        if observed.next_cursor.is_some()
            || observed.items.len() > 1
            || observed.items.iter().any(|m| m.key != self.key)
        {
            return Err("CAS confirmation returned an unexpected key or page".into());
        }
        let value = observed
            .items
            .first()
            .map(|m| (m.value.as_str(), m.revision));
        if observed.revision == self.revision && value == self.before {
            return Ok(Confirmation::Unchanged);
        }
        if observed.revision == self.revision + 1 {
            if value == self.after {
                return Ok(Confirmation::Applied);
            }
            if self.before.is_some()
                && self.after.is_some()
                && value.is_some_and(|(_, revision)| revision == observed.revision)
            {
                return Ok(Confirmation::OtherWinner);
            }
        }
        Err("CAS confirmation found an unexpected value or global revision".into())
    }
}

async fn confirmed_meta<
    T: std::fmt::Debug,
    F: std::future::Future<Output = Result<T, KLogClientError>>,
>(
    client: &KLogClient,
    file: &Journal,
    phase: &str,
    transition: MetaTransition<'_>,
    resolved: &AtomicU64,
    mut call: impl FnMut() -> F,
) -> Result<Result<Option<T>, KLogClientError>, String> {
    timeout(Duration::from_secs(30), async {
        let mut uncertain = false;
        for attempt in 0..128 {
            let response = call().await;
            journal(file, json!({"event":"meta-attempt","phase":phase,"attempt":attempt,"response":format!("{response:?}")}))?;
            let mut failure = match response {
                Ok(reply) => return Ok(Ok(Some(reply))),
                Err(e) => e,
            };
            uncertain |= uncertain_meta(&failure);
            if uncertain_meta(&failure) || (uncertain && failure.error_code == KLogErrorCode::VersionConflict) {
                let observed = loop {
                    let read = client.query_meta(KLogMetaQueryRequest {
                        key: Some(transition.key.into()), strong_read: Some(true), ..Default::default()
                    }).await;
                    journal(file, json!({"event":"meta-confirm-read","phase":phase,"key":transition.key,"response":format!("{read:?}")}))?;
                    match read {
                        Ok(value) => break value,
                        Err(e) if retry_meta_error(&e) || uncertain_meta(&e) => sleep(Duration::from_millis(250)).await,
                        Err(e) => return Err(error(e)),
                    }
                };
                let confirmation = transition.confirm(&observed)?;
                journal(file, json!({"event":"meta-confirmed","phase":phase,"key":transition.key,"outcome":format!("{confirmation:?}"),"observed":observed}))?;
                match confirmation {
                    Confirmation::Applied => {
                        resolved.fetch_add(1, Ordering::Relaxed);
                        return Ok(Ok(None));
                    }
                    Confirmation::OtherWinner => {
                        resolved.fetch_add(1, Ordering::Relaxed);
                        failure.error_code = KLogErrorCode::VersionConflict;
                        failure.retryable = false;
                        failure.message = "CAS loser confirmed by linearizable value/revision read".into();
                        return Ok(Err(failure));
                    }
                    Confirmation::Unchanged => {}
                }
            } else if !retry_meta_error(&failure) {
                return Ok(Err(failure));
            }
            sleep(Duration::from_millis(250)).await;
        }
        Err("CAS confirmation retry budget exhausted".into())
    }).await.map_err(|_| "CAS confirmation deadline expired with an unconfirmed outcome".to_string())?
}

async fn seed_meta(client: &KLogClient, ledger: &mut Ledger, file: &Journal) -> Result<(), String> {
    for index in 0..META_KEYS {
        let req = KLogMetaPutRequest {
            key: format!("vm-meta/{index:05}"),
            value: payload(index + 100_000),
            expected_revision: Some(0),
        };
        journal(
            file,
            json!({"event":"meta-intent","phase":"baseline","request":req}),
        )?;
        let reply = client.put_meta(req.clone()).await.map_err(error)?;
        journal(
            file,
            json!({"event":"meta-ack","phase":"baseline","response":reply}),
        )?;
        ledger.revision += 1;
        if reply.key != req.key || reply.revision != ledger.revision {
            return Err("meta seed revision skipped".into());
        }
        ledger.meta.insert(req.key, (req.value, reply.revision));
    }
    Ok(())
}

async fn meta_history(
    clients: &[Arc<KLogClient>; 2],
    ledger: &mut Ledger,
    range: std::ops::Range<u64>,
    file: &Journal,
    phase: &str,
    origin: Instant,
) -> Result<Value, String> {
    let mut latencies = LatencyHistogram::default();
    let mut intervals = Vec::new();
    let resolved = AtomicU64::new(0);
    let rejected_after_unknown = AtomicU64::new(0);
    for index in range {
        let key = format!("vm-meta/{index:05}");
        let old = ledger.meta.get(&key).ok_or("CAS key missing")?.clone();
        let left = KLogMetaPutRequest {
            key: key.clone(),
            value: format!("{phase}/left/{index}"),
            expected_revision: Some(old.1),
        };
        let right = KLogMetaPutRequest {
            value: format!("{phase}/right/{index}"),
            ..left.clone()
        };
        journal(
            file,
            json!({"event":"cas-race-intent","phase":phase,"left":left,"right":right}),
        )?;
        let start = origin.elapsed().as_micros() as u64;
        let (a, b) = tokio::join!(
            confirmed_meta(
                &clients[0],
                file,
                phase,
                MetaTransition {
                    key: &key,
                    before: Some((&old.0, old.1)),
                    after: Some((&left.value, ledger.revision + 1)),
                    revision: ledger.revision,
                },
                &resolved,
                || clients[0].put_meta(left.clone())
            ),
            confirmed_meta(
                &clients[1],
                file,
                phase,
                MetaTransition {
                    key: &key,
                    before: Some((&old.0, old.1)),
                    after: Some((&right.value, ledger.revision + 1)),
                    revision: ledger.revision,
                },
                &resolved,
                || clients[1].put_meta(right.clone())
            )
        );
        let (a, b) = (a?, b?);
        let end = origin.elapsed().as_micros() as u64;
        latencies.record(end - start);
        intervals.push((start, end));
        journal(
            file,
            json!({"event":"cas-race-result","phase":phase,"start_us":start,"end_us":end,"left":format!("{a:?}"),"right":format!("{b:?}")}),
        )?;
        let (reply, winner) = match (a, b) {
            (Ok(ok), Err(rejected)) => {
                conflict(rejected)?;
                (ok, left.value)
            }
            (Err(rejected), Ok(ok)) => {
                conflict(rejected)?;
                (ok, right.value)
            }
            other => {
                return Err(format!(
                    "CAS race did not have exactly one winner: {other:?}"
                ));
            }
        };
        ledger.revision += 1;
        if reply
            .as_ref()
            .is_some_and(|reply| reply.key != key || reply.revision != ledger.revision)
        {
            return Err("CAS revision did not advance exactly once".into());
        }
        ledger.conflicts += 1;
        let stale_delete = KLogMetaDeleteRequest {
            key: key.clone(),
            expected_revision: Some(old.1),
        };
        journal(
            file,
            json!({"event":"meta-intent","phase":phase,"operation":"stale-delete","request":stale_delete}),
        )?;
        retry_meta_conflict(
            file,
            phase,
            MetaTransition {
                key: &key,
                before: Some((&winner, ledger.revision)),
                after: Some((&winner, ledger.revision)),
                revision: ledger.revision,
            },
            &rejected_after_unknown,
            || clients[0].delete_meta(stale_delete.clone()),
            || {
                clients[0].query_meta(KLogMetaQueryRequest {
                    key: Some(key.clone()),
                    strong_read: Some(true),
                    ..Default::default()
                })
            },
        )
        .await?;
        ledger.conflicts += 1;
        let deletion = KLogMetaDeleteRequest {
            key: key.clone(),
            expected_revision: Some(ledger.revision),
        };
        journal(
            file,
            json!({"event":"meta-intent","phase":phase,"operation":"delete","request":deletion}),
        )?;
        let deleted = confirmed_meta(
            &clients[0],
            file,
            phase,
            MetaTransition {
                key: &key,
                before: Some((&winner, ledger.revision)),
                after: None,
                revision: ledger.revision,
            },
            &resolved,
            || clients[0].delete_meta(deletion.clone()),
        )
        .await?
        .map_err(error)?;
        journal(
            file,
            json!({"event":"meta-delete-result","phase":phase,"confirmed_by_read":deleted.is_none(),"response":deleted}),
        )?;
        if deleted.as_ref().is_some_and(|deleted| {
            !deleted.existed
                || deleted
                    .prev_meta
                    .as_ref()
                    .is_none_or(|m| m.value != winner || m.revision != ledger.revision)
        }) {
            return Err("CAS delete returned wrong predecessor".into());
        }
        ledger.revision += 1;
        let recreated = KLogMetaPutRequest {
            key: key.clone(),
            value: format!("{phase}/recreated/{index}"),
            expected_revision: Some(0),
        };
        journal(
            file,
            json!({"event":"meta-intent","phase":phase,"operation":"recreate","request":recreated}),
        )?;
        let created = confirmed_meta(
            &clients[1],
            file,
            phase,
            MetaTransition {
                key: &key,
                before: None,
                after: Some((&recreated.value, ledger.revision + 1)),
                revision: ledger.revision,
            },
            &resolved,
            || clients[1].put_meta(recreated.clone()),
        )
        .await?
        .map_err(error)?;
        journal(
            file,
            json!({"event":"meta-result","phase":phase,"confirmed_by_read":created.is_none(),"response":created}),
        )?;
        ledger.revision += 1;
        if created
            .as_ref()
            .is_some_and(|created| created.key != key || created.revision != ledger.revision)
        {
            return Err("delete/recreate lost global revision".into());
        }
        ledger
            .meta
            .insert(key.clone(), (recreated.value.clone(), ledger.revision));
        let stale = KLogMetaPutRequest {
            key: key.clone(),
            value: "must-not-appear".into(),
            expected_revision: Some(old.1),
        };
        journal(
            file,
            json!({"event":"meta-intent","phase":phase,"operation":"aba","request":stale}),
        )?;
        retry_meta_conflict(
            file,
            phase,
            MetaTransition {
                key: &key,
                before: Some((&recreated.value, ledger.revision)),
                after: Some((&recreated.value, ledger.revision)),
                revision: ledger.revision,
            },
            &rejected_after_unknown,
            || clients[0].put_meta(stale.clone()),
            || {
                clients[0].query_meta(KLogMetaQueryRequest {
                    key: Some(key.clone()),
                    strong_read: Some(true),
                    ..Default::default()
                })
            },
        )
        .await?;
        ledger.conflicts += 1;
        if index % 4 == 0 {
            let deletion = KLogMetaDeleteRequest {
                key: key.clone(),
                expected_revision: Some(ledger.revision),
            };
            journal(
                file,
                json!({"event":"meta-intent","phase":phase,"operation":"final-delete","request":deletion}),
            )?;
            let response = confirmed_meta(
                &clients[1],
                file,
                phase,
                MetaTransition {
                    key: &key,
                    before: Some((&recreated.value, ledger.revision)),
                    after: None,
                    revision: ledger.revision,
                },
                &resolved,
                || clients[1].delete_meta(deletion.clone()),
            )
            .await?
            .map_err(error)?;
            journal(
                file,
                json!({"event":"meta-delete-result","phase":phase,"confirmed_by_read":response.is_none(),"response":response}),
            )?;
            if response.as_ref().is_some_and(|response| {
                !response.existed
                    || response.key != key
                    || response
                        .prev_meta
                        .as_ref()
                        .is_none_or(|m| m.value != recreated.value || m.revision != ledger.revision)
            }) {
                return Err("final CAS delete did not remove the key".into());
            }
            ledger.revision += 1;
            ledger.meta.remove(&key);
        }
        sleep(Duration::from_millis(10)).await;
    }
    Ok(
        json!({"race_latency":latencies.summary(),"intervals_us":intervals,"confirmed_after_unknown":resolved.load(Ordering::Relaxed),"conflicts_retried_after_unknown":rejected_after_unknown.load(Ordering::Relaxed),"revision":ledger.revision,"conflicts":ledger.conflicts}),
    )
}

const DEDUP_SAFE_WINDOW_US: u64 = 270_000_000;

fn anchor_age_us(started: Option<u64>, now: u64) -> Result<u64, String> {
    now.checked_sub(started.ok_or("dedup anchor time missing")?)
        .ok_or_else(|| "dedup anchor clock went backwards".into())
}

fn snapshot_dedup_evidence(
    sequence: u64,
    expected_id: u64,
    age_us: u64,
    replay: Option<(u64, u64)>,
) -> Result<Value, String> {
    let status = match replay {
        Some((id, completed_age)) => {
            if id != expected_id || completed_age < age_us || completed_age >= DEDUP_SAFE_WINDOW_US
            {
                return Err("snapshot dedup retry changed ID or exceeded its safe window".into());
            }
            "verified"
        }
        None if age_us >= DEDUP_SAFE_WINDOW_US => "outside_safe_window",
        None => return Err("snapshot dedup was not checked inside its safe window".into()),
    };
    Ok(
        json!({"status":status,"sequence":sequence,"expected_id":expected_id,"age_us":age_us,
        "replayed_id":replay.map(|v|v.0),"completed_age_us":replay.map(|v|v.1)}),
    )
}

async fn verify_snapshot_dedup(
    client: &KLogClient,
    run: &str,
    sequence: u64,
    expected_id: u64,
    started: Option<u64>,
    origin: Instant,
) -> Result<Value, String> {
    let age = anchor_age_us(started, origin.elapsed().as_micros() as u64)?;
    let replay = if age < DEDUP_SAFE_WINDOW_US {
        let response = timeout(
            Duration::from_micros((DEDUP_SAFE_WINDOW_US - age).min(10_000_000)),
            client.append_log(request(run, sequence)),
        )
        .await
        .map_err(|_| "snapshot dedup retry timed out inside safe window".to_string())?
        .map_err(error)?;
        Some((
            response.id,
            anchor_age_us(started, origin.elapsed().as_micros() as u64)?,
        ))
    } else {
        None
    };
    snapshot_dedup_evidence(sequence, expected_id, age, replay)
}

async fn verify_fresh_dedup(
    clients: &[Arc<KLogClient>; 2],
    run: &str,
    ledger: &mut Ledger,
    file: &Journal,
    origin: Instant,
) -> Result<Value, String> {
    let sequence = ledger
        .sequences
        .last_key_value()
        .map_or(1, |(seq, _)| seq + 1);
    let started = origin.elapsed().as_micros() as u64;
    journal(
        file,
        json!({"event":"fresh-dedup-intent","sequence":sequence,"start_us":started}),
    )?;
    timeout(Duration::from_secs(20), async {
        let first = clients[0].append_log(request(run, sequence)).await.map_err(error)?.id;
        ledger.acknowledge(first, sequence)?;
        journal(file, json!({"event":"fresh-dedup-ack","sequence":sequence,"id":first,"end_us":origin.elapsed().as_micros() as u64}))?;
        let mut retries = Vec::new();
        for (endpoint, client) in clients.iter().enumerate() {
            let id = client.append_log(request(run, sequence)).await.map_err(error)?.id;
            let age = anchor_age_us(Some(started), origin.elapsed().as_micros() as u64)?;
            journal(file, json!({"event":"fresh-dedup-retry","sequence":sequence,"id":id,"endpoint":endpoint,"age_us":age}))?;
            if id != first || age >= 20_000_000 {
                return Err("fresh recovered-client retry changed ID or exceeded safe window".into());
            }
            retries.push(json!({"endpoint":endpoint,"id":id,"age_us":age}));
        }
        Ok(json!({"status":"verified","sequence":sequence,"id":first,"retries":retries}))
    }).await.map_err(|_| "fresh recovered-client dedup timed out; result unverified".to_string())?
}

fn save_large_progress(directory: &Path, progress: &Value) -> Result<(), String> {
    let pending = directory.join("large-state-progress.json.pending");
    fs::write(
        &pending,
        serde_json::to_vec_pretty(progress).map_err(error)?,
    )
    .map_err(error)?;
    fs::rename(pending, directory.join("large-state-progress.json")).map_err(error)
}

struct Load {
    acknowledged: Vec<(u64, u64)>,
    latency: LatencyHistogram,
    failures: LatencyHistogram,
    attempts: Vec<(u64, u64, bool)>,
    errors: BTreeMap<String, u64>,
    anchor_started_us: Option<u64>,
}

async fn workload(
    clients: [Arc<KLogClient>; 4],
    run: String,
    range: std::ops::RangeInclusive<u64>,
    done: Option<Arc<AtomicBool>>,
    file: Journal,
    phase: &'static str,
    origin: Instant,
) -> Result<Load, String> {
    let (first, last) = range.into_inner();
    let next = Arc::new(AtomicU64::new(first));
    let mut workers = tokio::task::JoinSet::new();
    for client in clients {
        let (run, next, done, file) = (run.clone(), next.clone(), done.clone(), file.clone());
        workers.spawn(async move {
            let began = Instant::now();
            let mut load = Load {acknowledged:Vec::new(),latency:Default::default(),failures:Default::default(),attempts:Vec::new(),errors:Default::default(),anchor_started_us:None};
            loop {
                if done.as_ref().is_some_and(|d| d.load(Ordering::Acquire)) && began.elapsed() >= Duration::from_secs(3) { break; }
                let seq = next.fetch_add(1,Ordering::Relaxed);
                if seq > last {
                    if done.as_ref().is_some_and(|d| !d.load(Ordering::Acquire)) { return Err("concurrent write budget exhausted before catch-up".into()); }
                    break;
                }
                if (phase == "baseline" && seq == 1) || (phase == "offline_write" && seq == last.saturating_sub(2 * SNAPSHOT_INTERVAL)) {
                    load.anchor_started_us = Some(origin.elapsed().as_micros() as u64);
                }
                let req = request(&run,seq);
                journal(&file,json!({"event":"intent","phase":phase,"sequence":seq,"request":req}))?;
                let mut accepted = None;
                let request_deadline = Instant::now() + Duration::from_secs(30);
                let mut last_error = None;
                for attempt in 0..128 {
                    let start = origin.elapsed().as_micros() as u64;
                    let response = match timeout(request_deadline.saturating_duration_since(Instant::now()), client.append_log(req.clone())).await {
                        Ok(response) => response,
                        Err(_) => {
                            let detail = format!("append retry deadline expired with an unconfirmed outcome: phase={phase}, sequence={seq}, attempt={attempt}, budget_seconds=30, last_error={last_error:?}");
                            journal(&file,json!({"event":"deadline_expired","phase":phase,"sequence":seq,"attempt":attempt,"error":detail,"outcome":"unconfirmed","start_us":start,"end_us":origin.elapsed().as_micros() as u64}))?;
                            return Err(detail);
                        }
                    };
                    let end = origin.elapsed().as_micros() as u64;
                    load.attempts.push((start,end,response.is_ok()));
                    match response {
                        Ok(reply) => {
                            journal(&file,json!({"event":"acknowledged","phase":phase,"sequence":seq,"attempt":attempt,"id":reply.id,"start_us":start,"end_us":end}))?;
                            load.latency.record(end-start);
                            accepted = Some(reply.id);
                            break;
                        }
                        Err(e) => {
                            journal(&file,json!({"event":"unconfirmed","phase":phase,"sequence":seq,"attempt":attempt,"error":e.to_string(),"start_us":start,"end_us":end}))?;
                            load.failures.record(end-start);
                            last_error = Some(e.to_string());
                            *load.errors.entry(format!("{:?}",e.error_code)).or_default() += 1;
                            if !matches!(e.error_code,KLogErrorCode::Timeout|KLogErrorCode::Unavailable|KLogErrorCode::NotLeader|KLogErrorCode::LeaderUnavailable|KLogErrorCode::Overloaded) { return Err(e.to_string()); }
                            sleep(Duration::from_millis(250)).await;
                        }
                    }
                }
                load.acknowledged.push((accepted.ok_or_else(|| format!("append retry budget exhausted with an unconfirmed outcome: phase={phase}, sequence={seq}, last_error={last_error:?}"))?,seq));
                if seq % 2000 == 0 { println!("VM large workload: {phase}, sequence={seq}"); }
                if began.elapsed() > Duration::from_secs(if phase == "offline_write" && last > 100_000 {7200} else if phase == "offline_write" && last > 20_000 {700} else if phase == "catchup" && last > 200_000 {900} else {240}) { return Err("workload time budget exhausted".into()); }
                sleep(Duration::from_millis(if phase == "catchup" || phase == "pre_catchup" {20} else {10})).await;
            }
            Ok::<_,String>(load)
        });
    }
    let mut merged = Load {
        acknowledged: Vec::new(),
        latency: Default::default(),
        failures: Default::default(),
        attempts: Vec::new(),
        errors: Default::default(),
        anchor_started_us: None,
    };
    while let Some(result) = workers.join_next().await {
        let load = result.map_err(error)??;
        if load.anchor_started_us.is_some() {
            merged.anchor_started_us = load.anchor_started_us;
        }
        merged.acknowledged.extend(load.acknowledged);
        merged.latency.merge(&load.latency);
        merged.failures.merge(&load.failures);
        merged.attempts.extend(load.attempts);
        for (code, count) in load.errors {
            *merged.errors.entry(code).or_default() += count;
        }
    }
    Ok(merged)
}

impl Lab {
    fn observation_seconds(&self) -> u64 {
        if let Some(config) = &self.soak {
            9000 + config.seconds
        } else if self.large_state.is_some_and(|s| s.entries() == 500_000) {
            9000
        } else {
            900
        }
    }
    fn resource_script(&self, node: u16, action: &str) -> String {
        let guest = &self.inventory.nodes[(node - 1) as usize];
        format!(
            "python3 {0}/vm_resource_probe.py {action} --run {0} --node {node} --vmid {1} --data-uuid {2} --entries {3} --max-seconds {4}",
            self.remote,
            guest.vmid,
            guest.data_uuid,
            self.large_state.unwrap().entries(),
            self.observation_seconds()
        )
    }

    pub(super) async fn resource_command(&self, node: u16, action: &str) -> Result<Value, String> {
        serde_json::from_str(&self.ssh(node, &self.resource_script(node, action)).await?)
            .map_err(error)
    }

    async fn resource_report(&self, node: u16) -> Result<Value, String> {
        serde_json::from_str(
            &self
                .ssh(node, &format!("cat {}/resources.json", self.remote))
                .await?,
        )
        .map_err(error)
    }

    async fn resource_phase(&self, phase: &str) -> Result<(), String> {
        for node in 1..=3 {
            self.ssh(
                node,
                &format!("printf '%s' '{phase}' > {0}/resource-phase.next && mv {0}/resource-phase.next {0}/resource-phase", self.remote),
            )
            .await?;
        }
        if phase != "stop" {
            timeout(Duration::from_secs(10), async {
                loop {
                    self.check_monitors().await?;
                    let mut ready = true;
                    for &node in self.samplers.keys() {
                        ready &= self
                            .resource_report(node)
                            .await
                            .is_ok_and(|report| report["last"]["phase"] == phase);
                    }
                    if ready {
                        return Ok::<(), String>(());
                    }
                    sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .map_err(error)??;
        }
        Ok(())
    }

    async fn start_resource_monitors(&mut self) -> Result<(), String> {
        self.start_resource_monitors_on(&[1, 2, 3]).await
    }

    async fn start_resource_monitors_on(&mut self, nodes: &[u16]) -> Result<(), String> {
        if !self.samplers.is_empty() {
            return Err("resource monitors must finish before a new segment".into());
        }
        if self.snapshot_cycles.is_some() {
            self.resource_segment += 1;
        }
        for &node in nodes {
            if self.snapshot_cycles.is_some() {
                self.ssh(node, &format!("for name in resources.json resource-samples.jsonl; do if test -f {0}/$name; then test ! -e {0}/segment-{1}-$name && mv {0}/$name {0}/segment-{1}-$name || exit 1; fi; done", self.remote, self.resource_segment)).await?;
            }
            self.ssh(
                node,
                &format!("printf '%s' baseline > {}/resource-phase", self.remote),
            )
            .await?;
            let log = fs::File::create(self.local.join(format!(
                "resource-{}-{node}.daemon.log",
                self.resource_segment
            )))
            .map_err(error)?;
            let child = Command::new("ssh")
                .arg("-F")
                .arg(&self.inventory.ssh_config)
                .arg(format!("klog-vm-{node}"))
                .arg(self.resource_script(node, "monitor"))
                .stdout(Stdio::from(log.try_clone().map_err(error)?))
                .stderr(Stdio::from(log))
                .kill_on_drop(true)
                .spawn()
                .map_err(error)?;
            self.samplers.insert(node, tokio::sync::Mutex::new(child));
        }
        self.resource_phase("baseline").await
    }

    async fn check_monitors(&self) -> Result<(), String> {
        for (&node, child) in &self.samplers {
            if let Some(exit) = child.lock().await.try_wait().map_err(error)? {
                return Err(format!(
                    "resource monitor {node} exited before test completion: {exit}; {}",
                    resource_failure_summary(&self.resource_report(node).await?)
                ));
            }
        }
        Ok(())
    }

    async fn guarded<T>(
        &self,
        future: impl std::future::Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        tokio::pin!(future);
        loop {
            tokio::select! {
                result = &mut future => return result,
                _ = sleep(Duration::from_millis(200)) => self.check_monitors().await?,
            }
        }
    }

    pub(super) async fn finish_resource_monitors(&mut self) -> Result<(), String> {
        let mut errors = Vec::new();
        for (node, child) in std::mem::take(&mut self.samplers) {
            if let Err(e) = self
                .ssh(
                    node,
                    &format!("printf '%s' stop > {0}/resource-phase.next && mv {0}/resource-phase.next {0}/resource-phase", self.remote),
                )
                .await
            {
                errors.push(e);
            }
            let mut child = child.into_inner();
            match timeout(Duration::from_secs(10), child.wait()).await {
                Ok(Ok(status)) if status.success() => {}
                other => {
                    errors.push(format!("resource monitor {node} did not finish: {other:?}"));
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                }
            }
            match self.resource_report(node).await {
                Ok(report) => {
                    if report["status"] != "complete"
                        || report["samples"].as_u64().unwrap_or(0) == 0
                    {
                        errors.push(format!("incomplete resource evidence on VM {node}"));
                    }
                    self.events.push(
                        json!({"phase":"resource-monitor-complete","node":node,"segment":self.resource_segment,"report":report}),
                    );
                }
                Err(e) => errors.push(e),
            }
            for name in ["resources.json", "resource-samples.jsonl"] {
                let destination = self.local.join(if self.snapshot_cycles.is_some() {
                    format!("segment-{}-node-{node}-{name}", self.resource_segment)
                } else {
                    format!("node-{node}-{name}")
                });
                if let Err(e) = command(
                    "scp",
                    &[
                        "-F".into(),
                        self.inventory.ssh_config.to_string_lossy().into(),
                        format!("klog-vm-{node}:{}/{name}", self.remote),
                        destination.to_string_lossy().into(),
                    ],
                )
                .await
                {
                    errors.push(e);
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    fn large_clients(&self, node: u16) -> [Arc<KLogClient>; 4] {
        std::array::from_fn(|_| Arc::new(self.client(node).with_timeout(Duration::from_secs(10))))
    }

    async fn capacity_report(&self, node: u16) -> Result<KLogCapacityReport, String> {
        reqwest::Client::new()
            .get(format!(
                "http://127.0.0.1:{}{CAPACITY_PATH}",
                self.controller_ports[&node].0
            ))
            .timeout(Duration::from_secs(5))
            .send_signed()
            .await
            .map_err(|e| format!("capacity node {node}: timeout={}, {e:?}", e.is_timeout()))?
            .error_for_status()
            .map_err(|e| format!("capacity node {node}: timeout={}, {e:?}", e.is_timeout()))?
            .json()
            .await
            .map_err(|e| format!("capacity node {node} JSON: {e:?}"))
    }

    async fn observe_catchup(
        &self,
        victim: u16,
        goal: u64,
        minimum_snapshot: u64,
        done: Arc<AtomicBool>,
        origin: Instant,
    ) -> Result<Value, String> {
        let start = origin.elapsed().as_micros() as u64;
        self.storage_partition(victim, false).await?;
        let links_restored = origin.elapsed().as_micros() as u64;
        let deadline =
            Instant::now() + Duration::from_secs(self.large_state.unwrap().catchup_seconds());
        let mut samples = 0;
        let mut budget_peaks = BTreeMap::<u16, u64>::new();
        let mut capacity_status = BTreeMap::<u16, BTreeMap<String, u64>>::new();
        let mut capacity_latency = BTreeMap::<u16, LatencyHistogram>::new();
        let file = Arc::new(Mutex::new(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.local.join("capacity-history.daemon.log"))
                .map_err(error)?,
        ));
        loop {
            self.check_monitors().await?;
            for node in 1..=3 {
                let started = Instant::now();
                let capacity = self.capacity_report(node).await?;
                let elapsed = started.elapsed();
                capacity_latency
                    .entry(node)
                    .or_default()
                    .record(elapsed.as_micros() as u64);
                *capacity_status
                    .entry(node)
                    .or_default()
                    .entry(capacity.state.status().into())
                    .or_default() += 1;
                if let klog::capacity::KLogCapacitySample::Error { message } = &capacity.state {
                    return Err(format!("capacity node {node} state read failed: {message}"));
                }
                let budget = capacity.snapshots.ok_or("missing temporary space budget")?;
                if budget.limits.max_temporary_bytes != self.large_state.unwrap().temporary_bytes()
                    || budget.reserved_bytes > self.large_state.unwrap().temporary_bytes()
                    || budget.peak_reserved_bytes > self.large_state.unwrap().temporary_bytes()
                {
                    return Err("snapshot budget invalid/exceeded".into());
                }
                budget_peaks
                    .entry(node)
                    .and_modify(|v| *v = (*v).max(budget.reserved_bytes))
                    .or_insert(budget.reserved_bytes);
                journal(
                    &file,
                    json!({"node":node,"elapsed_us":origin.elapsed().as_micros(),"request_us":elapsed.as_micros(),"state_status":capacity.state.status(),"budget":budget}),
                )?;
            }
            samples += 1;
            let state = self.health_report(victim).await?;
            if state
                .snapshot
                .is_some_and(|id| id.index >= minimum_snapshot)
                && state.last_applied.is_some_and(|id| id.index >= goal)
                && self.ready(victim).await?
            {
                let end = origin.elapsed().as_micros() as u64;
                done.store(true, Ordering::Release);
                return Ok(
                    json!({"start_us":start,"links_restored_us":links_restored,"end_us":end,"elapsed_ms":(end-start) as f64/1000.0,"after_links_ms":end.saturating_sub(links_restored) as f64/1000.0,"fixed_applied_goal":goal,"observed":state,"budget_samples":samples,"sampled_reserved_peak_bytes":budget_peaks,"capacity_status_counts":capacity_status,"capacity_latency":capacity_latency.iter().map(|(node, histogram)| (*node, histogram.summary())).collect::<BTreeMap<_, _>>()}),
                );
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "large snapshot catch-up did not reach fixed goal {goal}: {state:?}"
                ));
            }
            sleep(Duration::from_millis(200)).await;
        }
    }

    async fn verify_large(&self, ledger: &Ledger) -> Result<(), String> {
        self.verify_large_nodes(ledger, &[1, 2, 3], true).await
    }

    async fn verify_large_nodes(
        &self,
        ledger: &Ledger,
        nodes: &[u16],
        require_ready: bool,
    ) -> Result<(), String> {
        let mut reference = None;
        for &node in nodes {
            let client = self.client(node).with_timeout(Duration::from_secs(10));
            let mut seen = std::collections::BTreeSet::new();
            let mut start = 0;
            loop {
                let page = client
                    .query_log(KLogQueryRequest {
                        start_id: Some(start),
                        limit: Some(512),
                        ..Default::default()
                    })
                    .await
                    .map_err(error)?;
                if page.retained_through != 0 {
                    return Err("unexpected retention during history verification".into());
                }
                if page.items.is_empty() {
                    break;
                }
                for entry in page.items {
                    ledger.check_log(&self.remote, &entry)?;
                    if entry.id < start || !seen.insert(entry.id) {
                        return Err("duplicate or unordered log page".into());
                    }
                    start = entry.id.checked_add(1).ok_or("log ID overflow")?;
                }
                if seen.len() > ledger.logs.len() {
                    return Err("extra recovered logs".into());
                }
                self.check_monitors().await?;
            }
            if seen.len() != ledger.logs.len() {
                return Err(format!(
                    "VM {node} missed confirmed logs: {} != {}",
                    seen.len(),
                    ledger.logs.len()
                ));
            }
            let mut cursor = None;
            let mut actual = Vec::new();
            for _ in 0..100 {
                let page = client
                    .query_meta(KLogMetaQueryRequest {
                        prefix: Some("vm-meta/".into()),
                        limit: Some(73),
                        cursor: cursor.clone(),
                        strong_read: Some(false),
                        ..Default::default()
                    })
                    .await
                    .map_err(error)?;
                if page.revision != ledger.revision {
                    return Err(format!("VM {node} meta revision differs"));
                }
                actual.extend(page.items);
                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            if cursor.is_some() {
                return Err("meta pagination did not terminate".into());
            }
            ledger.check_meta(&actual, ledger.revision)?;
            if reference.as_ref().is_some_and(|old| old != &actual) {
                return Err("replicas differ in complete meta fields".into());
            }
            reference = Some(actual);
            if require_ready && !self.ready(node).await? {
                return Err(format!("VM {node} not ready after verification"));
            }
        }
        Ok(())
    }

    async fn wait_applied(&self, goal: u64) -> Result<(), String> {
        timeout(
            Duration::from_secs(if self.large_state.unwrap().entries() == 500_000 {
                600
            } else {
                60
            }),
            async {
                loop {
                    self.check_monitors().await?;
                    let mut all = true;
                    for node in 1..=3 {
                        all &= self
                            .health_report(node)
                            .await?
                            .last_applied
                            .is_some_and(|id| id.index >= goal);
                    }
                    if all {
                        return Ok::<(), String>(());
                    }
                    sleep(Duration::from_millis(100)).await;
                }
            },
        )
        .await
        .map_err(error)?
    }

    pub(super) async fn run_large_state(&mut self) -> Result<(), String> {
        let entries = self
            .soak
            .as_ref()
            .map_or(self.large_state.unwrap().entries(), |c| c.seed_entries);
        self.prepare().await?;
        self.start_resource_monitors().await?;
        let origin = Instant::now();
        let file = Arc::new(Mutex::new(
            fs::File::create(self.local.join("large-history.daemon.log")).map_err(error)?,
        ));
        let mut ledger = Ledger::default();
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let victim = if leader == 1 { 2 } else { 1 };
        let healthy: Vec<_> = (1..=3).filter(|&n| n != victim).collect();
        let clients = [
            Arc::new(self.client(healthy[0])),
            Arc::new(self.client(healthy[1])),
        ];
        let baseline = self
            .guarded(workload(
                self.large_clients(leader),
                self.remote.clone(),
                1..=128,
                None,
                file.clone(),
                "baseline",
                origin,
            ))
            .await?;
        for (id, seq) in baseline.acknowledged {
            ledger.acknowledge(id, seq)?;
        }
        self.guarded(seed_meta(&clients[0], &mut ledger, &file))
            .await?;
        self.wait_applied(
            self.health_report(leader)
                .await?
                .last_applied
                .ok_or("missing baseline position")?
                .index,
        )
        .await?;
        self.verify_large(&ledger).await?;
        let identity = self
            .ssh(victim, &format!("cat {}/data/identity.json", self.remote))
            .await?;
        let generation_before = self
            .ssh(
                victim,
                &format!("cat {}/data/state_store.rocks/CURRENT_STATE", self.remote),
            )
            .await?;
        let before = self.health_report(victim).await?;
        self.storage_partition(victim, true).await?;
        self.resource_phase("offline_write").await?;
        println!("VM large phase: offline follower {victim}, seeding {entries} logs");
        let seed = self
            .guarded(workload(
                self.large_clients(leader),
                self.remote.clone(),
                129..=entries,
                None,
                file.clone(),
                "offline_write",
                origin,
            ))
            .await?;
        for &(id, seq) in &seed.acknowledged {
            ledger.acknowledge(id, seq)?;
        }
        let offline_meta = self
            .guarded(meta_history(
                &clients,
                &mut ledger,
                0..32,
                &file,
                "offline_write",
                origin,
            ))
            .await?;
        let minimum_snapshot = self
            .health_report(leader)
            .await?
            .last_applied
            .ok_or("missing seeded Raft waterline")?
            .index
            .saturating_sub(SNAPSHOT_INTERVAL);
        if minimum_snapshot
            <= before
                .last_applied
                .ok_or("missing follower waterline")?
                .index
        {
            return Err("seed did not advance beyond a snapshot interval".into());
        }
        let snapshot_wait = Arc::new(Mutex::new(
            fs::File::create(self.local.join("snapshot-wait.daemon.log")).map_err(error)?,
        ));
        let leader_before = timeout(
            Duration::from_secs(if self.large_state.unwrap().entries() == 500_000 {
                600
            } else {
                60
            }),
            async {
                loop {
                    self.check_monitors().await?;
                    let state = self.health_report(leader).await?;
                    journal(
                        &snapshot_wait,
                        json!({"minimum_snapshot":minimum_snapshot,"observed":state}),
                    )?;
                    if state
                        .purged
                        .is_some_and(|id| id.index > before.last_applied.unwrap().index)
                        && state
                            .snapshot
                            .is_some_and(|id| id.index >= minimum_snapshot)
                    {
                        return Ok::<_, String>(state);
                    }
                    sleep(Duration::from_millis(100)).await;
                }
            },
        )
        .await
        .map_err(error)??;
        if self.health_report(victim).await?.last_applied != before.last_applied {
            return Err("isolated follower advanced before reconnect".into());
        }
        let stale_page = clients[0]
            .query_meta(KLogMetaQueryRequest {
                prefix: Some("vm-meta/".into()),
                limit: Some(7),
                strong_read: Some(false),
                ..Default::default()
            })
            .await
            .map_err(error)?;
        self.resource_phase("pre_catchup").await?;
        let comparison = self
            .guarded(workload(
                self.large_clients(leader),
                self.remote.clone(),
                (entries + 1)..=(entries + 128),
                None,
                file.clone(),
                "pre_catchup",
                origin,
            ))
            .await?;
        for &(id, seq) in &comparison.acknowledged {
            ledger.acknowledge(id, seq)?;
        }
        let goal = self
            .health_report(leader)
            .await?
            .last_applied
            .ok_or("missing catch-up goal")?
            .index;
        self.resource_phase("catchup").await?;
        let done = Arc::new(AtomicBool::new(false));
        println!("VM large phase: resume follower after purge, goal={goal}");
        let (concurrent, concurrent_meta, catchup) = self
            .guarded(async {
                tokio::try_join!(
                    workload(
                        self.large_clients(leader),
                        self.remote.clone(),
                        (entries + 129)
                            ..=(entries + 128 + self.large_state.unwrap().concurrent_entries()),
                        Some(done.clone()),
                        file.clone(),
                        "catchup",
                        origin
                    ),
                    meta_history(&clients, &mut ledger, 32..64, &file, "catchup", origin),
                    self.observe_catchup(victim, goal, minimum_snapshot, done, origin)
                )
            })
            .await?;
        for &(id, seq) in &concurrent.acknowledged {
            ledger.acknowledge(id, seq)?;
        }
        let mut progress = json!({"schema_version":1,"status":"incomplete","stage":"fixed_goal_reached",
            "base_entries":entries,"victim":victim,"catchup":catchup,"acknowledged_logs":ledger.logs.len(),
            "history_verified":false,"resources_verified":false});
        save_large_progress(&self.local, &progress)?;
        let generation_after = self
            .ssh(
                victim,
                &format!("cat {}/data/state_store.rocks/CURRENT_STATE", self.remote),
            )
            .await?;
        if generation_after == generation_before {
            return Err("follower did not publish an installed snapshot generation".into());
        }
        let start = catchup["start_us"].as_u64().unwrap();
        let end = catchup["end_us"].as_u64().unwrap();
        let overlap = concurrent
            .attempts
            .iter()
            .filter(|(a, b, _)| *a < end && *b > start)
            .count();
        let mut recovery_latency = LatencyHistogram::default();
        let mut recovery_failures = LatencyHistogram::default();
        for &(a, b, success) in &concurrent.attempts {
            if a < end && b > start {
                if success {
                    recovery_latency.record(b - a);
                } else {
                    recovery_failures.record(b - a);
                }
            }
        }
        let meta_overlap = concurrent_meta["intervals_us"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|pair| pair[0].as_u64().unwrap() < end && pair[1].as_u64().unwrap() > start)
            .count();
        if overlap == 0 || meta_overlap == 0 {
            return Err("no business writes/CAS overlapped snapshot recovery".into());
        }
        let stale = clients[0]
            .query_meta(KLogMetaQueryRequest {
                prefix: Some("vm-meta/".into()),
                limit: Some(7),
                cursor: stale_page.next_cursor,
                strong_read: Some(false),
                ..Default::default()
            })
            .await
            .err()
            .ok_or("old meta cursor survived writes")?;
        if stale.error_code != KLogErrorCode::CursorStale || stale.retryable {
            return Err("old cursor returned unexpected outcome".into());
        }
        let recovered_clients = [Arc::new(self.client(victim)), Arc::new(self.client(leader))];
        let recovered_meta = self
            .guarded(meta_history(
                &recovered_clients,
                &mut ledger,
                64..96,
                &file,
                "after_catchup",
                origin,
            ))
            .await?;
        let last_goal = self
            .health_report(leader)
            .await?
            .last_applied
            .ok_or("missing drain position")?
            .index;
        self.wait_applied(last_goal).await?;
        let drained_at = origin.elapsed().as_micros() as u64;
        self.resource_phase("verification").await?;
        let dedup_sequence = if entries == 20_000 {
            1
        } else {
            entries - 2 * SNAPSHOT_INTERVAL
        };
        progress["stage"] = "tail_drained".into();
        progress["drained_at_us"] = drained_at.into();
        progress["generation_before"] = generation_before.clone().into();
        progress["generation_after"] = generation_after.clone().into();
        save_large_progress(&self.local, &progress)?;
        let first = *ledger
            .sequences
            .get(&dedup_sequence)
            .ok_or("dedup anchor missing")?;
        let snapshot_dedup = self
            .guarded(verify_snapshot_dedup(
                &recovered_clients[0],
                &self.remote,
                dedup_sequence,
                first,
                if entries == 20_000 {
                    baseline.anchor_started_us
                } else {
                    seed.anchor_started_us
                },
                origin,
            ))
            .await?;
        journal(
            &file,
            json!({"event":"snapshot-dedup-check","evidence":snapshot_dedup}),
        )?;
        progress["snapshot_dedup"] = snapshot_dedup.clone();
        save_large_progress(&self.local, &progress)?;
        if entries == 20_000 && snapshot_dedup["status"] != "verified" {
            return Err("20k fast recovery requires snapshot dedup inside its safe window".into());
        }
        let fresh_dedup = self
            .guarded(verify_fresh_dedup(
                &recovered_clients,
                &self.remote,
                &mut ledger,
                &file,
                origin,
            ))
            .await?;
        let dedup = json!({"safe_window_us":DEDUP_SAFE_WINDOW_US,"ttl_us":300_000_000,
            "coverage":if snapshot_dedup["status"] == "verified" { "snapshot_and_fresh" } else { "fresh_only_snapshot_window_unverified" },
            "snapshot":snapshot_dedup,"fresh":fresh_dedup});
        progress["dedup"] = dedup.clone();
        progress["stage"] = "dedup_checked".into();
        progress["acknowledged_logs"] = ledger.logs.len().into();
        save_large_progress(&self.local, &progress)?;
        let current_leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let verified_goal = self
            .health_report(current_leader)
            .await?
            .last_applied
            .ok_or("missing post-dedup waterline")?
            .index;
        self.wait_applied(verified_goal).await?;
        if self
            .ssh(victim, &format!("cat {}/data/identity.json", self.remote))
            .await?
            != identity
        {
            return Err("large snapshot recovery changed identity".into());
        }
        self.guarded(self.verify_large(&ledger)).await?;
        progress["history_verified"] = true.into();
        progress["verified_logs"] = ledger.logs.len().into();
        progress["stage"] = "initial_history_verified".into();
        save_large_progress(&self.local, &progress)?;
        let soak_report = if let Some(config) = self.soak.clone() {
            Some(self.run_soak(config, &mut ledger, &file).await?)
        } else {
            None
        };
        let mut budgets = Vec::new();
        for node in 1..=3 {
            let budget = self
                .capacity_report(node)
                .await?
                .snapshots
                .ok_or("missing final snapshot budget")?;
            if budget.peak_reserved_bytes == 0
                || budget.peak_reserved_bytes > self.large_state.unwrap().temporary_bytes()
                || budget.reserved_bytes > self.large_state.unwrap().temporary_bytes()
            {
                return Err("invalid final snapshot reservation peak".into());
            }
            let sample = self.resource_report(node).await?;
            for phase in [
                "baseline",
                "offline_write",
                "pre_catchup",
                "catchup",
                "verification",
            ] {
                if sample["phases"][phase]["samples"].as_u64().unwrap_or(0) == 0 {
                    return Err(format!("VM {node} lacks {phase} resource samples"));
                }
            }
            budgets.push(json!({"node":node,"snapshot_budget":budget}));
        }
        timeout(
            Duration::from_secs(if self.large_state.unwrap().entries() == 500_000 {
                600
            } else {
                30
            }),
            async {
                loop {
                    self.check_monitors().await?;
                    let mut clean = true;
                    for node in 1..=3 {
                        let sample = self.resource_report(node).await?;
                        for field in [
                            "snapshot_work_bytes",
                            "snapshot_staging_bytes",
                            "inactive_generation_bytes",
                        ] {
                            clean &= sample["last"][field].as_u64() == Some(0);
                        }
                    }
                    if clean {
                        return Ok::<(), String>(());
                    }
                    sleep(Duration::from_millis(100)).await;
                }
            },
        )
        .await
        .map_err(|_| "snapshot scratch or inactive generation did not drain".to_string())??;
        self.finish_resource_monitors().await?;
        self.verified_entries = Some(ledger.logs.len());
        let mut snapshot_activity = Vec::new();
        for node in 1..=3 {
            let log = self
                .ssh(node, &format!("cat {}/daemon.log", self.remote))
                .await?;
            let rebuilt = log
                .matches("Rebuilding current snapshot from applied state")
                .count();
            let reused = log.matches("Reusing current snapshot:").count();
            let built = log.matches("Built consistent state snapshot:").count();
            let installed = log.matches("Installed state snapshot:").count();
            if rebuilt > 1 || (node == leader && reused == 0) {
                return Err(format!(
                    "unexpected snapshot rebuild/reuse activity on node {node}: rebuild={rebuilt}, reuse={reused}"
                ));
            }
            snapshot_activity.push(json!({"node":node,"rebuilt_on_demand":rebuilt,"reused":reused,"built_total":built,"installed_total":installed}));
        }
        let report = json!({"schema_version":2,"status":"passed","history_verified":true,"resources_verified":true,"dedup":dedup,"soak":soak_report,"base_entries":entries,"concurrent_entry_budget":self.large_state.unwrap().concurrent_entries(),"snapshot_activity":snapshot_activity,"payload_bytes":1024,"meta_seed_keys":META_KEYS,"verified_logs":ledger.logs.len(),"verified_meta_keys":ledger.meta.len(),"meta_revision":ledger.revision,"expected_cas_conflicts":ledger.conflicts,"victim":victim,"minimum_snapshot_index":minimum_snapshot,"snapshot_interval":SNAPSHOT_INTERVAL,"generation_before":generation_before,"generation_after":generation_after,"before":before,"leader_before":leader_before,"catchup":catchup,"drained_at_us":drained_at,"parallel_write_attempts_overlapping_recovery":overlap,"parallel_cas_races_overlapping_recovery":meta_overlap,"seed_latency":seed.latency.summary(),"pre_catchup_latency":comparison.latency.summary(),"concurrent_latency":concurrent.latency.summary(),"recovery_overlap_latency":recovery_latency.summary(),"recovery_overlap_failure_latency":recovery_failures.summary(),"concurrent_failure_latency":concurrent.failures.summary(),"concurrent_errors":concurrent.errors,"seed_errors":seed.errors,"meta_history":[offline_meta,concurrent_meta,recovered_meta],"snapshot_budgets":budgets,"sampling":"guest 100ms filesystem/RSS samples are lower bounds; VmHWM and reservation peaks are process lifetime values; recovery latency includes tunnel restore and polling; no production SLO"});
        fs::write(
            self.local.join("large-state.json"),
            serde_json::to_vec_pretty(&report).map_err(error)?,
        )
        .map_err(error)?;
        self.events
            .push(json!({"phase":"large-state-summary","report":report}));
        println!(
            "VM large passed: {} full logs, {} meta keys, revision {}",
            ledger.logs.len(),
            ledger.meta.len(),
            ledger.revision
        );
        Ok(())
    }
}

#[tokio::test]
#[ignore = "requires three dedicated VMs with 20k resource admission"]
async fn snapshot_catchup_20k_and_meta_history() -> Result<(), String> {
    run_case(false, None, Some(Scale::TwentyK), None).await
}

#[tokio::test]
#[ignore = "requires three dedicated VMs with 100k resource admission"]
async fn snapshot_catchup_100k_and_meta_history() -> Result<(), String> {
    run_case(false, None, Some(Scale::HundredK), None).await
}

#[tokio::test]
#[ignore = "requires three dedicated VMs with 500k resource admission"]
async fn snapshot_catchup_500k_and_meta_history() -> Result<(), String> {
    run_case(false, None, Some(Scale::FiveHundredK), None).await
}

#[tokio::test]
#[ignore = "requires three dedicated VMs and explicit bounded soak parameters"]
async fn sustained_load_and_full_history() -> Result<(), String> {
    run_case(false, None, Some(Scale::Soak), None).await
}

fn resource_failure_summary(report: &Value) -> String {
    let error = report["error"]
        .as_str()
        .unwrap_or("incomplete resource evidence");
    match report["daemon_failure"].as_str() {
        Some(failure) => format!("{error}; daemon: {failure}"),
        None => format!(
            "{error}; service: {}",
            report.get("service").unwrap_or(&Value::Null)
        ),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn resource_failure_reports_daemon_cause_before_large_measurements() {
        let report = serde_json::json!({"error":"missing /proc/123/stat", "daemon_failure":"Raft Fatal: Too many open files", "phases":{"offline_write":"x".repeat(5000)}});
        let summary = super::resource_failure_summary(&report);
        assert!(summary.contains("missing /proc/123/stat"));
        assert!(summary.contains("Too many open files"));
        assert!(summary.len() < 200);
        let fallback = serde_json::json!({"error":"PID reused", "service":{"Result":"oom-kill"}});
        assert!(super::resource_failure_summary(&fallback).contains("oom-kill"));
        assert!(super::resource_failure_summary(&serde_json::json!({})).contains("incomplete"));
    }

    #[test]
    fn recovery_identity_allows_only_initialization_to_become_durable() {
        let before = serde_json::json!({"initialized":false,"node_id":2,"cluster_id":"zone","device_did":"did:dev:test","stores_ready":true});
        let mut after = before.clone();
        after["initialized"] = true.into();
        assert!(super::verify_identity(&before.to_string(), &after.to_string()).is_ok());
        assert!(super::verify_identity(&after.to_string(), &after.to_string()).is_ok());
        assert!(super::verify_identity(&after.to_string(), &before.to_string()).is_err());
        for (field, value) in [
            ("node_id", serde_json::json!(3)),
            ("cluster_id", serde_json::json!("other")),
            ("device_did", serde_json::json!("did:dev:other")),
            ("stores_ready", serde_json::json!(false)),
        ] {
            let mut changed = after.clone();
            changed[field] = value;
            assert!(super::verify_identity(&before.to_string(), &changed.to_string()).is_err());
        }
    }

    use super::*;

    #[tokio::test]
    async fn rejected_cas_retries_require_explicit_conflict_and_unchanged_state() {
        let failure = |code, retryable| KLogClientError {
            endpoint: "test".into(),
            method: "put".into(),
            http_status: Some(200),
            error_code: code,
            message: "injected".into(),
            retryable,
            leader_hint: None,
            trace_id: "test".into(),
        };
        let observed = |value: &str, revision| KLogMetaQueryResponse {
            next_cursor: None,
            revision,
            items: vec![KLogMetaEntry {
                key: "key".into(),
                value: value.into(),
                revision,
                updated_at: 1,
                updated_by: 1,
            }],
        };
        for scenario in [
            "conflict",
            "changed-before",
            "changed-after",
            "success",
            "fatal-read",
            "fatal-write",
            "unknown-only",
        ] {
            let path = common::unique_tmp_path("rejected-cas-journal");
            let file = Arc::new(Mutex::new(fs::File::create(&path).unwrap()));
            let mut responses = std::collections::VecDeque::from([
                Err(failure(KLogErrorCode::Timeout, true)),
                Err(failure(KLogErrorCode::VersionConflict, false)),
            ]);
            let mut reads = std::collections::VecDeque::from([
                Ok(observed("new", 1124)),
                Ok(observed("new", 1124)),
            ]);
            match scenario {
                "changed-before" => reads[0] = Ok(observed("corrupt", 1125)),
                "changed-after" => reads[1] = Ok(observed("new", 1125)),
                "success" => responses[0] = Ok(()),
                "fatal-read" => reads[0] = Err(failure(KLogErrorCode::Internal, false)),
                "fatal-write" => responses[0] = Err(failure(KLogErrorCode::Internal, false)),
                "unknown-only" => responses[1] = Err(failure(KLogErrorCode::Internal, false)),
                _ => {}
            }
            let retried = AtomicU64::new(0);
            let result = retry_meta_conflict(
                &file,
                scenario,
                MetaTransition {
                    key: "key",
                    before: Some(("new", 1124)),
                    after: Some(("new", 1124)),
                    revision: 1124,
                },
                &retried,
                || std::future::ready(responses.pop_front().expect("unexpected write retry")),
                || std::future::ready(reads.pop_front().expect("unexpected confirmation read")),
            )
            .await;
            assert_eq!(
                result.is_ok(),
                scenario == "conflict",
                "{scenario}: {result:?}"
            );
            assert_eq!(
                retried.load(Ordering::Relaxed),
                u64::from(scenario == "conflict")
            );
            drop(file);
            let journal = fs::read_to_string(&path).unwrap();
            assert_eq!(
                journal.contains("\"event\":\"meta-conflict\""),
                scenario == "conflict"
            );
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn snapshot_dedup_separates_expiry_from_verified_replay() {
        assert_eq!(anchor_age_us(Some(10), 727_508_704).unwrap(), 727_508_694);
        assert!(anchor_age_us(None, 10).is_err());
        assert!(anchor_age_us(Some(11), 10).is_err());
        assert_eq!(
            snapshot_dedup_evidence(1, 5, 269_000_000, Some((5, 269_999_999))).unwrap()["status"],
            "verified"
        );
        for age in [270_000_000, 300_000_000, 727_508_694] {
            let report = snapshot_dedup_evidence(1, 5, age, None).unwrap();
            assert_eq!(report["status"], "outside_safe_window");
            assert!(report["replayed_id"].is_null());
            assert!(snapshot_dedup_evidence(1, 5, age, Some((5, age))).is_err());
        }
        assert!(snapshot_dedup_evidence(1, 5, 269_000_000, None).is_err());
        assert!(snapshot_dedup_evidence(1, 5, 269_000_000, Some((6, 269_500_000))).is_err());
        assert!(snapshot_dedup_evidence(1, 5, 269_000_000, Some((5, 270_000_000))).is_err());
        assert!(snapshot_dedup_evidence(1, 5, 269_000_000, Some((5, 268_000_000))).is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn recovered_client_dedup_checks_new_request_across_local_nodes() -> Result<(), String> {
        common::require_localhost()?;
        let ports = common::choose_unique_ports(3)?;
        let cluster = format!("fresh_dedup_{}", ports[0]);
        let mut nodes = common::spawn_three_voter_cluster_with_raft_timing(
            &cluster,
            ports[0],
            ports[1],
            ports[2],
            common::TestRaftTiming {
                election_timeout_min_ms: 1000,
                election_timeout_max_ms: 2000,
                heartbeat_interval_ms: 250,
                install_snapshot_timeout_ms: 10000,
            },
        )
        .await?;
        let result = async {
            let leader =
                common::wait_consistent_leader_on_ports(&ports, Duration::from_secs(40)).await?;
            let client = |node: &common::TestNode| {
                Arc::new(
                    KLogClient::from_daemon_addr(&format!("127.0.0.1:{}", node.rpc_port), 9001)
                        .with_signer(common::security::signer(&cluster, 1, 0), node.node_id)
                        .with_timeout(Duration::from_secs(5)),
                )
            };
            let clients = [
                client(nodes.iter().find(|n| n.node_id != leader).unwrap()),
                client(nodes.iter().find(|n| n.node_id == leader).unwrap()),
            ];
            let path = common::unique_tmp_path("fresh-dedup.daemon.log");
            let file = Arc::new(Mutex::new(fs::File::create(&path).map_err(error)?));
            let mut ledger = Ledger::default();
            let origin = Instant::now();
            let before = clients[1]
                .append_log(request(&cluster, 1))
                .await
                .map_err(error)?
                .id;
            ledger.acknowledge(before, 1)?;
            let report = verify_fresh_dedup(&clients, &cluster, &mut ledger, &file, origin).await?;
            assert_eq!(report["sequence"], 2);
            assert_eq!(report["status"], "verified");
            assert_eq!(report["retries"].as_array().unwrap().len(), 2);
            let immediate = verify_snapshot_dedup(
                &clients[0],
                &cluster,
                2,
                report["id"].as_u64().unwrap(),
                Some(0),
                origin,
            )
            .await?;
            assert_eq!(immediate["status"], "verified");
            let expired = verify_snapshot_dedup(
                &clients[0],
                &cluster,
                999,
                before,
                Some(0),
                Instant::now() - Duration::from_micros(727_508_694),
            )
            .await?;
            assert_eq!(expired["status"], "outside_safe_window");
            assert!(expired["replayed_id"].is_null());
            for node in &nodes {
                let page = client(node)
                    .query_log(KLogQueryRequest {
                        strong_read: Some(true),
                        ..Default::default()
                    })
                    .await
                    .map_err(error)?;
                assert_eq!(page.items.len(), 2);
                for entry in &page.items {
                    ledger.check_log(&cluster, entry)?;
                }
            }
            let text = fs::read_to_string(path).map_err(error)?;
            assert_eq!(text.matches("fresh-dedup-retry").count(), 2);
            Ok(())
        }
        .await;
        for node in &mut nodes {
            node.stop().await;
        }
        result
    }

    #[test]
    fn partial_progress_survives_without_claiming_final_acceptance() {
        let root = common::unique_tmp_path("large-progress");
        fs::create_dir_all(&root).unwrap();
        let mut report =
            json!({"status":"incomplete","stage":"fixed_goal_reached","history_verified":false});
        save_large_progress(&root, &report).unwrap();
        report["stage"] = "dedup_checked".into();
        save_large_progress(&root, &report).unwrap();
        let saved: Value =
            serde_json::from_slice(&fs::read(root.join("large-state-progress.json")).unwrap())
                .unwrap();
        assert_eq!(saved, report);
        assert!(!root.join("large-state-progress.json.pending").exists());
        assert!(!root.join("large-state.json").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cas_confirmation_requires_exact_value_and_single_global_revision_change() {
        let transition = MetaTransition {
            key: "key",
            before: Some(("old", 4)),
            after: Some(("left", 11)),
            revision: 10,
        };
        let response = |value: Option<(&str, u64)>, revision| KLogMetaQueryResponse {
            next_cursor: None,
            revision,
            items: value
                .into_iter()
                .map(|(value, revision)| KLogMetaEntry {
                    key: "key".into(),
                    value: value.into(),
                    revision,
                    updated_at: 1,
                    updated_by: 1,
                })
                .collect(),
        };
        assert_eq!(
            transition.confirm(&response(Some(("old", 4)), 10)).unwrap(),
            Confirmation::Unchanged
        );
        assert_eq!(
            transition
                .confirm(&response(Some(("left", 11)), 11))
                .unwrap(),
            Confirmation::Applied
        );
        assert_eq!(
            transition
                .confirm(&response(Some(("right", 11)), 11))
                .unwrap(),
            Confirmation::OtherWinner
        );
        for bad in [
            response(Some(("left", 10)), 11),
            response(Some(("left", 11)), 12),
            response(None, 11),
            response(Some(("wrong", 4)), 10),
        ] {
            assert!(transition.confirm(&bad).is_err());
        }
        let mut wrong_key = response(Some(("left", 11)), 11);
        wrong_key.items[0].key = "different".into();
        assert!(transition.confirm(&wrong_key).is_err());
        let mut duplicate = response(Some(("left", 11)), 11);
        duplicate.items.push(duplicate.items[0].clone());
        assert!(transition.confirm(&duplicate).is_err());
        let mut partial = response(Some(("left", 11)), 11);
        partial.next_cursor = Some("cursor".into());
        assert!(transition.confirm(&partial).is_err());
        let deletion = MetaTransition {
            after: None,
            ..transition
        };
        assert_eq!(
            deletion.confirm(&response(None, 11)).unwrap(),
            Confirmation::Applied
        );
        assert!(deletion.confirm(&response(None, 10)).is_err());
        let creation = MetaTransition {
            before: None,
            after: Some(("new", 11)),
            ..transition
        };
        assert_eq!(
            creation.confirm(&response(Some(("new", 11)), 11)).unwrap(),
            Confirmation::Applied
        );
        assert!(
            creation
                .confirm(&response(Some(("other", 11)), 11))
                .is_err()
        );
    }

    #[test]
    fn meta_retry_does_not_hide_conflicts_unknown_outcomes_or_fatal_errors() {
        let mut error = KLogClientError {
            endpoint: "test".into(),
            method: "put".into(),
            http_status: Some(200),
            error_code: KLogErrorCode::LeaderUnavailable,
            message: "test".into(),
            retryable: true,
            leader_hint: None,
            trace_id: "test".into(),
        };
        assert!(retry_meta_error(&error));
        error.retryable = false;
        assert!(!retry_meta_error(&error));
        error.retryable = true;
        for code in [
            KLogErrorCode::VersionConflict,
            KLogErrorCode::Timeout,
            KLogErrorCode::Unavailable,
            KLogErrorCode::Internal,
        ] {
            error.error_code = code;
            assert!(!retry_meta_error(&error));
        }
    }

    #[test]
    fn log_history_rejects_duplicate_ids_changed_fields_and_unknown_rows() {
        let mut ledger = Ledger::default();
        ledger.acknowledge(1, 1).unwrap();
        assert!(ledger.acknowledge(1, 2).is_err());
        assert!(ledger.acknowledge(2, 1).is_err());
        let r = request("test", 1);
        let good = KLogEntry {
            id: 1,
            timestamp: 1,
            node_id: 9001,
            request_id: r.request_id,
            level: klog::KLogLevel::Info,
            source: r.source,
            attrs: r.attrs.unwrap(),
            message: r.message,
        };
        ledger.check_log("test", &good).unwrap();
        for changed in [
            KLogEntry {
                message: "wrong".into(),
                ..good.clone()
            },
            KLogEntry {
                timestamp: 2,
                ..good.clone()
            },
            KLogEntry {
                id: 2,
                ..good.clone()
            },
            KLogEntry {
                request_id: None,
                ..good.clone()
            },
        ] {
            assert!(ledger.check_log("test", &changed).is_err());
        }
    }

    #[test]
    fn meta_history_rejects_missing_extra_duplicate_and_stale_revisions() {
        let mut ledger = Ledger {
            revision: 5,
            ..Default::default()
        };
        ledger
            .meta
            .insert("vm-meta/00000".into(), ("new".into(), 5));
        let item = KLogMetaEntry {
            key: "vm-meta/00000".into(),
            value: "new".into(),
            revision: 5,
            updated_at: 1,
            updated_by: 1,
        };
        ledger.check_meta(std::slice::from_ref(&item), 5).unwrap();
        assert!(ledger.check_meta(&[], 5).is_err());
        assert!(ledger.check_meta(&[item.clone(), item.clone()], 5).is_err());
        assert!(
            ledger
                .check_meta(
                    &[KLogMetaEntry {
                        revision: 1,
                        ..item.clone()
                    }],
                    5
                )
                .is_err()
        );
        assert!(ledger.check_meta(&[item], 4).is_err());
    }
}
