use super::*;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Config {
    pub seconds: u64,
    pub rate: u64,
    pub seed_entries: u64,
}
impl Config {
    pub(crate) fn from_env() -> Result<Self, String> {
        let value = |name: &str, default: u64| -> Result<u64, String> {
            std::env::var(name).map_or(Ok(default), |v| v.parse().map_err(error))
        };
        let config = Self {
            seconds: value("KLOG_VM_SOAK_SECONDS", 3600)?,
            rate: value("KLOG_VM_SOAK_RATE", 10)?,
            seed_entries: value("KLOG_VM_SOAK_SEED", 500_000)?,
        };
        config.validate()?;
        Ok(config)
    }
    fn validate(&self) -> Result<(), String> {
        if !(60..=86400).contains(&self.seconds)
            || !(1..=50).contains(&self.rate)
            || ![20_000, 100_000, 500_000].contains(&self.seed_entries)
            || self.seed_entries + 131_200 + self.seconds * self.rate + 2 > 1_000_000
        {
            return Err("soak requires 60..86400 seconds, 1..50 requests/s, seed 20000/100000/500000 and at most 1M total records including catchup allowance".into());
        }
        Ok(())
    }
}

fn completed(
    config: &Config,
    elapsed: Duration,
    acknowledged: u64,
    windows: &[Value],
) -> Result<(), String> {
    if elapsed < Duration::from_secs(config.seconds)
        || acknowledged == 0
        || windows.is_empty()
        || windows
            .iter()
            .any(|w| w["acknowledged"].as_u64().unwrap_or(0) == 0)
    {
        return Err("soak duration or completed write windows are missing".into());
    }
    Ok(())
}

impl Lab {
    async fn soak_checkpoint(
        &self,
        ledger: &mut Ledger,
        file: &Journal,
        window: u64,
    ) -> Result<Value, String> {
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let client = self.client(leader).with_timeout(Duration::from_secs(10));
        let key = "vm-meta/00999";
        let old = ledger.meta.get(key).ok_or("missing soak CAS key")?.clone();
        let value = format!("soak-window-{window}");
        let request = KLogMetaPutRequest {
            key: key.into(),
            value: value.clone(),
            expected_revision: Some(old.1),
        };
        let resolved = AtomicU64::new(0);
        let result = confirmed_meta(
            &client,
            file,
            "soak",
            MetaTransition {
                key,
                before: Some((&old.0, old.1)),
                after: Some((&value, ledger.revision + 1)),
                revision: ledger.revision,
            },
            &resolved,
            || client.put_meta(request.clone()),
        )
        .await?
        .map_err(error)?;
        ledger.revision += 1;
        if result.is_some_and(|r| r.key != key || r.revision != ledger.revision) {
            return Err("soak CAS revision mismatch".into());
        }
        ledger
            .meta
            .insert(key.into(), (value.clone(), ledger.revision));
        let rejected = AtomicU64::new(0);
        retry_meta_conflict(
            file,
            "soak",
            MetaTransition {
                key,
                before: Some((&value, ledger.revision)),
                after: Some((&value, ledger.revision)),
                revision: ledger.revision,
            },
            &rejected,
            || client.put_meta(request.clone()),
            || {
                client.query_meta(KLogMetaQueryRequest {
                    key: Some(key.into()),
                    strong_read: Some(true),
                    ..Default::default()
                })
            },
        )
        .await?;
        ledger.conflicts += 1;
        let (&seq, &id) = ledger
            .sequences
            .last_key_value()
            .ok_or("missing soak dedup anchor")?;
        let duplicate = client
            .append_log(super::request(&self.remote, seq))
            .await
            .map_err(error)?;
        if duplicate.id != id {
            return Err("soak immediate retry changed ID".into());
        }
        let goal = self
            .health_report(leader)
            .await?
            .last_applied
            .ok_or("missing soak drain goal")?
            .index;
        timeout(Duration::from_secs(60), self.wait_applied(goal))
            .await
            .map_err(|_| "soak checkpoint failed to drain in 60 seconds".to_string())??;
        let mut nodes = Vec::new();
        for node in 1..=3 {
            let query = self
                .client(node)
                .query_log(KLogQueryRequest {
                    start_id: Some(id),
                    limit: Some(1),
                    ..Default::default()
                })
                .await
                .map_err(error)?;
            if query.items.len() != 1 || query.items[0].id != id {
                return Err("soak tail missing on a replica".into());
            }
            ledger.check_log(&self.remote, &query.items[0])?;
            if !self.ready(node).await? {
                return Err("soak node not ready".into());
            }
            let started = Instant::now();
            let capacity = self.capacity_report(node).await?;
            let latency = started.elapsed().as_micros();
            if let klog::capacity::KLogCapacitySample::Error { message } = &capacity.state {
                return Err(message.clone());
            }
            let budget = capacity.snapshots.as_ref().ok_or("missing soak budget")?;
            if budget.reserved_bytes > self.large_state.unwrap().temporary_bytes()
                || budget.peak_reserved_bytes > self.large_state.unwrap().temporary_bytes()
            {
                return Err("soak temporary budget exceeded".into());
            }
            let sample = self.resource_report(node).await?;
            nodes.push(json!({"node":node,"capacity_us":latency,"capacity":capacity,"resources":sample["last"],"health":self.health_report(node).await?}));
        }
        Ok(
            json!({"nodes":nodes,"meta_revision":ledger.revision,"confirmed_after_unknown":resolved.load(Ordering::Relaxed),"conflicts_retried_after_unknown":rejected.load(Ordering::Relaxed),"dedup_sequence":seq}),
        )
    }

