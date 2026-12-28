use super::stats::LatencyHistogram;
use klog::state_store::*;
use klog::{KLogEntry, KLogError, KLogLevel, KLogMetaEntry};
use rand::{Rng, SeedableRng};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Serialize)]
struct Config {
    entries: u64,
    meta_entries: u64,
    payload_bytes: usize,
    seed: u64,
    iterations: usize,
    work_dir: PathBuf,
    report_json: PathBuf,
}

impl Config {
    fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut values = BTreeMap::new();
        for pair in args.chunks(2) {
            if pair.len() != 2
                || ![
                    "--entries",
                    "--meta-entries",
                    "--payload-bytes",
                    "--seed",
                    "--iterations",
                    "--work-dir",
                    "--report-json",
                ]
                .contains(&pair[0].as_str())
            {
                return Err("resource usage: --work-dir NEW_DIRECTORY --report-json FILE [--entries 100000 --meta-entries 1000 --payload-bytes 1024 --seed 1 --iterations 5]".into());
            }
            if values.insert(pair[0].clone(), pair[1].clone()).is_some() {
                return Err(format!("Duplicate option: {}", pair[0]));
            }
        }
        let number = |key: &str, default: u64| -> Result<u64, String> {
            values.get(key).map_or(Ok(default), |value| {
                value.parse().map_err(|_| format!("Invalid {key}"))
            })
        };
        let config = Self {
            entries: number("--entries", 100_000)?,
            meta_entries: number("--meta-entries", 1_000)?,
            payload_bytes: number("--payload-bytes", 1024)? as usize,
            seed: number("--seed", 1)?,
            iterations: number("--iterations", 5)? as usize,
            work_dir: values
                .get("--work-dir")
                .ok_or("--work-dir is required")?
                .into(),
            report_json: values
                .get("--report-json")
                .ok_or("--report-json is required")?
                .into(),
        };
        if !(1..=2_000_000).contains(&config.entries)
            || !(1..=100_000).contains(&config.meta_entries)
            || !(16..=64 * 1024).contains(&config.payload_bytes)
            || !(1..=100).contains(&config.iterations)
            || (config.entries + config.meta_entries) * config.payload_bytes as u64
                > 2 * 1024 * 1024 * 1024
        {
            return Err(
                "resource dataset/iteration limit exceeded (maximum 2 GiB logical payload)".into(),
            );
        }
        if config.work_dir.exists() || config.report_json.exists() {
            return Err("resource output must be new; refusing to overwrite evidence".into());
        }
        Ok(config)
    }
}

#[derive(Default, Clone, Serialize)]
struct ResourcePeak {
    samples: u64,
    rss_peak_bytes: u64,
    directory_logical_peak_bytes: u64,
    unique_allocated_peak_bytes: u64,
    snapshot_work_logical_peak_bytes: u64,
    candidate_generation_logical_peak_bytes: u64,
    sample_errors: u64,
}

#[cfg(target_os = "linux")]
fn rss_field(name: &str) -> Result<u64, String> {
    std::fs::read_to_string("/proc/self/status")
        .map_err(string)?
        .lines()
        .find_map(|line| {
            line.strip_prefix(name)
                .and_then(|value| value.split_whitespace().next())
                .and_then(|value| value.parse::<u64>().ok())
        })
        .map(|kb| kb * 1024)
        .ok_or_else(|| format!("Missing {name} in /proc/self/status"))
}

#[cfg(not(target_os = "linux"))]
fn rss_field(_name: &str) -> Result<u64, String> {
    Err("KLOG_TEST_NOT_RUN: resource RSS sampling currently requires Linux".into())
}

