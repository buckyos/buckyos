use super::*;

const CYCLES: u64 = 3;
const INCREMENT: u64 = 20_000;

impl Lab {
    fn interrupt_script(&self, node: u16, action: &str, cycle: u64) -> String {
        let guest = &self.inventory.nodes[(node - 1) as usize];
        format!(
            "python3 {0}/vm_snapshot_interrupt.py {action} --run {0} --node {node} --vmid {1} --data-uuid {2} --cycle {cycle}",
            self.remote, guest.vmid, guest.data_uuid
        )
    }

    pub(crate) async fn interrupt_command(
        &self,
        node: u16,
        action: &str,
        cycle: u64,
    ) -> Result<Value, String> {
        serde_json::from_str(
            &self
                .ssh(node, &self.interrupt_script(node, action, cycle))
                .await?,
        )
        .map_err(error)
    }

    async fn generation(&self, node: u16) -> Result<String, String> {
        self.ssh(
            node,
            &format!("cat {}/data/state_store.rocks/CURRENT_STATE", self.remote),
        )
        .await
    }

    async fn start_old_state(
        &self,
        victim: u16,
        generation: &str,
        ledger: &Ledger,
    ) -> Result<(), String> {
        self.ssh(victim, "sudo -n systemctl start klog-lab.service")
            .await?;
        timeout(Duration::from_secs(30), async {
            loop {
                if self.health_report(victim).await.is_ok() {
                    return Ok::<(), String>(());
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(error)??;
        if self.generation(victim).await? != generation {
            return Err("interrupted installation published a candidate before restart".into());
        }
        self.verify_large_nodes(ledger, &[victim], false).await
    }

    async fn interrupt_install(
        &mut self,
        victim: u16,
        cycle: u64,
        old: &Ledger,
        generation: &str,
    ) -> Result<Value, String> {
        let output = fs::File::create(self.local.join(format!("interrupt-{cycle}.daemon.log")))
            .map_err(error)?;
        let mut worker = Command::new("ssh")
            .arg("-F")
            .arg(&self.inventory.ssh_config)
            .arg(format!("klog-vm-{victim}"))
            .arg(self.interrupt_script(victim, "watch", cycle))
            .stdout(Stdio::from(output.try_clone().map_err(error)?))
            .stderr(Stdio::from(output))
            .kill_on_drop(true)
            .spawn()
            .map_err(error)?;
        let result = async {
            timeout(Duration::from_secs(10), async {
                loop {
                    if let Some(status) = worker.try_wait().map_err(error)? { return Err(format!("interruption observer exited before arming: {status}")); }
                    if self.ssh(victim, &format!("test -f {}/interrupt-{cycle}.json", self.remote)).await.is_ok() { return Ok::<(), String>(()); }
                    sleep(Duration::from_millis(50)).await;
                }
            }).await.map_err(error)??;
            self.storage_partition(victim, false).await?;
            let captured: Value = timeout(Duration::from_secs(125), async {
                loop {
                    self.check_monitors().await?;
                    let proof: Value = serde_json::from_str(&self.ssh(victim, &format!("cat {}/interrupt-{cycle}.json", self.remote)).await?).map_err(error)?;
                    if proof["status"] == "stopped" { return Ok::<_, String>(proof); }
                    if proof["status"] != "armed" { return Err(format!("installation capture failed: {proof}")); }
                    if let Some(status) = worker.try_wait().map_err(error)? { return Err(format!("interruption observer exited: {status}")); }
                    sleep(Duration::from_millis(50)).await;
                }
            }).await.map_err(error)??;
            if captured["pointer_stopped"] != generation || captured["candidates"].as_array().is_none_or(Vec::is_empty) {
                return Err("missing prepublication interruption proof".into());
            }
            self.finish_resource_monitors().await?;
            self.storage_partition(victim, true).await?;
            self.ssh(victim, &format!("printf '%s' kill > {}/interrupt-{cycle}.command", self.remote)).await?;
            let status = timeout(Duration::from_secs(10), worker.wait()).await.map_err(error)?.map_err(error)?;
            if !status.success() { return Err(format!("captured kill failed: {status}")); }
            let proof: Value = serde_json::from_str(&self.ssh(victim, &format!("cat {}/interrupt-{cycle}.json", self.remote)).await?).map_err(error)?;
            if proof["status"] != "killed" { return Err("observer did not confirm SIGKILL".into()); }
            timeout(Duration::from_secs(10), async {
                loop {
                    if self.ssh(victim, "systemctl show klog-lab.service -p ExecMainStatus --value").await?.trim() == "9" { return Ok::<(), String>(()); }
                    sleep(Duration::from_millis(50)).await;
                }
            }).await.map_err(error)??;
            self.start_old_state(victim, generation, old).await?;
            self.events.push(json!({"phase":"interrupted-old-state-verified","cycle":cycle,"node":victim,"verified_logs":old.logs.len(),"verified_meta":old.meta.len(),"meta_revision":old.revision,"proof":proof}));
            self.start_resource_monitors().await?;
            self.resource_phase("catchup").await?;
            Ok(proof)
        }.await;
        if result.is_err() {
            let cleanup = self.interrupt_command(victim, "cleanup", 0).await;
            let _ = worker.kill().await;
            let _ = worker.wait().await;
            cleanup?;
        }
        result
    }

    pub(crate) async fn run_snapshot_cycles(&mut self, interrupt: bool) -> Result<(), String> {
        self.prepare().await?;
        self.start_resource_monitors().await?;
        let origin = Instant::now();
        let file = Arc::new(Mutex::new(
            fs::File::create(self.local.join("cycles-history.daemon.log")).map_err(error)?,
        ));
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let victim = if leader == 1 { 2 } else { 1 };
        let healthy: Vec<_> = (1..=3).filter(|&n| n != victim).collect();
        let identity = self
            .ssh(victim, &format!("cat {}/data/identity.json", self.remote))
            .await?;
        let clients = [
            Arc::new(self.client(healthy[0])),
            Arc::new(self.client(healthy[1])),
        ];
        let mut ledger = Ledger::default();
        let initial = self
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
        for (id, seq) in initial.acknowledged {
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
        let mut next = 129;
        let mut reports = Vec::new();
        for cycle in 1..=CYCLES {
            println!(
                "VM cycles phase: cycle={cycle}, interrupt={interrupt}, confirmed={}",
                ledger.logs.len()
            );
            let leader = self.leader(&healthy, &[1, 2, 3]).await?;
            let old = ledger.clone();
            let generation = self.generation(victim).await?;
            self.finish_resource_monitors().await?;
            self.storage_partition(victim, true).await?;
            self.ssh(victim, "sudo -n systemctl stop klog-lab.service")
                .await?;
            if self
                .ssh(
                    victim,
                    "systemctl show klog-lab.service -p ActiveState --value",
                )
                .await?
                .trim()
                != "inactive"
            {
                return Err("offline follower still active".into());
            }
            self.start_resource_monitors_on(&healthy).await?;
            self.resource_phase("offline_write").await?;
            let end = next + INCREMENT - 1;
            let seed = self
                .guarded(workload(
                    self.large_clients(leader),
                    self.remote.clone(),
                    next..=end,
                    None,
                    file.clone(),
                    "offline_write",
                    origin,
                ))
                .await?;
            for &(id, seq) in &seed.acknowledged {
                ledger.acknowledge(id, seq)?;
            }
            next = end + 1;
            let meta_start = (cycle - 1) * 96;
            let offline_meta = self
                .guarded(meta_history(
                    &clients,
                    &mut ledger,
                    meta_start..(meta_start + 32),
                    &file,
                    "offline_write",
                    origin,
                ))
                .await?;
            let goal = self
                .health_report(leader)
                .await?
                .last_applied
                .ok_or("missing seeded waterline")?
                .index;
            let minimum = goal.saturating_sub(SNAPSHOT_INTERVAL);
            let leader_before = timeout(Duration::from_secs(60), async {
                loop {
                    self.check_monitors().await?;
                    let report = self.health_report(leader).await?;
                    if report.purged.is_some_and(|id| id.index >= minimum)
                        && report.snapshot.is_some_and(|id| id.index >= minimum)
                    {
                        return Ok::<_, String>(report);
                    }
                    sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .map_err(error)??;
            self.resource_phase("pre_catchup").await?;
            let comparison = self
                .guarded(workload(
                    self.large_clients(leader),
                    self.remote.clone(),
                    next..=(next + 127),
                    None,
                    file.clone(),
                    "pre_catchup",
                    origin,
                ))
                .await?;
            for &(id, seq) in &comparison.acknowledged {
                ledger.acknowledge(id, seq)?;
            }
            next += 128;
            self.start_old_state(victim, &generation, &old).await?;
            let before = self.health_report(victim).await?;
            if before.last_applied.is_none_or(|id| id.index >= minimum) {
                return Err("offline follower does not require a purged snapshot".into());
            }
            self.finish_resource_monitors().await?;
            self.start_resource_monitors().await?;
            self.resource_phase("catchup").await?;
            let done = Arc::new(AtomicBool::new(false));
            let workload_clients = self.large_clients(leader);
            let run = self.remote.clone();
            let concurrent_done = done.clone();
            let recovery_started = origin.elapsed().as_micros() as u64;
            let (concurrent, concurrent_meta, (proof, catchup)) = tokio::try_join!(
                workload(
                    workload_clients,
                    run,
                    next..=(next + 11_999),
                    Some(concurrent_done),
                    file.clone(),
                    "catchup",
                    origin
                ),
                meta_history(
                    &clients,
                    &mut ledger,
                    (meta_start + 32)..(meta_start + 64),
                    &file,
                    "catchup",
                    origin
                ),
                async {
                    let proof = if interrupt {
                        Some(
                            self.interrupt_install(victim, cycle, &old, &generation)
                                .await?,
                        )
                    } else {
                        None
                    };
                    let catchup = self
                        .observe_catchup(victim, goal, minimum, done, origin)
                        .await?;
                    Ok::<_, String>((proof, catchup))
                }
            )?;
            for &(id, seq) in &concurrent.acknowledged {
                ledger.acknowledge(id, seq)?;
            }
            next = ledger
                .sequences
                .keys()
                .next_back()
                .copied()
                .ok_or("empty sequence ledger")?
                + 1;
            let recovered = [Arc::new(self.client(victim)), Arc::new(self.client(leader))];
            let recovered_meta = self
                .guarded(meta_history(
                    &recovered,
                    &mut ledger,
                    (meta_start + 64)..(meta_start + 96),
                    &file,
                    "after_catchup",
                    origin,
                ))
                .await?;
            let final_goal = self
                .health_report(leader)
                .await?
                .last_applied
                .ok_or("missing final goal")?
                .index;
            self.wait_applied(final_goal).await?;
            let drained_at = origin.elapsed().as_micros() as u64;
            self.resource_phase("verification").await?;
            self.verify_large(&ledger).await?;
            let after = self.generation(victim).await?;
            if generation == after {
                return Err("recovery did not publish a new generation".into());
            }
            verify_identity(
                &identity,
                &self
                    .ssh(victim, &format!("cat {}/data/identity.json", self.remote))
                    .await?,
            )?;
            let anchor = end;
            let dedup = self
                .client(victim)
                .append_log(request(&self.remote, anchor))
                .await
                .map_err(error)?
                .id;
            if ledger.sequences.get(&anchor) != Some(&dedup) {
                return Err("dedup changed across recovery".into());
            }
            let recovery_end = catchup["end_us"].as_u64().ok_or("missing catchup end")?;
            let overlap = concurrent
                .attempts
                .iter()
                .filter(|(a, b, _)| *a < recovery_end && *b > recovery_started)
                .count();
            let meta_overlap = concurrent_meta["intervals_us"]
                .as_array()
                .ok_or("missing CAS intervals")?
                .iter()
                .filter(|p| {
                    p[0].as_u64().unwrap() < recovery_end
                        && p[1].as_u64().unwrap() > recovery_started
                })
                .count();
            if overlap == 0 || meta_overlap == 0 {
                return Err("no writes/CAS overlapped recovery cycle".into());
            }
            timeout(Duration::from_secs(30), async {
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
            })
            .await
            .map_err(|_| "cycle scratch/generation did not drain".to_string())??;
            let mut resources = Vec::new();
            for node in 1..=3 {
                resources.push(json!({"node":node,"report":self.resource_report(node).await?,"capacity":self.capacity_report(node).await?}));
            }
            let report = json!({"cycle":cycle,"status":"passed","increment":INCREMENT,"victim":victim,"verified_logs":ledger.logs.len(),"verified_meta_keys":ledger.meta.len(),"meta_revision":ledger.revision,"expected_cas_conflicts":ledger.conflicts,"generation_before":generation,"generation_after":after,"before":before,"leader_before":leader_before,"interruption":proof,"catchup":catchup,"recovery_started_us":recovery_started,"drained_at_us":drained_at,"total_recovery_ms":(drained_at-recovery_started) as f64/1000.0,"parallel_write_attempts":overlap,"parallel_cas_races":meta_overlap,"seed_latency":seed.latency.summary(),"comparison_latency":comparison.latency.summary(),"concurrent_latency":concurrent.latency.summary(),"concurrent_failures":concurrent.failures.summary(),"concurrent_errors":concurrent.errors,"meta_history":[offline_meta,concurrent_meta,recovered_meta],"dedup_anchor":anchor,"resources":resources});
            fs::write(
                self.local.join(format!("cycle-{cycle}.json")),
                serde_json::to_vec_pretty(&report).map_err(error)?,
            )
            .map_err(error)?;
            self.events.push(json!({"phase":"snapshot-cycle","cycle":cycle,"verified_logs":ledger.logs.len(),"meta_revision":ledger.revision}));
            reports.push(report);
            println!(
                "VM cycle passed: {cycle}, full logs={}, meta revision={}",
                ledger.logs.len(),
                ledger.revision
            );
        }
        self.finish_resource_monitors().await?;
        for (&id, &seq) in &ledger.logs {
            self.history.insert(id, payload(seq));
        }
        fs::write(self.local.join("snapshot-cycles.json"), serde_json::to_vec_pretty(&json!({"schema_version":1,"status":"passed","interrupt":interrupt,"cycles":reports,"sampling":"100ms live-process segments; intentional stop/restart gaps retained in events; frozen candidate includes RSS and filesystem proof; no power-loss claim"})).map_err(error)?).map_err(error)?;
        Ok(())
    }
}

#[tokio::test]
#[ignore = "requires three dedicated prepared VMs and KLOG_VM_INVENTORY"]
async fn offline_recovery_three_cycles() -> Result<(), String> {
    run_case(false, None, Some(Scale::HundredK), Some(false)).await
}

#[tokio::test]
#[ignore = "requires three dedicated prepared VMs and KLOG_VM_INVENTORY"]
async fn install_interruption_three_cycles() -> Result<(), String> {
    run_case(false, None, Some(Scale::HundredK), Some(true)).await
}
