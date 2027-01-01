use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

const HEALTH_WINDOW_MS: u64 = 5 * 60 * 1_000;
const CIRCUIT_FAILURE_THRESHOLD: u32 = 3;
const CIRCUIT_OPEN_MS: u64 = 30 * 1_000;
const MODEL_UNAVAILABLE_MS: u64 = 5 * 60 * 1_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HealthFailureKind {
    Transient,
    ModelUnavailable,
    Permanent,
    /// The Provider's own account has no balance left: about the Provider,
    /// not the model, and no sample of the model.
    BalanceExhausted,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ModelHealthSnapshot {
    pub model_available: bool,
    pub degraded: bool,
    pub circuit_open: bool,
    pub p50_latency_ms: Option<f64>,
    pub p95_latency_ms: Option<f64>,
    pub error_rate_5m: Option<f64>,
    pub recent_failures: u32,
}

#[derive(Clone, Debug)]
struct HealthSample {
    at_ms: u64,
    latency_ms: f64,
    failed: bool,
}

#[derive(Clone, Debug, Default)]
struct HealthEntry {
    samples: VecDeque<HealthSample>,
    consecutive_failures: u32,
    circuit_open_until_ms: Option<u64>,
    model_unavailable_until_ms: Option<u64>,
    /// A failing state was reported and has not recovered yet.
    reported: bool,
}

/// A model started failing (`reason`) or succeeded again after that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HealthTransition {
    Failing {
        exact_model: String,
        reason: &'static str,
    },
    Recovered {
        exact_model: String,
    },
    /// A call found the Provider's account without balance; reported once
    /// until a call of that Provider succeeds again.
    BalanceExhausted {
        provider_instance_name: String,
        exact_model: String,
    },
    /// A call of a Provider reported without balance succeeded.
    BalanceRestored {
        provider_instance_name: String,
    },
    /// What was observed about a Provider reported without balance was
    /// forgotten (`clear_provider`): that report is over.
    BalanceForgotten {
        provider_instance_name: String,
    },
}

pub(crate) type HealthObserver = Arc<dyn Fn(HealthTransition) + Send + Sync>;

/// Observed failures and latency of each exact model. Only for display,
/// alerts and a request's `max_latency_ms`: it never changes the route.
#[derive(Clone, Default)]
pub(crate) struct ModelHealthRegistry {
    entries: Arc<Mutex<BTreeMap<String, HealthEntry>>>,
    /// Providers whose account was found without balance and none of whose
    /// calls succeeded since.
    balance_exhausted: Arc<Mutex<BTreeSet<String>>>,
    observer: Option<HealthObserver>,
}

impl ModelHealthRegistry {
    /// Report each start and end of a failing period once.
    pub(crate) fn with_observer(mut self, observer: HealthObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    pub(crate) fn record_success(
        &self,
        exact_model: &str,
        provider_instance_name: &str,
        latency_ms: f64,
        at_ms: u64,
    ) {
        let restored = self
            .balance_exhausted
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(provider_instance_name);
        if restored {
            if let Some(observer) = &self.observer {
                observer(HealthTransition::BalanceRestored {
                    provider_instance_name: provider_instance_name.to_owned(),
                });
            }
        }
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for key in [model_key(exact_model)] {
            let entry = entries.entry(key).or_default();
            prune(entry, at_ms);
            entry.samples.push_back(HealthSample {
                at_ms,
                latency_ms: latency_ms.max(0.0),
                failed: false,
            });
            entry.consecutive_failures = 0;
            entry.circuit_open_until_ms = None;
            entry.model_unavailable_until_ms = None;
            if std::mem::take(&mut entry.reported) {
                if let Some(observer) = &self.observer {
                    observer(HealthTransition::Recovered {
                        exact_model: exact_model.to_owned(),
                    });
                }
            }
        }
    }

    pub(crate) fn record_failure(
        &self,
        exact_model: &str,
        provider_instance_name: &str,
        latency_ms: f64,
        kind: HealthFailureKind,
        at_ms: u64,
    ) {
        if kind == HealthFailureKind::BalanceExhausted {
            let first = self
                .balance_exhausted
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(provider_instance_name.to_owned());
            if first {
                if let Some(observer) = &self.observer {
                    observer(HealthTransition::BalanceExhausted {
                        provider_instance_name: provider_instance_name.to_owned(),
                        exact_model: exact_model.to_owned(),
                    });
                }
            }
            return;
        }
        if kind == HealthFailureKind::Permanent {
            return;
        }
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let keys = [model_key(exact_model)];
        for key in keys {
            let entry = entries.entry(key).or_default();
            prune(entry, at_ms);
            entry.samples.push_back(HealthSample {
                at_ms,
                latency_ms: latency_ms.max(0.0),
                failed: true,
            });
            entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
            let reason = if kind == HealthFailureKind::ModelUnavailable {
                entry.model_unavailable_until_ms = Some(at_ms.saturating_add(MODEL_UNAVAILABLE_MS));
                Some("model_unavailable")
            } else if entry.consecutive_failures >= CIRCUIT_FAILURE_THRESHOLD {
                entry.circuit_open_until_ms = Some(at_ms.saturating_add(CIRCUIT_OPEN_MS));
                Some("consecutive_failures")
            } else {
                None
            };
            if let Some(reason) = reason.filter(|_| !entry.reported) {
                entry.reported = true;
                if let Some(observer) = &self.observer {
                    observer(HealthTransition::Failing {
                        exact_model: exact_model.to_owned(),
                        reason,
                    });
                }
            }
        }
    }

    /// Forget what was observed about a Provider's models, after an
    /// administrator changed its configuration.
    pub(crate) fn clear_provider(&self, provider_instance_name: &str) {
        let forgotten = self
            .balance_exhausted
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(provider_instance_name);
        if forgotten {
            if let Some(observer) = &self.observer {
                observer(HealthTransition::BalanceForgotten {
                    provider_instance_name: provider_instance_name.to_owned(),
                });
            }
        }
        let suffix = format!("@{provider_instance_name}");
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|key, _| !key.ends_with(&suffix));
    }