fn directory_bytes(root: &Path) -> std::io::Result<(u64, u64, u64, u64)> {
    let mut pending = vec![root.to_path_buf()];
    let mut total = 0;
    let mut allocated = 0;
    let mut scratch = 0;
    let mut candidate_bytes = 0;
    let mut candidates = Vec::new();
    for name in ["source", "restored"] {
        let state = root.join(name);
        if let Ok(pointer) = std::fs::read_to_string(state.join("CURRENT_STATE")) {
            let active = pointer.split_once('\n').map(|(_, id)| id).unwrap_or("");
            if let Ok(entries) = std::fs::read_dir(state.join("generations")) {
                for entry in entries {
                    let entry = entry?;
                    if entry.file_name() != active {
                        candidates.push(entry.path());
                    }
                }
            }
        }
    }
    let mut seen = BTreeSet::<(u64, u64)>::new();
    while let Some(path) = pending.pop() {
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let path = entry?.path();
            let metadata = match path.symlink_metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                total += metadata.len();
                if candidates.iter().any(|root| path.starts_with(root)) {
                    candidate_bytes += metadata.len();
                }
                if path
                    .components()
                    .any(|part| part.as_os_str() == ".snapshot-work")
                {
                    scratch += metadata.len();
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if seen.insert((metadata.dev(), metadata.ino())) {
                        allocated += metadata.blocks() * 512;
                    }
                }
            }
        }
    }
    Ok((total, allocated, scratch, candidate_bytes))
}

struct Monitor {
    current: Arc<Mutex<(String, BTreeMap<String, ResourcePeak>)>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    root: PathBuf,
}

fn sample(root: &Path, current: &Mutex<(String, BTreeMap<String, ResourcePeak>)>) {
    let phase = current.lock().unwrap().0.clone();
    let rss = rss_field("VmRSS:");
    let disk = directory_bytes(root);
    let mut current = current.lock().unwrap();
    let peak = current.1.entry(phase).or_default();
    peak.samples += 1;
    match (rss, disk) {
        (Ok(rss), Ok((logical, allocated, scratch, candidate))) => {
            peak.candidate_generation_logical_peak_bytes =
                peak.candidate_generation_logical_peak_bytes.max(candidate);
            peak.rss_peak_bytes = peak.rss_peak_bytes.max(rss);
            peak.directory_logical_peak_bytes = peak.directory_logical_peak_bytes.max(logical);
            peak.unique_allocated_peak_bytes = peak.unique_allocated_peak_bytes.max(allocated);
            peak.snapshot_work_logical_peak_bytes =
                peak.snapshot_work_logical_peak_bytes.max(scratch);
        }
        _ => peak.sample_errors += 1,
    }
}

impl Monitor {
    fn new(root: PathBuf) -> Self {
        let current = Arc::new(Mutex::new(("open".into(), BTreeMap::new())));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let current = current.clone();
            let stop = stop.clone();
            let root = root.clone();
            move || {
                while !stop.load(Ordering::Relaxed) {
                    sample(&root, &current);
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
        Self {
            current,
            stop,
            thread: Some(thread),
            root,
        }
    }
    fn phase(&self, phase: &str) {
        sample(&self.root, &self.current);
        self.current.lock().unwrap().0 = phase.into();
        sample(&self.root, &self.current);
        println!("resource phase: {phase}");
    }
    fn finish(&mut self) -> BTreeMap<String, ResourcePeak> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        sample(&self.root, &self.current);
        self.current.lock().unwrap().1.clone()
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.finish();
    }
}

fn string(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn payload(random: &mut rand::rngs::StdRng, bytes: usize) -> String {
    let mut output = vec![0; bytes];
    random.fill(output.as_mut_slice());
    for byte in &mut output {
        *byte = b'!' + *byte % 90;
    }
    String::from_utf8(output).unwrap()
}

async fn measure_query(
    store: &RocksDbStateStore,
    config: &Config,
    query: KLogQuery,
    expect_exceeded: bool,
) -> Result<Value, String> {
    let mut latency = LatencyHistogram::default();
    let mut observations = Vec::new();
    for _ in 0..config.iterations {
        let store = store.clone();
        let query = query.clone();
        let started = Instant::now();
        let (result, usage) = tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Handle::current();
            let mut budget = KLogQueryBudget::new(KLogQueryLimits::default());
            let result = runtime.block_on(store.query(query, &mut budget));
            (result, budget.usage())
        })
        .await
        .map_err(string)?;
        latency.record(started.elapsed().as_micros() as u64);
        let exceeded = matches!(result, Err(KLogError::QueryBudgetExceeded { .. }));
        if exceeded != expect_exceeded {
            return Err(format!("unexpected query result: {result:?}"));
        }
        let (rows, error) = match result {
            Ok(items) => (items.len(), None),
            Err(error) if exceeded => (0, Some(error.to_string())),
            Err(error) => return Err(string(error)),
        };
        observations.push(json!({"usage":usage, "rows":rows, "error":error}));
    }
    Ok(json!({"latency":latency.summary(), "observations":observations}))
}

