use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KLogDiskPolicy {
    pub min_free_bytes: u64,
    pub resume_free_bytes: u64,
}

impl Default for KLogDiskPolicy {
    fn default() -> Self {
        Self {
            min_free_bytes: 128 * 1024 * 1024,
            resume_free_bytes: 256 * 1024 * 1024,
        }
    }
}

impl KLogDiskPolicy {
    pub fn validate(&self) -> Result<(), String> {
        if self.min_free_bytes == 0 || self.resume_free_bytes <= self.min_free_bytes {
            return Err("storage.disk requires 0 < min_free_bytes < resume_free_bytes".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KLogDiskReport {
    pub enabled: bool,
    pub blocked: bool,
    pub available_bytes: Option<u64>,
    pub min_free_bytes: u64,
    pub resume_free_bytes: u64,
    pub sample_age_ms: Option<u64>,
    pub reason: Option<String>,
}

struct Sample {
    at: Option<Instant>,
    available: Option<u64>,
    blocked: bool,
    error: Option<String>,
}

pub struct KLogDiskGuard {
    path: Option<PathBuf>,
    policy: KLogDiskPolicy,
    sample: Mutex<Sample>,
}

impl KLogDiskGuard {
    pub fn new(path: PathBuf, policy: KLogDiskPolicy) -> Result<Arc<Self>, String> {
        policy.validate()?;
        Ok(Arc::new(Self {
            path: Some(path),
            policy,
            sample: Mutex::new(Sample {
                at: None,
                available: None,
                blocked: false,
                error: None,
            }),
        }))
    }

    pub fn disabled() -> Arc<Self> {
        Arc::new(Self {
            path: None,
            policy: Default::default(),
            sample: Mutex::new(Sample {
                at: None,
                available: None,
                blocked: false,
                error: None,
            }),
        })
    }

    pub async fn refresh(&self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let value = tokio::task::spawn_blocking(move || {
            fs2::available_space(path).map_err(|e| e.to_string())
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        self.record(value, Instant::now());
    }

    fn record(&self, value: Result<u64, String>, now: Instant) {
        let mut sample = self.sample.lock().unwrap();
        let previous = sample.blocked;
        sample.at = Some(now);
        match value {
            Ok(available) => {
                sample.blocked = available < self.policy.min_free_bytes
                    || (previous && available < self.policy.resume_free_bytes);
                sample.available = Some(available);
                sample.error = None;
            }
            Err(error) => {
                warn!("Klog disk probe failed: {error}");
                sample.available = None;
                sample.blocked = true;
                sample.error = Some(error);
            }
        }
        if previous != sample.blocked {
            warn!(
                "Klog disk write admission changed: blocked={}, available_bytes={:?}, min_free_bytes={}, resume_free_bytes={}",
                sample.blocked,
                sample.available,
                self.policy.min_free_bytes,
                self.policy.resume_free_bytes
            );
        }
    }

    pub fn report(&self) -> KLogDiskReport {
        let sample = self.sample.lock().unwrap();
        let age = sample.at.map(|at| at.elapsed());
        let stale = age.is_none_or(|age| age > Duration::from_secs(5));
        let enabled = self.path.is_some();
        let blocked = enabled && (sample.blocked || stale);
        KLogDiskReport {
            enabled,
            blocked,
            available_bytes: sample.available,
            min_free_bytes: self.policy.min_free_bytes,
            resume_free_bytes: self.policy.resume_free_bytes,
            sample_age_ms: age.map(|age| age.as_millis() as u64),
            reason: if !blocked {
                None
            } else if stale {
                Some("disk_sample_stale".into())
            } else if let Some(error) = &sample.error {
                Some(format!("disk_probe_failed: {error}"))
            } else {
                Some("disk_space_low".into())
            },
        }
    }
}

pub const CAPACITY_PATH: &str = "/klog/admin/capacity";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KLogCapacityReport {
    pub snapshots: Option<crate::snapshot_io::SnapshotResourceReport>,
    pub node_id: crate::KNodeId,
    pub current_leader: Option<crate::KNodeId>,
    pub state: KLogCapacitySample,
    pub disk: KLogDiskReport,
    pub maintenance: KLogMaintenanceReport,
}

pub const CAPACITY_SAMPLE_TIMEOUT_MS: u64 = 250;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum KLogCapacitySample {
    Ready {
        #[serde(flatten)]
        state: KLogCapacityState,
    },
    Busy,
    TimedOut,
    Error {
        message: String,
    },
}

impl KLogCapacitySample {
    pub fn as_ready(&self) -> Option<&KLogCapacityState> {
        match self {
            Self::Ready { state } => Some(state),
            _ => None,
        }
    }
    pub fn status(&self) -> &'static str {
        match self {
            Self::Ready { .. } => "ready",
            Self::Busy => "busy",
            Self::TimedOut => "timed_out",
            Self::Error { .. } => "error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KLogCapacityState {
    pub last_applied: Option<crate::KLogId>,
    pub evaluated_at_ms: u64,
    pub dedup_clock_ms: u64,
    pub retention: crate::state_store::KLogMaintenanceState,
    pub retention_pending: bool,
    pub expired_requests_sampled: usize,
    pub expired_requests_has_more: bool,
    pub sample_limit: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KLogMaintenanceReport {
    pub enabled: bool,
    pub interval_ms: u64,
    pub max_batches: u64,
    pub budget_ms: u64,
    pub rounds: u64,
    pub batches_committed: u64,
    pub write_failures: u64,
    pub slow_batches: u64,
    pub last_round_batches: u64,
    pub last_round_elapsed_ms: Option<u64>,
    pub last_round_stop: Option<String>,
    pub last_error: Option<String>,
    pub in_flight_ms: Option<u64>,
    pub last_success_age_ms: Option<u64>,
}

#[derive(Default)]
struct MaintenanceSample {
    report: KLogMaintenanceReport,
    in_flight: Option<Instant>,
    last_success: Option<Instant>,
}

#[derive(Default)]
pub struct KLogMaintenanceMonitor {
    sample: Mutex<MaintenanceSample>,
}

impl KLogMaintenanceMonitor {
    pub fn configure(&self, interval_ms: u64, max_batches: u64, budget_ms: u64) {
        let mut sample = self.sample.lock().unwrap();
        sample.report.enabled = true;
        sample.report.interval_ms = interval_ms;
        sample.report.max_batches = max_batches;
        sample.report.budget_ms = budget_ms;
    }

    pub fn start_round(&self) {
        let mut sample = self.sample.lock().unwrap();
        sample.report.rounds = sample.report.rounds.saturating_add(1);
    }

    pub fn start_batch(&self) {
        self.sample.lock().unwrap().in_flight = Some(Instant::now());
    }

    pub fn slow_batch(&self) {
        let mut sample = self.sample.lock().unwrap();
        sample.report.slow_batches = sample.report.slow_batches.saturating_add(1);
    }

    pub fn finish_batch(&self, error: Option<String>) {
        let mut sample = self.sample.lock().unwrap();
        sample.in_flight = None;
        if error.is_some() {
            sample.report.write_failures = sample.report.write_failures.saturating_add(1);
        } else {
            sample.report.batches_committed = sample.report.batches_committed.saturating_add(1);
            sample.last_success = Some(Instant::now());
        }
        sample.report.last_error = error;
    }

    pub fn finish_round(&self, batches: u64, elapsed: Duration, stop: &str) {
        let mut sample = self.sample.lock().unwrap();
        sample.report.last_round_batches = batches;
        sample.report.last_round_elapsed_ms = Some(elapsed.as_millis() as u64);
        sample.report.last_round_stop = Some(stop.into());
    }

    pub fn report(&self) -> KLogMaintenanceReport {
        let sample = self.sample.lock().unwrap();
        let mut report = sample.report.clone();
        report.in_flight_ms = sample.in_flight.map(|at| at.elapsed().as_millis() as u64);
        report.last_success_age_ms = sample
            .last_success
            .map(|at| at.elapsed().as_millis() as u64);
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disk_pressure_hysteresis_stale_samples_and_probe_errors() {
        let guard = KLogDiskGuard::new(
            std::env::temp_dir(),
            KLogDiskPolicy {
                min_free_bytes: 100,
                resume_free_bytes: 200,
            },
        )
        .unwrap();
        assert!(guard.report().blocked);
        let now = Instant::now();
        guard.record(Ok(150), now);
        assert!(!guard.report().blocked);
        guard.record(Ok(99), now);
        assert!(guard.report().blocked);
        guard.record(Ok(150), now);
        assert!(guard.report().blocked);
        guard.record(Ok(200), now);
        assert!(!guard.report().blocked);
        guard.record(Ok(200), now - Duration::from_secs(6));
        assert!(guard.report().blocked);
        guard.record(Err("probe failed".into()), now);
        assert!(guard.report().blocked);
        guard.record(Ok(150), now);
        assert!(guard.report().blocked);
        guard.refresh().await;
        assert!(guard.report().available_bytes.is_some());
        let missing = KLogDiskGuard::new(
            std::env::temp_dir().join(format!("klog-missing-{}", uuid::Uuid::now_v7())),
            Default::default(),
        )
        .unwrap();
        missing.refresh().await;
        assert!(missing.report().blocked);
        assert!(missing.report().reason.unwrap().contains("probe_failed"));
        assert!(
            KLogDiskPolicy {
                min_free_bytes: 0,
                resume_free_bytes: 1
            }
            .validate()
            .is_err()
        );
        assert!(
            KLogDiskPolicy {
                min_free_bytes: 100,
                resume_free_bytes: 100
            }
            .validate()
            .is_err()
        );
    }
}