    pub(crate) fn snapshot(
        &self,
        exact_model: &str,
        _provider_instance_name: &str,
        at_ms: u64,
    ) -> ModelHealthSnapshot {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let model = snapshot_entry(entries.get_mut(&model_key(exact_model)), at_ms);
        ModelHealthSnapshot {
            model_available: model.model_available,
            degraded: model.degraded,
            circuit_open: model.circuit_open,
            p50_latency_ms: model.p50_latency_ms,
            p95_latency_ms: model.p95_latency_ms,
            error_rate_5m: model.error_rate_5m,
            recent_failures: model.recent_failures,
        }
    }
}

fn snapshot_entry(entry: Option<&mut HealthEntry>, at_ms: u64) -> ModelHealthSnapshot {
    let Some(entry) = entry else {
        return ModelHealthSnapshot {
            model_available: true,
            ..Default::default()
        };
    };
    prune(entry, at_ms);
    let model_available = entry
        .model_unavailable_until_ms
        .is_none_or(|until| at_ms >= until);
    let circuit_open = entry
        .circuit_open_until_ms
        .is_some_and(|until| at_ms < until);
    let failures = entry.samples.iter().filter(|sample| sample.failed).count();
    let error_rate_5m =
        (!entry.samples.is_empty()).then(|| failures as f64 / entry.samples.len() as f64);
    let mut latencies = entry
        .samples
        .iter()
        .map(|sample| sample.latency_ms)
        .collect::<Vec<_>>();
    latencies.sort_by(f64::total_cmp);
    let percentile = |ratio: f64| {
        (!latencies.is_empty()).then(|| {
            let index = ((latencies.len() - 1) as f64 * ratio).ceil() as usize;
            latencies[index]
        })
    };
    ModelHealthSnapshot {
        model_available,
        degraded: !model_available || circuit_open || entry.consecutive_failures > 0,
        circuit_open,
        p50_latency_ms: percentile(0.50),
        p95_latency_ms: percentile(0.95),
        error_rate_5m,
        recent_failures: entry.consecutive_failures,
    }
}

fn prune(entry: &mut HealthEntry, at_ms: u64) {
    let cutoff = at_ms.saturating_sub(HEALTH_WINDOW_MS);
    while entry
        .samples
        .front()
        .is_some_and(|sample| sample.at_ms < cutoff)
    {
        entry.samples.pop_front();
    }
    if entry
        .circuit_open_until_ms
        .is_some_and(|until| at_ms >= until)
    {
        entry.circuit_open_until_ms = None;
    }
    if entry
        .model_unavailable_until_ms
        .is_some_and(|until| at_ms >= until)
    {
        entry.model_unavailable_until_ms = None;
    }
}