async fn workload(config: &Config, monitor: &Monitor, report: &mut Value) -> Result<(), String> {
    let path = config.work_dir.join("source");
    let store = tokio::task::spawn_blocking(move || {
        RocksDbStateStore::open_with_mode(&path, RocksDbSnapshotMode::BackupEngine)
    })
    .await
    .map_err(string)??;
    let source_resources = store.snapshot_resources();
    monitor.phase("seed");
    let started = Instant::now();
    let seed_store = store.clone();
    let (entries, meta_entries, bytes, seed) = (
        config.entries,
        config.meta_entries,
        config.payload_bytes,
        config.seed,
    );
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let runtime = tokio::runtime::Handle::current();
        runtime.block_on(async move {
            let mut random = rand::rngs::StdRng::seed_from_u64(seed);
            for first in (1..=entries).step_by(256) {
                let items = (first..=(first + 255).min(entries))
                    .map(|id| KLogEntry {
                        id,
                        timestamp: id,
                        node_id: 1,
                        request_id: None,
                        level: KLogLevel::Info,
                        source: Some("resource".into()),
                        attrs: Default::default(),
                        message: payload(&mut random, bytes),
                    })
                    .collect();
                seed_store.append(items).await.map_err(string)?;
            }
            for id in 0..meta_entries {
                seed_store
                    .commit_apply(KLogStateUpdate {
                        put_meta: Some(KLogMetaEntry {
                            key: format!("meta/{id:010}"),
                            value: payload(&mut random, bytes),
                            updated_at: id,
                            updated_by: 1,
                            revision: id + 1,
                        }),
                        state_machine_meta: KLogStateMachineMeta {
                            meta_revision: id + 1,
                            maintenance: KLogMaintenanceState {
                                last_log_id: entries,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        ..Default::default()
                    })
                    .await
                    .map_err(string)?;
            }
            Ok(())
        })
    })
    .await
    .map_err(string)??;
    report["seed_ms"] = json!(started.elapsed().as_millis());
    let manager = KLogStateStoreManager::new(Arc::new(Box::new(store.clone())))
        .await
        .map_err(string)?;
    for (name, query, expected) in [
        (
            "query_page",
            KLogQuery {
                limit: 100,
                ..Default::default()
            },
            false,
        ),
        (
            "query_sparse",
            KLogQuery {
                limit: 1,
                attr_key: Some("missing".into()),
                ..Default::default()
            },
            config.entries > 10_000,
        ),
        (
            "query_source_sparse",
            KLogQuery {
                limit: 1,
                source: Some("resource".into()),
                attr_key: Some("missing".into()),
                ..Default::default()
            },
            config.entries > 10_000,
        ),
        (
            "query_level_sparse",
            KLogQuery {
                limit: 1,
                level: Some(KLogLevel::Info),
                attr_key: Some("missing".into()),
                ..Default::default()
            },
            config.entries > 10_000,
        ),
    ] {
        monitor.phase(name);
        report[name] = measure_query(&store, config, query, expected).await?;
    }
    monitor.phase("snapshot_build");
    let started = Instant::now();
    let snapshot = manager.build_snapshot().await.map_err(string)?;
    report["snapshot_build_ms"] = json!(started.elapsed().as_millis());
    report["snapshot_bytes"] = json!(snapshot.data.len());
    monitor.phase("snapshot_restore");
    let target_path = config.work_dir.join("restored");
    let target = tokio::task::spawn_blocking(move || {
        RocksDbStateStore::open_with_mode(&target_path, RocksDbSnapshotMode::BackupEngine)
    })
    .await
    .map_err(string)??;
    let target_resources = target.snapshot_resources();
    let target = KLogStateStoreManager::new(Arc::new(Box::new(target)))
        .await
        .map_err(string)?;
    let started = Instant::now();
    target.install_snapshot(snapshot).await.map_err(string)?;
    report["snapshot_restore_ms"] = json!(started.elapsed().as_millis());
    monitor.phase("verify_restore");
    let mut verified = 0_u64;
    loop {
        let query = KLogQuery {
            start_id: Some(verified + 1),
            limit: 256,
            ..Default::default()
        };
        let expected = manager.query_entries(query.clone()).await.map_err(string)?;
        let actual = target.query_entries(query).await.map_err(string)?;
        if expected != actual {
            return Err("snapshot restored log page differs from source".into());
        }
        if actual.is_empty() {
            break;
        }
        verified += actual.len() as u64;
        if verified > config.entries {
            return Err("snapshot restored too many logs".into());
        }
    }
    if verified != config.entries {
        return Err(format!(
            "restored log count {verified} != {}",
            config.entries
        ));
    }
    for id in 0..config.meta_entries {
        let key = format!("meta/{id:010}");
        let expected = manager.get_meta_entry(&key).await.map_err(string)?;
        let actual = target.get_meta_entry(&key).await.map_err(string)?;
        if expected.is_none() || expected != actual {
            return Err(format!("restored meta mismatch at {key}"));
        }
    }
    report["verified_logs"] = json!(verified);
    report["verified_meta"] = json!(config.meta_entries);
    report["restored_next_log_id"] = json!(target.peek_next_log_id());
    if target.peek_next_log_id() != config.entries + 1 {
        return Err("restored next_log_id mismatch".into());
    }
    report["snapshot_budget"] = json!({"source_peak_reserved_bytes": source_resources.peak(), "target_peak_reserved_bytes": target_resources.peak(), "source_remaining_bytes": source_resources.used(), "target_remaining_bytes": target_resources.used(), "limits": source_resources.limits});
    manager.wait_io_idle().await.map_err(string)?;
    target.wait_io_idle().await.map_err(string)?;
    Ok(())
}

