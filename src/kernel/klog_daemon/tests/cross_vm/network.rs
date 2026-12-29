use super::*;

fn counter(snapshot: &Value, field: &str) -> Result<u64, String> {
    if snapshot["active"] != true {
        return Err("network fault disappeared before verification".into());
    }
    snapshot["qdiscs"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|v| v["kind"] == "netem" && v["handle"] == "7a11:")
        })
        .and_then(|v| v[field].as_u64())
        .ok_or_else(|| format!("missing actual netem {field} counter"))
}

fn probes(result: &Value, expected: bool) -> Result<(), String> {
    let rows = result["probes"]
        .as_array()
        .filter(|rows| !rows.is_empty())
        .ok_or("missing TCP probes")?;
    for row in rows {
        let samples = row["samples"]
            .as_array()
            .filter(|s| !s.is_empty())
            .ok_or("empty TCP probe samples")?;
        if samples.iter().any(|sample| sample["success"] != expected) {
            return Err(format!(
                "TCP direction proof did not match expected={expected}: {row}"
            ));
        }
    }
    Ok(())
}

impl Lab {
    pub(super) async fn netem(
        &self,
        node: u16,
        action: &str,
        extra: &str,
    ) -> Result<Value, String> {
        let guest = self
            .inventory
            .nodes
            .iter()
            .find(|g| g.node_id == node)
            .ok_or("unknown VM")?;
        let result = self.ssh(node, &format!("sudo -n python3 {0}/vm_network_fault.py {action} --run {0} --node {node} --vmid {1} --data-uuid {2} {extra}", self.remote, guest.vmid, guest.data_uuid)).await?;
        serde_json::from_str(&result).map_err(error)
    }

    async fn network_batch(&mut self, nodes: &[u16]) -> Result<u16, String> {
        timeout(Duration::from_secs(60), self.network_batch_inner(nodes))
            .await
            .map_err(|_| "network workload exceeded 60 seconds".to_string())?
    }

