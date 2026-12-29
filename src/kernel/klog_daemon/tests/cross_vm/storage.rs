use super::*;
use klog::health::HEALTH_PATH;

#[derive(Clone, Copy)]
pub(super) struct Case {
    fault: &'static str,
    area: &'static str,
    leader: bool,
}

impl Case {
    pub(super) fn configure(self, config: &mut toml::Value) {
        config["storage"].as_table_mut().unwrap().insert(
            "snapshots".into(),
            toml::Value::Table(toml::map::Map::from_iter([
                ("max_snapshot_bytes".into(), (16_i64 * 1024 * 1024).into()),
                ("max_temporary_bytes".into(), (64_i64 * 1024 * 1024).into()),
            ])),
        );
        let raft = config
            .as_table_mut()
            .unwrap()
            .entry("raft")
            .or_insert_with(|| toml::Value::Table(Default::default()))
            .as_table_mut()
            .unwrap();
        raft.insert(
            "snapshot_policy".into(),
            if self.area.starts_with("snapshot-") {
                "since_last:8"
            } else {
                "since_last:1000000"
            }
            .into(),
        );
        raft.insert("max_in_snapshot_log_to_keep".into(), 1.into());
        raft.insert("purge_batch_size".into(), 1.into());
    }
}

impl Lab {
    pub(super) async fn storage(
        &self,
        node: u16,
        action: &str,
        extra: &str,
    ) -> Result<Value, String> {
        let guest = &self.inventory.nodes[(node - 1) as usize];
        let result = self.ssh(node, &format!("sudo -n python3 {0}/vm_storage_fault.py {action} --run {0} --node {node} --vmid {1} --data-uuid {2} {extra}",self.remote,guest.vmid,guest.data_uuid)).await?;
        serde_json::from_str(&result).map_err(error)
    }

    pub(super) async fn health_report(&self, node: u16) -> Result<KLogHealthReport, String> {
        reqwest::Client::new()
            .get(format!(
                "http://127.0.0.1:{}{HEALTH_PATH}",
                self.controller_ports[&node].0
            ))
            .timeout(Duration::from_secs(2))
            .send_signed()
            .await
            .map_err(error)?
            .json()
            .await
            .map_err(error)
    }

    async fn prepare_volumes(&mut self, case: Case) -> Result<(), String> {
        for node in 1..=3 {
            self.ssh(node, "sudo -n systemctl stop klog-lab.service")
                .await?;
            let state = self
                .storage(node, "start", &format!("--area {}", case.area))
                .await?;
            let pid = state["pid"]
                .as_u64()
                .ok_or("missing storage namespace holder")?;
            let unit = self.local.join(format!("isolated-{node}.service"));
            fs::write(&unit,format!("[Unit]\nDescription=Klog isolated storage drill\n[Service]\nUser=root\nUMask=0077\nEnvironment=KLOG_CONFIG_FILE={0}/node.toml\nExecStart=/usr/bin/nsenter --mount=/proc/{pid}/ns/mnt /usr/bin/setpriv --reuid=bucky --regid=bucky --init-groups /home/bucky/klog-lab/klog_daemon\nRestart=no\nTimeoutStopSec=10\nStandardOutput=append:{0}/daemon.log\nStandardError=append:{0}/daemon.log\n[Install]\nWantedBy=multi-user.target\n",self.remote)).map_err(error)?;
            self.copy(node, &unit, &format!("{}/isolated.service", self.remote))
                .await?;
            self.ssh(node,&format!("sudo -n install -m 644 {0}/isolated.service /etc/systemd/system/klog-lab.service && sudo -n systemctl daemon-reload && sudo -n systemctl start klog-lab.service",self.remote)).await?;
            self.verify().await?;
            let proof=self.ssh(node,&format!("sudo -n python3 -c 'import pathlib,subprocess,json; p=subprocess.check_output([\"systemctl\",\"show\",\"klog-lab.service\",\"-p\",\"MainPID\",\"--value\"],text=True).strip(); root=pathlib.Path(\"/proc\")/p; uid=[l for l in (root/\"status\").read_text().splitlines() if l.startswith(\"Uid:\")][0].split()[2]; ns=str((root/\"ns/mnt\").readlink()); assert uid != \"0\" and ns == str(pathlib.Path(\"/proc/{pid}/ns/mnt\").readlink()); print(json.dumps({{\"pid\":p,\"uid\":uid,\"namespace\":ns}}))'",)).await?;
            self.events.push(json!({"phase":"isolated-volume","node":node,"state":state,"daemon":serde_json::from_str::<Value>(&proof).map_err(error)?}));
        }
        Ok(())
    }