pub async fn run(args: Vec<String>) -> Result<(), String> {
    let config = Config::parse(args)?;
    rss_field("VmRSS:")?;
    std::fs::create_dir_all(&config.work_dir).map_err(string)?;
    let mut monitor = Monitor::new(config.work_dir.clone());
    let mut report = json!({"schema_version":1, "kind":"resource_baseline", "status":"running", "config":config,
        "query_limits":KLogQueryLimits::default(), "build_profile":if cfg!(debug_assertions) { "debug" } else { "release" },
        "scope":"single-process state-store baseline; seeded in batches without Raft/network; sync writes; BackupEngine; no dedup dataset",
        "sampling":"100ms and phase boundaries; directory bytes are namespace lengths, allocated bytes deduplicate inode hard links; sampled peaks are lower bounds",
        "cpu_model":std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default().lines().find(|line| line.starts_with("model name")).unwrap_or("unknown"),
        "memory_total":std::fs::read_to_string("/proc/meminfo").unwrap_or_default().lines().next().unwrap_or("unknown")});
    let started = Instant::now();
    let outcome = workload(&config, &monitor, &mut report).await;
    let resources = monitor.finish();
    let outcome = outcome.and_then(|()| {
        if resources
            .values()
            .any(|resource| resource.sample_errors > 0)
        {
            Err("resource sampling errors; baseline incomplete".into())
        } else {
            Ok(())
        }
    });
    report["resources"] = json!(resources);
    report["process_vm_hwm_bytes"] = json!(rss_field("VmHWM:")?);
    report["elapsed_ms"] = json!(started.elapsed().as_millis());
    report["status"] = json!(if outcome.is_ok() { "passed" } else { "failed" });
    report["error"] = json!(outcome.as_ref().err());
    std::fs::write(
        &config.report_json,
        serde_json::to_vec_pretty(&report).map_err(string)?,
    )
    .map_err(string)?;
    println!("resource report: {}", config.report_json.display());
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resource_dataset_generation_is_repeatable_and_size_bounded() {
        let mut a = rand::rngs::StdRng::seed_from_u64(3);
        let mut b = rand::rngs::StdRng::seed_from_u64(3);
        assert_eq!(payload(&mut a, 2048), payload(&mut b, 2048));
        assert_eq!(payload(&mut a, 31).len(), 31);
        assert!(
            Config::parse(vec![
                "--work-dir".into(),
                std::env::temp_dir().to_string_lossy().into_owned(),
                "--report-json".into(),
                std::env::temp_dir()
                    .join("klog-resource-report.json")
                    .to_string_lossy()
                    .into_owned()
            ])
            .is_err()
        );
        assert!(Config::parse(vec!["--work-dir".into()]).is_err());
    }
}