    async fn network_batch_inner(&mut self, nodes: &[u16]) -> Result<u16, String> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut last_leader = self.leader(nodes, &[1, 2, 3]).await?;
        for _ in 0..8 {
            self.sequence += 1;
            loop {
                if self.ready(last_leader).await.unwrap_or(false) {
                    match self.append(last_leader, self.sequence).await {
                        Ok(_) => break,
                        Err(reason) => {
                            if ![
                                "code=Timeout",
                                "code=Unavailable",
                                "code=NotLeader",
                                "code=LeaderUnavailable",
                            ]
                            .iter()
                            .any(|code| reason.contains(code))
                            {
                                return Err(reason);
                            }
                        }
                    }
                }
                if Instant::now() > deadline {
                    return Err("bounded network workload did not confirm eight requests".into());
                }
                last_leader = self.leader(nodes, &[1, 2, 3]).await?;
                sleep(Duration::from_millis(100)).await;
            }
        }
        Ok(last_leader)
    }

    async fn asymmetric(&mut self) -> Result<(), String> {
        let source = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let others: Vec<_> = (1..=3).filter(|&n| n != source).collect();
        let targets = format!("--peers {} {}", others[0], others[1]);
        let baseline = self.netem(source, "probe", &targets).await?;
        probes(&baseline, true)?;
        let installed = self
            .netem(source, "apply", &format!("--profile blackhole {targets}"))
            .await?;
        let forward = self.netem(source, "probe", &targets).await?;
        probes(&forward, false)?;
        let mut reverse = Vec::new();
        for &peer in &others {
            let result = self
                .netem(peer, "probe", &format!("--peers {source}"))
                .await?;
            probes(&result, true)?;
            reverse.push(result);
        }
        let leader = self.network_batch(&others).await?;
        if leader == source {
            return Err(
                "outbound-blocked leader did not hand off to the connected majority".into(),
            );
        }
        self.verify().await?;
        let observed = self.netem(source, "status", "").await?;
        if counter(&observed, "drops")? == 0 {
            return Err("blackhole never dropped a packet".into());
        }
        let restored = self.netem(source, "clear", "").await?;
        if restored["restored"] != true || restored["uplink"] != installed["uplink"] {
            return Err("network cleanup changed the management NIC".into());
        }
        self.verify().await?;
        self.events.push(json!({"phase":"asymmetric-raft-connections", "source":source, "leader_after":leader, "baseline":baseline, "forward_blocked":forward, "reverse_preserved":reverse, "quorum_writes":8, "netem":observed, "restored":restored}));
        println!(
            "VM network phase passed: asymmetric Raft connections, source={source}, leader={leader}"
        );
        Ok(())
    }

    async fn degraded(&mut self, profile: &str) -> Result<(), String> {
        let source = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let peer = if source == 1 { 2 } else { 1 };
        let targets = format!("--peers {peer} --samples 5");
        let baseline = self.netem(source, "probe", &targets).await?;
        probes(&baseline, true)?;
        let installed = self
            .netem(
                source,
                "apply",
                &format!("--profile {profile} --peers {peer}"),
            )
            .await?;
        let samples = if profile == "loss" { 12 } else { 5 };
        let probe = self
            .netem(
                source,
                "probe",
                &format!("--peers {peer} --samples {samples}"),
            )
            .await?;
        if profile == "delay" {
            probes(&probe, true)?;
            let before = baseline["probes"][0]["median_ms"]
                .as_f64()
                .ok_or("missing baseline latency")?;
            let after = probe["probes"][0]["median_ms"]
                .as_f64()
                .ok_or("missing fault latency")?;
            if after < before + 20.0 {
                return Err(format!(
                    "configured delay was not observed: {before} -> {after} ms"
                ));
            }
        }
        let leader = self.network_batch(&[1, 2, 3]).await?;
        let observed = self.netem(source, "status", "").await?;
        if counter(&observed, "packets")? == 0
            || (profile == "loss" && counter(&observed, "drops")? == 0)
        {
            return Err("configured netem profile did not act on traffic".into());
        }
        let restored = self.netem(source, "clear", "").await?;
        if restored["restored"] != true || restored["uplink"] != installed["uplink"] {
            return Err("network cleanup changed the management NIC".into());
        }
        self.verify().await?;
        self.events.push(json!({"phase":format!("kernel-netem-{profile}"),"source":source,"peer":peer,"leader_after":leader,"quorum_writes":8,"baseline":baseline,"observed_probe":probe,"netem":observed,"restored":restored}));
        println!("VM network phase passed: kernel {profile}, source={source}, peer={peer}");
        Ok(())
    }

    async fn watchdog(&mut self) -> Result<(), String> {
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let source = if leader == 1 { 2 } else { 1 };
        let targets = format!("--peers {leader}");
        let started = Instant::now();
        let installed = self
            .netem(source, "apply", &format!("--profile blackhole {targets}"))
            .await?;
        probes(&self.netem(source, "probe", &targets).await?, false)?;
        let restored = timeout(Duration::from_secs(150), async {
            loop {
                let status = self.netem(source, "status", "").await?;
                if status["active"] == false {
                    return Ok::<Value, String>(status);
                }
                sleep(Duration::from_secs(2)).await;
            }
        })
        .await
        .map_err(|_| "fault watchdog did not restore networking".to_string())??;
        let last = &restored["last_restore"];
        if last["restored_by"] != "watchdog"
            || last["restored"] != true
            || last["before"]["state"]["run"] != self.remote
            || restored["uplink"] != installed["uplink"]
            || counter(&last["before"], "drops")? == 0
        {
            return Err("watchdog restoration has no valid fault/cleanup evidence".into());
        }
        probes(&self.netem(source, "probe", &targets).await?, true)?;
        self.verify().await?;
        self.events.push(json!({"phase":"independent-watchdog-restore","source":source,"elapsed_seconds":started.elapsed().as_secs_f64(),"restored":restored}));
        println!("VM network phase passed: independent watchdog restored the fault");
        Ok(())
    }

    async fn process_identity(&self) -> Result<Vec<String>, String> {
        let mut result = Vec::new();
        for node in 1..=3 {
            result.push(self.ssh(node, &format!("systemctl show klog-lab.service -p MainPID --value; cat /proc/sys/kernel/random/boot_id; cat {}/data/identity.json",self.remote)).await?);
        }
        Ok(result)
    }

    pub(super) async fn run_network(&mut self) -> Result<(), String> {
        self.prepare().await?;
        self.verify().await?;
        for node in 1..=3 {
            self.batch(node).await?;
        }
        self.verify().await?;
        let original = self.process_identity().await?;
        self.asymmetric().await?;
        self.degraded("delay").await?;
        self.degraded("loss").await?;
        self.watchdog().await?;
        if self.process_identity().await? != original {
            return Err(
                "network recovery restarted a process/VM or changed persistent identity".into(),
            );
        }
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let first = self
            .history
            .iter()
            .find(|(_, v)| v.ends_with(&format!(":1:{}", "v".repeat(128))))
            .map(|(&id, _)| id)
            .ok_or("missing first request")?;
        if self.append(leader, 1).await? != first {
            return Err("network faults changed the dedup result".into());
        }
        self.verify().await?;
        for node in 1..=3 {
            let clean = self.netem(node, "clear", "").await?;
            if clean["restored"] != true {
                return Err("loopback did not return to normal".into());
            }
        }
        Ok(())
    }
}