    pub(super) async fn run_soak(
        &self,
        config: Config,
        ledger: &mut Ledger,
        file: &Journal,
    ) -> Result<Value, String> {
        config.validate()?;
        self.resource_phase("soak").await?;
        let began = Instant::now();
        let mut next = ledger.sequences.last_key_value().ok_or("missing seed")?.0 + 1;
        let initial_logs = ledger.logs.len();
        let clients = self.large_clients(1);
        let mut interval = tokio::time::interval(Duration::from_secs_f64(1.0 / config.rate as f64));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut windows = Vec::new();
        let mut window_start = began;
        let mut count = 0_u64;
        let mut latency = LatencyHistogram::default();
        let mut failures = LatencyHistogram::default();
        let mut errors = BTreeMap::<String, u64>::new();
        let window_file = Arc::new(Mutex::new(
            fs::File::create(self.local.join("soak-windows.daemon.log")).map_err(error)?,
        ));
        while began.elapsed() < Duration::from_secs(config.seconds) {
            self.check_monitors().await?;
            interval.tick().await;
            if began.elapsed() >= Duration::from_secs(config.seconds) {
                break;
            }
            if ledger.logs.len() >= 1_000_000 {
                return Err("soak record budget exhausted before duration".into());
            }
            let req = request(&self.remote, next);
            journal(
                file,
                json!({"event":"intent","phase":"soak","sequence":next,"request":req,"elapsed_us":began.elapsed().as_micros()}),
            )?;
            let deadline = Instant::now() + Duration::from_secs(30);
            let client = &clients[next as usize % clients.len()];
            let id = timeout(Duration::from_secs(30), async {
                for attempt in 0..128 {
                    let start = Instant::now();
                    let result = client.append_log(req.clone()).await;
                    let elapsed = start.elapsed().as_micros() as u64;
                    match result {
                        Ok(reply) => {
                            latency.record(elapsed);
                            journal(file,json!({"event":"acknowledged","phase":"soak","sequence":next,"id":reply.id,"attempt":attempt,"latency_us":elapsed,"elapsed_us":began.elapsed().as_micros()}))?;
                            return Ok::<u64,String>(reply.id);
                        }
                        Err(e) => {
                            failures.record(elapsed);
                            *errors.entry(format!("{:?}",e.error_code)).or_default() += 1;
                            journal(file,json!({"event":"unconfirmed","phase":"soak","sequence":next,"attempt":attempt,"error":e.to_string(),"elapsed_us":began.elapsed().as_micros()}))?;
                            if !e.retryable || !matches!(e.error_code,KLogErrorCode::Timeout|KLogErrorCode::Unavailable|KLogErrorCode::NotLeader|KLogErrorCode::LeaderUnavailable|KLogErrorCode::Overloaded) {return Err(e.to_string());}
                        }
                    }
                    if Instant::now() >= deadline {break;}
                    sleep(Duration::from_millis(250)).await;
                }
                Err("soak request retry budget exhausted".into())
            }).await.map_err(|_| "soak request deadline expired with an unconfirmed outcome".to_string())??;
            ledger.acknowledge(id, next)?;
            next += 1;
            count += 1;
            if window_start.elapsed() >= Duration::from_secs(30) {
                let proof = self
                    .guarded(self.soak_checkpoint(ledger, file, windows.len() as u64))
                    .await?;
                let window = json!({"window":windows.len(),"elapsed_seconds":began.elapsed().as_secs_f64(),"window_seconds":window_start.elapsed().as_secs_f64(),"acknowledged":count,"verified_total":ledger.logs.len(),"success_latency":latency.summary(),"failure_latency":failures.summary(),"errors":errors,"proof":proof});
                journal(&window_file, window.clone())?;
                windows.push(window);
                fs::write(self.local.join("soak.json"),serde_json::to_vec_pretty(&json!({"schema_version":1,"status":"running","config":config,"completed_windows":windows.len(),"last_window":windows.last()})).map_err(error)?).map_err(error)?;
                println!(
                    "VM soak progress: elapsed={:.1}s, acknowledged={}, windows={}",
                    began.elapsed().as_secs_f64(),
                    ledger.logs.len() - initial_logs,
                    windows.len()
                );
                window_start = Instant::now();
                count = 0;
                latency = Default::default();
                failures = Default::default();
                errors.clear();
            }
        }
        if count > 0 {
            let proof = self
                .guarded(self.soak_checkpoint(ledger, file, windows.len() as u64))
                .await?;
            let window = json!({"window":windows.len(),"elapsed_seconds":began.elapsed().as_secs_f64(),"window_seconds":window_start.elapsed().as_secs_f64(),"acknowledged":count,"verified_total":ledger.logs.len(),"success_latency":latency.summary(),"failure_latency":failures.summary(),"errors":errors,"proof":proof});
            journal(&window_file, window.clone())?;
            windows.push(window);
        }
        let elapsed = began.elapsed();
        completed(
            &config,
            elapsed,
            (ledger.logs.len() - initial_logs) as u64,
            &windows,
        )?;
        self.resource_phase("verification").await?;
        self.guarded(self.verify_large(ledger)).await?;
        let summary = json!({"config":config,"elapsed_seconds":elapsed.as_secs_f64(),"acknowledged":ledger.logs.len()-initial_logs,"verified_logs":ledger.logs.len(),"meta_revision":ledger.revision,"windows":windows.len(),"status":"passed"});
        fs::write(self.local.join("soak.json"),serde_json::to_vec(&json!({"schema_version":1,"status":"passed","summary":summary,"windows":windows,"sampling":"30s windows; rate is a request upper bound with skipped missed ticks; checkpoint overhead is included; full history is verified before and after sustained load"})).map_err(error)?).map_err(error)?;
        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duration_rate_and_total_history_are_bounded() {
        for (seconds, rate, seed_entries, valid) in [
            (60, 1, 20000, true),
            (40418, 21, 20000, true),
            (40419, 21, 20000, false),
            (3600, 10, 500000, true),
            (86400, 4, 500000, true),
            (59, 1, 20000, false),
            (86401, 1, 20000, false),
            (3600, 0, 500000, false),
            (3600, 51, 20000, false),
            (86400, 10, 500000, false),
            (3600, 10, 0, false),
        ] {
            assert_eq!(
                Config {
                    seconds,
                    rate,
                    seed_entries
                }
                .validate()
                .is_ok(),
                valid
            );
        }
    }
    #[test]
    fn completion_requires_full_duration_and_nonempty_windows() {
        let config = Config {
            seconds: 60,
            rate: 1,
            seed_entries: 20000,
        };
        assert!(
            completed(
                &config,
                Duration::from_secs(60),
                1,
                &[json!({"acknowledged":1})]
            )
            .is_ok()
        );
        for (seconds, count, windows) in [
            (59, 1, vec![json!({"acknowledged":1})]),
            (60, 0, vec![]),
            (60, 1, vec![json!({"acknowledged":0})]),
        ] {
            assert!(completed(&config, Duration::from_secs(seconds), count, &windows).is_err());
        }
    }
}