    pub(super) async fn storage_partition(&self, victim: u16, stop: bool) -> Result<(), String> {
        for node in 1..=3 {
            for peer in 1..=3 {
                if node != peer && (node == victim || peer == victim) {
                    self.ssh(
                        node,
                        &format!(
                            "sudo -n systemctl {} klog-lab-peer-{peer}.service",
                            if stop { "stop" } else { "start" }
                        ),
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    async fn fingerprint(&self, node: u16) -> Result<Value, String> {
        let state = self.storage(node, "status", "").await?;
        let pid = state["state"]["pid"].as_u64().ok_or("missing namespace")?;
        let result=self.ssh(node,&format!("sudo -n nsenter --mount=/proc/{pid}/ns/mnt python3 -c 'import pathlib,hashlib,json; p=pathlib.Path(\"{0}/data\"); print(json.dumps({{\"generation\":(p/\"state_store.rocks/CURRENT_STATE\").read_text(),\"snapshots\":{{f.name:hashlib.sha256(f.read_bytes()).hexdigest() for f in (p/\"snapshots\").glob(\"snapshot_*\") if f.is_file()}}}}))'",self.remote)).await?;
        serde_json::from_str(&result).map_err(error)
    }

    pub(super) async fn run_storage(&mut self, case: Case) -> Result<(), String> {
        self.prepare().await?;
        self.verify().await?;
        for node in 1..=3 {
            self.batch(node).await?;
        }
        self.verify().await?;
        self.prepare_volumes(case).await?;
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let victim = if case.leader {
            leader
        } else if leader == 1 {
            2
        } else {
            1
        };
        let survivors: Vec<_> = (1..=3).filter(|&n| n != victim).collect();
        let identity = self
            .ssh(victim, &format!("cat {}/data/identity.json", self.remote))
            .await?;
        let snapshot_install = matches!(case.area, "snapshot-receive" | "snapshot-install");
        let before = self.health_report(victim).await?;
        if snapshot_install {
            self.storage_partition(victim, true).await?;
            let leader = self.leader(&survivors, &[1, 2, 3]).await?;
            for _ in 0..8 {
                self.batch(leader).await?;
            }
            let applied = before.last_applied.ok_or("missing victim position")?.index;
            timeout(Duration::from_secs(30), async {
                loop {
                    if self
                        .health_report(leader)
                        .await?
                        .purged
                        .is_some_and(|id| id.index > applied)
                    {
                        return Ok::<(), String>(());
                    }
                    sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .map_err(error)??;
            self.events.push(json!({"phase":"purged-beyond-isolated-follower","victim":victim,"before":applied,"leader":self.health_report(leader).await?}));
        }
        let retained = if case.area.starts_with("snapshot-") {
            Some(self.fingerprint(victim).await?)
        } else {
            None
        };
        if case.fault == "readonly" {
            self.ssh(victim, "sudo -n systemctl stop klog-lab.service")
                .await?;
        }
        let log_start: u64 = self
            .ssh(victim, &format!("stat -c %s {}/daemon.log", self.remote))
            .await?
            .trim()
            .parse()
            .map_err(error)?;
        let injection = self
            .storage(victim, "inject", &format!("--fault {}", case.fault))
            .await?;
        if case.fault == "readonly" {
            self.ssh(victim, "sudo -n systemctl start klog-lab.service")
                .await?;
        }
        println!(
            "VM storage injected: {}, {}, victim={victim}, leader={}",
            case.fault, case.area, case.leader
        );
        if snapshot_install {
            self.storage_partition(victim, false).await?;
        }
        let mut unconfirmed = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut writes = 0;
        let exit = loop {
            let status = self
                .ssh(
                    victim,
                    "systemctl show klog-lab.service -p ActiveState -p ExecMainStatus -p Result",
                )
                .await?;
            if status.contains("ActiveState=failed") || status.contains("ActiveState=inactive") {
                break status;
            }
            if Instant::now() > deadline || writes >= 512 {
                return Err(format!("storage fault did not stop daemon: {status}"));
            }
            if !snapshot_install {
                self.sequence += 1;
                let node = self
                    .state(survivors[0])
                    .await
                    .ok()
                    .and_then(|state| state.current_leader)
                    .and_then(|id| u16::try_from(id).ok())
                    .unwrap_or(leader);
                if let Err(reason) = self.append(node, self.sequence).await {
                    if ![
                        "code=Timeout",
                        "code=Unavailable",
                        "code=NotLeader",
                        "code=LeaderUnavailable",
                        "code=Internal",
                    ]
                    .iter()
                    .any(|c| reason.contains(c))
                    {
                        return Err(reason);
                    }
                    unconfirmed.push(self.sequence);
                }
                writes += 1;
            }
            sleep(Duration::from_millis(50)).await;
        };
        if !exit.contains("ExecMainStatus=1") || self.ready(victim).await.unwrap_or(false) {
            return Err(format!("storage fault did not fail closed: {exit}"));
        }
        let log = self
            .ssh(
                victim,
                &format!("tail -c +{} {}/daemon.log", log_start + 1, self.remote),
            )
            .await?;
        let cause = match case.fault {
            "readonly" => log.contains("Read-only file system"),
            "eio" => log.contains("Input/output error") || log.contains("Read-only file system"),
            _ => {
                log.contains("No space left on device")
                    || (case.area.starts_with("snapshot-")
                        && log.contains("Insufficient snapshot space"))
            }
        };
        if !cause || (case.fault != "readonly" && !log.contains("Raft Fatal")) {
            return Err("missing real storage error and expected startup/Fatal evidence".into());
        }
        if snapshot_install
            && !log.contains("install-snapshot")
            && !log.contains("Installing state snapshot")
        {
            return Err("snapshot install was not exercised".into());
        }
        let after = if retained.is_some() {
            Some(self.fingerprint(victim).await?)
        } else {
            None
        };
        if let (Some(old), Some(new)) = (&retained, &after)
            && (old["generation"] != new["generation"] || old["snapshots"] != new["snapshots"])
        {
            return Err("failed snapshot changed the published generation/archive".into());
        }
        let majority = self.leader(&survivors, &[1, 2, 3]).await?;
        for seq in unconfirmed {
            self.append(majority, seq).await?;
        }
        self.batch(majority).await?;
        self.ssh(victim, "sudo -n systemctl stop klog-lab.service")
            .await?;
        let repaired = self.storage(victim, "repair", "").await?;
        self.ssh(victim, "sudo -n systemctl start klog-lab.service")
            .await?;
        self.verify().await?;
        verify_identity(
            &identity,
            &self
                .ssh(victim, &format!("cat {}/data/identity.json", self.remote))
                .await?,
        )?;
        if snapshot_install
            && !self
                .health_report(victim)
                .await?
                .snapshot
                .is_some_and(|id| id.index > before.last_applied.unwrap().index)
        {
            return Err("recovery did not install a newer snapshot".into());
        }
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let request = self.request(1).message;
        let first = *self
            .history
            .iter()
            .find(|(_, v)| **v == request)
            .ok_or("first request missing")?
            .0;
        if self.append(leader, 1).await? != first {
            return Err("storage recovery changed dedup result".into());
        }
        self.verify().await?;
        self.events.push(json!({"phase":"storage-fault-recovery","fault":case.fault,"area":case.area,"victim":victim,"victim_was_leader":case.leader,"injection":injection,"failure_log_offset_bytes":log_start,"exit":exit,"quorum_writes_after_failure":8,"failure_stage":if case.fault=="readonly" {"startup"}else{"runtime"},"retained_before":retained,"retained_after_failure":after,"repair":repaired,"confirmed":self.history.len()}));
        println!(
            "VM storage recovered: {} {}, {} confirmed rows",
            case.fault,
            case.area,
            self.history.len()
        );
        Ok(())
    }
}

macro_rules! storage_test {
    ($name:ident, $fault:literal, $area:literal, $leader:literal) => {
        #[tokio::test]
        #[ignore = "requires three dedicated prepared VMs and isolated storage controller"]
        async fn $name() -> Result<(), String> {
            run_case(
                false,
                Some(Case {
                    fault: $fault,
                    area: $area,
                    leader: $leader,
                }),
                None,
                None,
            )
            .await
        }
    };
}
storage_test!(readonly_raft_follower, "readonly", "raft", false);
storage_test!(readonly_raft_leader, "readonly", "raft", true);
storage_test!(eio_raft_follower, "eio", "raft", false);
storage_test!(eio_raft_leader, "eio", "raft", true);
storage_test!(enospc_raft_follower, "enospc", "raft", false);
storage_test!(enospc_raft_leader, "enospc", "raft", true);
storage_test!(enospc_state_follower, "enospc", "state", false);
storage_test!(enospc_state_leader, "enospc", "state", true);
storage_test!(enospc_snapshot_build, "enospc", "snapshot-build", true);
storage_test!(enospc_snapshot_receive, "enospc", "snapshot-receive", false);
storage_test!(enospc_snapshot_install, "enospc", "snapshot-install", false);