fn model_key(exact_model: &str) -> String {
    format!("model:{exact_model}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_windowed_health_and_model_circuit() {
        let health = ModelHealthRegistry::default();
        for (at_ms, latency_ms) in [(1, 100.0), (2, 200.0), (3, 300.0)] {
            health.record_failure(
                "model-a@provider",
                "provider",
                latency_ms,
                HealthFailureKind::Transient,
                at_ms,
            );
        }
        let open = health.snapshot("model-a@provider", "provider", 3);
        assert!(open.circuit_open);
        assert_eq!(open.error_rate_5m, Some(1.0));
        assert_eq!(open.p50_latency_ms, Some(200.0));
        assert_eq!(open.p95_latency_ms, Some(300.0));
        let unaffected = health.snapshot("model-b@provider", "provider", 3);
        assert!(!unaffected.circuit_open);
        assert_eq!(unaffected.error_rate_5m, None);
        health.record_success("model-a@provider", "provider", 50.0, 4);
        let recovered = health.snapshot("model-a@provider", "provider", 4);
        assert!(!recovered.circuit_open);
        assert_eq!(recovered.recent_failures, 0);
        assert_eq!(recovered.error_rate_5m, Some(0.75));
    }

    #[test]
    fn model_unavailable_is_scoped_to_exact_model() {
        let health = ModelHealthRegistry::default();
        health.record_failure(
            "missing@provider",
            "provider",
            10.0,
            HealthFailureKind::ModelUnavailable,
            1,
        );
        assert!(
            !health
                .snapshot("missing@provider", "provider", 2)
                .model_available
        );
        assert!(
            health
                .snapshot("other@provider", "provider", 2)
                .model_available
        );
        assert!(
            health
                .snapshot("missing@provider", "provider", MODEL_UNAVAILABLE_MS + 1)
                .model_available
        );
    }

    #[test]
    fn a_failing_period_is_reported_once_and_closed_by_a_success() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let health = ModelHealthRegistry::default().with_observer(Arc::new(move |transition| {
            sink.lock().unwrap().push(transition)
        }));
        for at in 0..6 {
            health.record_failure("m@p", "p", 10.0, HealthFailureKind::Transient, at);
        }
        health.record_failure("m@p", "p", 10.0, HealthFailureKind::ModelUnavailable, 7);
        health.record_success("m@p", "p", 10.0, 8);
        health.record_success("m@p", "p", 10.0, 9);
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            [
                HealthTransition::Failing {
                    exact_model: "m@p".into(),
                    reason: "consecutive_failures"
                },
                HealthTransition::Recovered {
                    exact_model: "m@p".into()
                },
            ]
        );
        health.clear_provider("p");
        assert!(health.snapshot("m@p", "p", 10).model_available);
    }

    #[test]
    fn a_provider_without_balance_is_reported_once_until_one_of_its_calls_succeeds() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let health = ModelHealthRegistry::default().with_observer(Arc::new(move |transition| {
            sink.lock().unwrap().push(transition)
        }));
        for (at, model) in [(1, "a@sn"), (2, "b@sn"), (3, "a@sn")] {
            health.record_failure(model, "sn", 10.0, HealthFailureKind::BalanceExhausted, at);
        }
        // Not a failure of the model: no circuit, no failing period.
        assert!(!health.snapshot("a@sn", "sn", 4).circuit_open);
        assert_eq!(health.snapshot("a@sn", "sn", 4).recent_failures, 0);
        // Another Provider's success does not restore this one.
        health.record_success("c@other", "other", 10.0, 5);
        health.record_success("b@sn", "sn", 10.0, 6);
        health.record_success("a@sn", "sn", 10.0, 7);
        health.record_failure("a@sn", "sn", 10.0, HealthFailureKind::BalanceExhausted, 8);
        // A new configuration of the Provider starts over.
        health.clear_provider("sn");
        health.clear_provider("sn");
        health.record_failure("a@sn", "sn", 10.0, HealthFailureKind::BalanceExhausted, 9);
        let exhausted = |model: &str| HealthTransition::BalanceExhausted {
            provider_instance_name: "sn".into(),
            exact_model: model.into(),
        };
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            [
                exhausted("a@sn"),
                HealthTransition::BalanceRestored {
                    provider_instance_name: "sn".into()
                },
                exhausted("a@sn"),
                HealthTransition::BalanceForgotten {
                    provider_instance_name: "sn".into()
                },
                exhausted("a@sn"),
            ]
        );
    }
}
