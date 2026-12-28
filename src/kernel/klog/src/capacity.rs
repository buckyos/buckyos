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
