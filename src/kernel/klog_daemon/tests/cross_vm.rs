mod common;
#[path = "cross_vm/large_state.rs"]
mod large_state;
#[path = "cross_vm/network.rs"]
mod network;
#[path = "cross_vm/storage.rs"]
mod storage;

use common::security::{self, SignedTestRequest};
use klog::health::{KLogHealthReport, READY_PATH};
use klog::network::{KLogAppendRequest, KLogClusterStateResponse, KLogQueryRequest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep, timeout};

#[derive(Clone, Deserialize)]
struct Guest {
    node_id: u16,
    vmid: u64,
    host: String,
    data_uuid: String,
}

#[derive(Deserialize)]
struct Inventory {
    ssh_config: PathBuf,
    nodes: Vec<Guest>,
}

struct Lab {
    inventory: Inventory,
    local: PathBuf,
    remote: String,
    tunnels: BTreeMap<u16, Child>,
    controller_ports: BTreeMap<u16, (u16, u16)>,
    owned: Vec<u16>,
    network_faults: bool,
    storage_case: Option<storage::Case>,
    large_state: Option<large_state::Scale>,
    snapshot_cycles: Option<bool>,
    resource_segment: u32,
    samplers: BTreeMap<u16, tokio::sync::Mutex<Child>>,
    soak: Option<large_state::soak::Config>,
    verified_entries: Option<usize>,
    history: BTreeMap<u64, String>,
    sequence: u64,
    events: Vec<Value>,
}

fn verify_identity(before: &str, after: &str) -> Result<(), String> {
    let mut expected: Value = serde_json::from_str(before).map_err(error)?;
    let actual: Value = serde_json::from_str(after).map_err(error)?;
    if expected["initialized"].as_bool().is_none() || actual["initialized"] != true {
        return Err("invalid initialization state after restart".into());
    }
    expected["initialized"] = true.into();
    if expected != actual {
        return Err("persistent node identity changed".into());
    }
    Ok(())
}

fn error(value: impl std::fmt::Display) -> String {
    value.to_string()
}

async fn command(program: &str, args: &[String]) -> Result<String, String> {
    let output = timeout(
        Duration::from_secs(45),
        Command::new(program).args(args).kill_on_drop(true).output(),
    )
    .await
    .map_err(error)?
    .map_err(error)?;
    if !output.status.success() {
        return Err(format!(
            "{program} failed: {} {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(error)
}

impl Lab {
    async fn ssh(&self, node: u16, script: &str) -> Result<String, String> {
        command(
            "ssh",
            &[
                "-F".into(),
                self.inventory.ssh_config.to_string_lossy().into(),
                format!("klog-vm-{node}"),
                script.into(),
            ],
        )
        .await
    }

    async fn copy(&self, node: u16, path: &Path, target: &str) -> Result<(), String> {
        command(
            "scp",
            &[
                "-F".into(),
                self.inventory.ssh_config.to_string_lossy().into(),
                path.to_string_lossy().into(),
                format!("klog-vm-{node}:{target}"),
            ],
        )
        .await?;
        Ok(())
    }

    async fn tunnel(&mut self, node: u16) -> Result<(), String> {
        if let Some(mut child) = self.tunnels.remove(&node) {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.local.join(format!("controller-{node}.daemon.log")))
            .map_err(error)?;
        for _ in 0..10 {
            let ports = common::choose_unique_ports(2)?;
            if ports.iter().any(|port| (41001..=44003).contains(port)) {
                continue;
            }
            let (admin, rpc) = (ports[0], ports[1]);
            let mut child = Command::new("ssh")
                .arg("-F")
                .arg(&self.inventory.ssh_config)
                .args(["-N", "-T", "-o", "ExitOnForwardFailure=yes"])
                .args([
                    "-L",
                    &format!("127.0.0.1:{admin}:127.0.0.1:{}", 43000 + node),
                ])
                .args(["-L", &format!("127.0.0.1:{rpc}:127.0.0.1:{}", 44000 + node)])
                .arg(format!("klog-vm-{node}"))
                .stdout(Stdio::from(log.try_clone().map_err(error)?))
                .stderr(Stdio::from(log.try_clone().map_err(error)?))
                .kill_on_drop(true)
                .spawn()
                .map_err(error)?;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if child.try_wait().map_err(error)?.is_some() {
                    break;
                }
                if tokio::net::TcpStream::connect(("127.0.0.1", admin))
                    .await
                    .is_ok()
                    && tokio::net::TcpStream::connect(("127.0.0.1", rpc))
                        .await
                        .is_ok()
                {
                    security::register_forwarded_port(admin, 43000 + node);
                    security::register_forwarded_port(rpc, 44000 + node);
                    self.controller_ports.insert(node, (admin, rpc));
                    self.tunnels.insert(node, child);
                    self.events.push(json!({"phase":"controller-tunnel","node":node,"admin_port":admin,"rpc_port":rpc}));
                    return Ok(());
                }
                sleep(Duration::from_millis(50)).await;
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        Err(format!(
            "controller tunnel for VM {node} failed to listen; see controller log"
        ))
    }

    fn client(&self, node: u16) -> klog::rpc::KLogClient {
        security::rpc_client(
            &format!("127.0.0.1:{}", self.controller_ports[&node].1),
            9001,
        )
        .with_timeout(Duration::from_secs(4))
    }

    async fn state(&self, node: u16) -> Result<KLogClusterStateResponse, String> {
        reqwest::Client::new()
            .get(format!(
                "http://127.0.0.1:{}/klog/admin/cluster-state",
                self.controller_ports[&node].0
            ))
            .timeout(Duration::from_secs(2))
            .send_signed()
            .await
            .map_err(error)?
            .error_for_status()
            .map_err(error)?
            .json()
            .await
            .map_err(error)
    }

    async fn ready(&self, node: u16) -> Result<bool, String> {
        let health: KLogHealthReport = reqwest::Client::new()
            .get(format!(
                "http://127.0.0.1:{}{READY_PATH}",
                self.controller_ports[&node].0
            ))
            .timeout(Duration::from_secs(3))
            .send_signed()
            .await
            .map_err(error)?
            .json()
            .await
            .map_err(error)?;
        Ok(health.ready == Some(true))
    }

    async fn leader(&self, nodes: &[u16], voters: &[u64]) -> Result<u16, String> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut observation = String::new();
        while Instant::now() < deadline {
            let mut states = Vec::new();
            for &node in nodes {
                match self.state(node).await {
                    Ok(state) => states.push(state),
                    Err(e) => observation = e,
                }
            }
            if states.len() == nodes.len()
                && let Some(leader) = states.first().and_then(|s| s.current_leader)
                && states
                    .iter()
                    .all(|s| s.current_leader == Some(leader) && s.voters == voters)
                && states
                    .iter()
                    .any(|s| s.node_id == leader && s.server_state == "Leader")
            {
                return Ok(leader as u16);
            }
            sleep(Duration::from_millis(200)).await;
        }
        Err(format!("no consistent leader on {nodes:?}: {observation}"))
    }

    fn request(&self, seq: u64) -> KLogAppendRequest {
        KLogAppendRequest {
            message: format!(
                "{}:{seq}:{}",
                self.remote,
                "v".repeat(if self.storage_case.is_some() {
                    8192
                } else {
                    128
                })
            ),
            request_id: Some(format!("{}-{seq}", self.remote)),
            timestamp: None,
            node_id: None,
            level: None,
            source: Some("cross-vm".into()),
            attrs: None,
        }
    }

    fn record(&self, entry: Value) -> Result<(), String> {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.local.join("history.daemon.log"))
            .map_err(error)?;
        writeln!(file, "{entry}").map_err(error)?;
        file.sync_data().map_err(error)
    }

    async fn append(&mut self, node: u16, seq: u64) -> Result<u64, String> {
        let request = self.request(seq);
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(error)?
            .as_millis();
        self.record(
            json!({"event":"intent","seq":seq,"node":node,"request":request,"started_ms":started}),
        )?;
        let result = self.client(node).append_log(request.clone()).await;
        match result {
            Ok(value) => {
                self.record(json!({"event":"acknowledged","seq":seq,"id":value.id,"finished_ms":SystemTime::now().duration_since(UNIX_EPOCH).map_err(error)?.as_millis()}))?;
                if let Some(old) = self.history.insert(value.id, request.message.clone())
                    && old != request.message
                {
                    return Err("acknowledged ID mapped to different content".into());
                }
                Ok(value.id)
            }
            Err(e) => {
                self.record(json!({"event":"unconfirmed","seq":seq,"error":e.to_string(),"finished_ms":SystemTime::now().duration_since(UNIX_EPOCH).map_err(error)?.as_millis()}))?;
                Err(e.to_string())
            }
        }
    }

    async fn batch(&mut self, node: u16) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !self.ready(node).await.unwrap_or(false) {
            if Instant::now() > deadline {
                return Err(format!("node {node} did not become ready before workload"));
            }
            sleep(Duration::from_millis(200)).await;
        }
        for _ in 0..8 {
            self.sequence += 1;
            self.append(node, self.sequence).await?;
        }
        Ok(())
    }

    async fn history(&self, node: u16) -> Result<BTreeMap<u64, String>, String> {
        let mut actual = BTreeMap::new();
        let mut start = 0;
        for _ in 0..100 {
            let result = self
                .client(node)
                .query_log(KLogQueryRequest {
                    start_id: Some(start),
                    limit: Some(7),
                    ..Default::default()
                })
                .await
                .map_err(error)?;
            if result.items.is_empty() {
                return Ok(actual);
            }
            for item in result.items {
                if item.id < start || actual.insert(item.id, item.message).is_some() {
                    return Err("duplicate or unordered recovery row".into());
                }
                start = item.id.checked_add(1).ok_or("ID overflow")?;
            }
        }
        Err("unexpected history beyond bounded fixture".into())
    }

    async fn verify(&self) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            let mut valid = true;
            for node in 1..=3 {
                valid &= self
                    .history(node)
                    .await
                    .is_ok_and(|actual| actual == self.history);
                valid &= self.ready(node).await.unwrap_or(false);
            }
            if valid {
                return Ok(());
            }
            sleep(Duration::from_millis(200)).await;
        }
        Err("full history or readiness did not recover on all guests".into())
    }

    async fn prepare(&mut self) -> Result<(), String> {
        let (binary, _) = common::resolve_daemon_bin()?;
        let stripped = self.local.join("klog_daemon");
        command(
            "strip",
            &[
                "-o".into(),
                stripped.to_string_lossy().into(),
                binary.to_string_lossy().into(),
            ],
        )
        .await?;
        let checksum = command("sha256sum", &[stripped.to_string_lossy().into()]).await?;
        let digest = checksum
            .split_whitespace()
            .next()
            .ok_or("missing local binary digest")?
            .to_string();
        for guest in &self.inventory.nodes {
            let n = guest.node_id;
            let deployed = self
                .ssh(n, "sha256sum /home/bucky/klog-lab/klog_daemon")
                .await?;
            let actual = deployed.split_whitespace().next().unwrap_or("<missing>");
            self.events.push(json!({
                "phase":"binary-verification-node", "node":n,
                "expected_sha256":digest, "actual_sha256":actual
            }));
            if actual != digest {
                return Err(format!(
                    "KLOG_TEST_NOT_RUN: VM {n} binary differs from the current build (expected {digest}, actual {actual}); rebuild and rerun prepare_vm_drills.py before the workload"
                ));
            }
            let marker: Value = serde_json::from_str(&self.ssh(n, "cat /etc/klog-lab.json").await?)
                .map_err(error)?;
            if marker["vmid"] != guest.vmid || marker["data_uuid"] != guest.data_uuid {
                return Err("dedicated guest identity mismatch".into());
            }
            self.ssh(n, &format!("test \"$(findmnt -n -o UUID -T /var/lib/klog-lab)\" = '{}' && test \"$(hostname)\" = klog-lab-{n} && test \"$(id -u)\" != 0 && ! systemctl is-active --quiet klog-lab.service", guest.data_uuid)).await?;
        }
        self.events
            .push(json!({"phase":"binary-verification","sha256":digest}));
        for guest in self.inventory.nodes.clone() {
            let n = guest.node_id;
            self.ssh(n, &format!("mkdir /var/lib/klog-lab/active-run && printf '%s\\n' '{}' > /var/lib/klog-lab/active-run/owner", self.remote)).await?;
            self.owned.push(n);
            let config = self.local.join(format!("node-{n}.toml"));
            let targets = if n == 1 {
                vec![]
            } else {
                vec!["127.0.0.1:43001".to_string()]
            };
            common::write_config_file(
                &config,
                n.into(),
                41000 + n,
                42000 + n,
                43000 + n,
                44000 + n,
                &PathBuf::from(format!("{}/data", self.remote)),
                &self.remote.replace('/', "-"),
                n == 1,
                &targets,
                "voter",
                None,
            )?;
            let mut parsed: toml::Value =
                toml::from_str(&fs::read_to_string(&config).map_err(error)?).map_err(error)?;
            if let Some(scale) = self.large_state {
                large_state::configure(&mut parsed, scale);
            }
            if let Some(case) = self.storage_case {
                case.configure(&mut parsed);
            }
            parsed["security"]["private_key_file"] = format!("{}/node.pem", self.remote).into();
            fs::write(&config, toml::to_string(&parsed).map_err(error)?).map_err(error)?;
            self.ssh(
                n,
                &format!(
                    "umask 077 && mkdir -p /var/lib/klog-lab/runs && mkdir {0} && touch {0}/daemon.log",
                    self.remote
                ),
            )
            .await?;
            if self.network_faults {
                let worker =
                    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/vm_network_fault.py");
                self.copy(n, &worker, &format!("{}/vm_network_fault.py", self.remote))
                    .await?;
                let evidence = self.netem(n, "preflight", "").await?;
                self.events
                    .push(json!({"phase":"netem-preflight","node":n,"evidence":evidence}));
            }
            if self.storage_case.is_some() {
                for name in ["vm_network_fault.py", "vm_storage_fault.py"] {
                    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("tools")
                        .join(name);
                    self.copy(n, &worker, &format!("{}/{name}", self.remote))
                        .await?;
                }
                let proof = self.storage(n, "preflight", "").await.map_err(|e| {
                    format!("KLOG_TEST_NOT_RUN: isolated storage prerequisites: {e}")
                })?;
                self.events
                    .push(json!({"phase":"storage-preflight","node":n,"proof":proof}));
            }
            if self.large_state.is_some() {
                for name in [
                    "vm_network_fault.py",
                    "vm_resource_probe.py",
                    "vm_snapshot_interrupt.py",
                ] {
                    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("tools")
                        .join(name);
                    self.copy(n, &worker, &format!("{}/{name}", self.remote))
                        .await?;
                }
                let proof = self.resource_command(n, "preflight").await.map_err(|e| {
                    format!("KLOG_TEST_NOT_RUN: large-state resource admission: {e}")
                })?;
                self.events
                    .push(json!({"phase":"large-state-admission","node":n,"evidence":proof}));
            }
            self.copy(n, &config, &format!("{}/node.toml", self.remote))
                .await?;
            self.copy(
                n,
                &config.with_extension("pem"),
                &format!("{}/node.pem", self.remote),
            )
            .await?;
            let unit = self.local.join(format!("node-{n}.service"));
            fs::write(&unit, format!("[Unit]\nDescription=Klog dedicated VM drill\nAfter=network-online.target\nWants=network-online.target\nStartLimitIntervalSec=0\n[Service]\nUser=bucky\nUMask=0077\nEnvironment=KLOG_CONFIG_FILE={}/node.toml\nExecStart=/home/bucky/klog-lab/klog_daemon\nRestart=no\nTimeoutStopSec=10\nStandardOutput=append:{}/daemon.log\nStandardError=append:{}/daemon.log\n[Install]\nWantedBy=multi-user.target\n",self.remote,self.remote,self.remote)).map_err(error)?;
            self.copy(n, &unit, &format!("{}/daemon.service", self.remote))
                .await?;
            let peers = (1..=3)
                .filter(|&other| other != n)
                .map(|other| format!("klog-lab-peer-{other}.service"))
                .collect::<Vec<_>>()
                .join(" ");
            self.ssh(n,&format!("sudo -n install -m 644 {}/daemon.service /etc/systemd/system/klog-lab.service && sudo -n systemctl daemon-reload && sudo -n systemctl enable klog-lab.service && sudo -n systemctl enable --now {peers}",self.remote)).await?;
        }
        for n in 1..=3 {
            self.tunnel(n).await?;
        }
        for n in 1..=3 {
            self.ssh(n, "sudo -n systemctl start klog-lab.service")
                .await?;
            self.leader(
                &(1..=n).collect::<Vec<_>>(),
                &(1..=u64::from(n)).collect::<Vec<_>>(),
            )
            .await?;
        }
        println!("VM phase passed: bootstrap, three voters");
        self.events
            .push(json!({"phase":"bootstrap","voters":[1,2,3]}));
        Ok(())
    }

    async fn crash(&mut self, node: u16, phase: &str) -> Result<(), String> {
        let identity = self
            .ssh(node, &format!("cat {}/data/identity.json", self.remote))
            .await?;
        self.ssh(
            node,
            "sudo -n systemctl kill --kill-whom=main --signal=KILL klog-lab.service",
        )
        .await?;
        let survivors: Vec<_> = (1..=3).filter(|&n| n != node).collect();
        let leader = self.leader(&survivors, &[1, 2, 3]).await?;
        let status = self
            .ssh(
                node,
                "systemctl show klog-lab.service -p ExecMainStatus -p Result",
            )
            .await?;
        if !status.contains("ExecMainStatus=9") {
            return Err(format!("crash did not reach daemon: {status}"));
        }
        self.batch(leader).await?;
        self.ssh(node, "sudo -n systemctl start klog-lab.service")
            .await?;
        self.verify().await?;
        verify_identity(
            &identity,
            &self
                .ssh(node, &format!("cat {}/data/identity.json", self.remote))
                .await?,
        )?;
        println!("VM phase passed: {phase}, victim={node}, quorum writes=8");
        self.events.push(
            json!({"phase":phase,"victim":node,"leader":leader,"status":status,"quorum_writes":8}),
        );
        Ok(())
    }

    async fn reboot(&mut self, node: u16) -> Result<(), String> {
        let identity = self
            .ssh(node, &format!("cat {}/data/identity.json", self.remote))
            .await?;
        let boot = self
            .ssh(node, "cat /proc/sys/kernel/random/boot_id")
            .await?;
        self.ssh(
            node,
            "sudo -n systemd-run --on-active=2 --unit=klog-lab-reboot /usr/bin/systemctl reboot",
        )
        .await?;
        let deadline = Instant::now() + Duration::from_secs(40);
        while self.ssh(node, "true").await.is_ok() {
            if Instant::now() > deadline {
                return Err("guest did not go offline for reboot".into());
            }
            sleep(Duration::from_millis(300)).await;
        }
        let survivors: Vec<_> = (1..=3).filter(|&n| n != node).collect();
        let leader = self.leader(&survivors, &[1, 2, 3]).await?;
        self.batch(leader).await?;
        let deadline = Instant::now() + Duration::from_secs(120);
        let new_boot = loop {
            if let Ok(value) = self.ssh(node, "cat /proc/sys/kernel/random/boot_id").await
                && value != boot
            {
                break value;
            }
            if Instant::now() > deadline {
                return Err("guest failed to return with a new boot ID".into());
            }
            sleep(Duration::from_secs(1)).await;
        };
        self.tunnel(node).await?;
        self.verify().await?;
        verify_identity(
            &identity,
            &self
                .ssh(node, &format!("cat {}/data/identity.json", self.remote))
                .await?,
        )?;
        println!("VM phase passed: leader reboot, victim={node}, quorum writes=8");
        self.events.push(json!({"phase":"leader-vm-reboot","victim":node,"before":boot.trim(),"after":new_boot.trim(),"quorum_writes":8}));
        Ok(())
    }

    async fn partition(&mut self, node: u16) -> Result<(), String> {
        for n in 1..=3 {
            let peers: Vec<_> = (1..=3)
                .filter(|&p| p != n && (n == node || p == node))
                .collect();
            for peer in peers {
                self.ssh(n,&format!("sudo -n systemctl stop klog-lab-peer-{peer}.service && test \"$(systemctl is-active klog-lab-peer-{peer}.service)\" = inactive")).await?;
            }
        }
        let survivors: Vec<_> = (1..=3).filter(|&n| n != node).collect();
        let leader = self.leader(&survivors, &[1, 2, 3]).await?;
        if self.ready(node).await? {
            return Err("isolated minority remained ready".into());
        }
        self.sequence += 1;
        let unconfirmed = self.sequence;
        let rejected = self
            .append(node, unconfirmed)
            .await
            .err()
            .ok_or("isolated minority acknowledged a new write")?;
        if ![
            "code=Timeout",
            "code=Unavailable",
            "code=NotLeader",
            "code=LeaderUnavailable",
        ]
        .iter()
        .any(|code| rejected.contains(code))
        {
            return Err(format!("unexpected minority error: {rejected}"));
        }
        self.batch(leader).await?;
        for n in 1..=3 {
            for peer in 1..=3 {
                if peer != n {
                    self.ssh(
                        n,
                        &format!("sudo -n systemctl start klog-lab-peer-{peer}.service"),
                    )
                    .await?;
                }
            }
        }
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        self.append(leader, unconfirmed).await?;
        self.verify().await?;
        self.events.push(json!({"phase":"bidirectional-tunnel-partition","victim":node,"minority_acknowledged":false,"quorum_writes":8,"unconfirmed_retried_with_same_id":true}));
        Ok(())
    }

    async fn run(&mut self) -> Result<(), String> {
        self.prepare().await?;
        self.verify().await?;
        for n in 1..=3 {
            self.batch(n).await?;
        }
        self.verify().await?;
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let follower = if leader == 1 { 2 } else { 1 };
        self.crash(follower, "follower-process-crash").await?;
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        self.crash(leader, "leader-process-crash").await?;
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        self.reboot(leader).await?;
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        self.partition(leader).await?;
        let leader = self.leader(&[1, 2, 3], &[1, 2, 3]).await?;
        let first = self
            .history
            .iter()
            .find(|(_, v)| {
                v.ends_with(&format!(
                    ":1:{}",
                    "v".repeat(if self.storage_case.is_some() {
                        8192
                    } else {
                        128
                    })
                ))
            })
            .map(|(&id, _)| id)
            .ok_or("first acknowledged request missing")?;
        if self.append(leader, 1).await? != first {
            return Err("dedup changed across VM faults".into());
        }
        self.verify().await?;
        Ok(())
    }

    async fn cleanup(&mut self) -> Result<(), String> {
        let mut errors = Vec::new();
        if let Err(error) = self.finish_resource_monitors().await {
            errors.push(error);
        }
        for node in self.owned.clone() {
            if self.snapshot_cycles == Some(true) {
                match self.interrupt_command(node, "cleanup", 0).await {
                    Ok(proof) => self
                        .events
                        .push(json!({"phase":"interruption-cleanup","node":node,"proof":proof})),
                    Err(e) => {
                        errors.push(e);
                        continue;
                    }
                }
            }
            if self.large_state.is_some() {
                let script = format!(
                    "if test -f {0}/resources.json; then python3 -c 'import json; assert json.load(open(\"{0}/resources.json\"))[\"status\"] in [\"complete\",\"failed\"], \"resource monitor still running; retain owner\"'; fi",
                    self.remote
                );
                if let Err(e) = self.ssh(node, &script).await {
                    errors.push(e);
                    continue;
                }
            }
            let peers = (1..=3)
                .filter(|&n| n != node)
                .map(|n| format!("klog-lab-peer-{n}.service"))
                .collect::<Vec<_>>()
                .join(" ");
            if self.storage_case.is_some() {
                let script = format!(
                    "if test -f {0}/vm_storage_fault.py; then sudo -n python3 {0}/vm_storage_fault.py cleanup --run {0} --node {node} --vmid {1} --data-uuid {2}; fi",
                    self.remote,
                    self.inventory.nodes[(node - 1) as usize].vmid,
                    self.inventory.nodes[(node - 1) as usize].data_uuid
                );
                match self.ssh(node, &script).await {
                    Ok(result) => self
                        .events
                        .push(json!({"phase":"storage-cleanup","node":node,"result":result})),
                    Err(e) => {
                        errors.push(e);
                        continue;
                    }
                }
            }
            if self.network_faults {
                let script = format!(
                    "if test -f {0}/vm_network_fault.py; then sudo -n python3 {0}/vm_network_fault.py clear --run {0} --node {node} --vmid {1} --data-uuid {2}; fi",
                    self.remote,
                    self.inventory.nodes[(node - 1) as usize].vmid,
                    self.inventory.nodes[(node - 1) as usize].data_uuid
                );
                if let Err(e) = self.ssh(node, &script).await {
                    errors.push(e);
                    continue;
                }
            }
            if let Err(e) = self
                .ssh(
                    node,
                    &format!("test \"$(cat /var/lib/klog-lab/active-run/owner)\" = '{}' && sudo -n systemctl disable --now klog-lab.service {peers} && rm /var/lib/klog-lab/active-run/owner && rmdir /var/lib/klog-lab/active-run", self.remote),
                )
                .await
            {
                errors.push(e);
            }
            for (name,script) in [("node",format!("cat {}/daemon.log",self.remote)),("peers","sudo -n journalctl -u 'klog-lab-peer-*' -u klog-lab-sshd.service -n 1000 --no-pager -o short-iso".to_string())] {
                match self.ssh(node,&script).await {
                    Ok(log)=>{if let Err(e)=fs::write(self.local.join(format!("{name}-{node}.daemon.log")),log) { errors.push(e.to_string()); }}
                    Err(e)=>errors.push(e),
                }
            }
        }
        for (_, mut child) in std::mem::take(&mut self.tunnels) {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

async fn run_case(
    network_faults: bool,
    storage_case: Option<storage::Case>,
    large_state: Option<large_state::Scale>,
    snapshot_cycles: Option<bool>,
) -> Result<(), String> {
    let path = std::env::var_os("KLOG_VM_INVENTORY")
        .ok_or("KLOG_TEST_NOT_RUN: set KLOG_VM_INVENTORY to three prepared dedicated guests")?;
    let inventory: Inventory =
        serde_json::from_slice(&fs::read(path).map_err(error)?).map_err(error)?;
    if inventory.nodes.len() != 3
        || inventory
            .nodes
            .iter()
            .map(|n| n.vmid)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != 3
        || inventory
            .nodes
            .iter()
            .map(|n| &n.host)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != 3
        || inventory.nodes.iter().enumerate().any(|(i, n)| {
            n.node_id as usize != i + 1
                || n.host.parse::<std::net::IpAddr>().is_err()
                || n.data_uuid.len() != 36
                || !n
                    .data_uuid
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || b == b'-')
        })
    {
        return Err("expected ordered distinct nodes 1,2,3".into());
    }
    let local = common::unique_tmp_path("cross-vm");
    fs::create_dir_all(&local).map_err(error)?;
    let run_id = std::env::var("KLOG_VM_RUN_ID")
        .unwrap_or_else(|_| format!("{:016x}", rand::random::<u64>()));
    if ![16, 32].contains(&run_id.len()) || !run_id.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err("invalid VM run ID".into());
    }
    let remote = format!("/var/lib/klog-lab/runs/run-{run_id}");
    let mut lab = Lab {
        inventory,
        local,
        remote,
        tunnels: BTreeMap::new(),
        controller_ports: BTreeMap::new(),
        owned: Vec::new(),
        network_faults,
        storage_case,
        large_state,
        snapshot_cycles,
        resource_segment: 0,
        samplers: BTreeMap::new(),
        soak: if large_state == Some(large_state::Scale::Soak) {
            Some(large_state::soak::Config::from_env()?)
        } else {
            None
        },
        verified_entries: None,
        history: BTreeMap::new(),
        sequence: 0,
        events: Vec::new(),
    };
    let result = if let Some(interrupt) = snapshot_cycles {
        lab.run_snapshot_cycles(interrupt).await
    } else if large_state.is_some() {
        lab.run_large_state().await
    } else if let Some(case) = storage_case {
        lab.run_storage(case).await
    } else if network_faults {
        lab.run_network().await
    } else {
        lab.run().await
    };
    let cleanup = lab.cleanup().await;
    println!(
        "KLOG_VM_RESULT: {}",
        json!({"status":if result.is_ok() && cleanup.is_ok(){"passed"}else{"failed"},"remote_run":lab.remote,"acknowledged_entries_verified":lab.verified_entries.unwrap_or(lab.history.len()),"events":lab.events,"error":result.as_ref().err(),"cleanup_error":cleanup.as_ref().err(),"fault_scope":if storage_case.is_some() {"owned ext4 image and device-mapper in private guest mount namespace"} else if network_faults {"kernel netem on loopback Raft TCP forwarding segments"} else {"guest processes, guest reboot and authenticated TCP tunnels"}})
    );
    result?;
    cleanup
}

#[tokio::test]
#[ignore = "requires three dedicated prepared VMs and KLOG_VM_INVENTORY"]
async fn cross_vm_bootstrap_crash_reboot_partition_and_full_history() -> Result<(), String> {
    run_case(false, None, None, None).await
}

#[tokio::test]
#[ignore = "requires three dedicated prepared VMs and KLOG_VM_INVENTORY"]
async fn cross_vm_asymmetric_netem_and_full_history() -> Result<(), String> {
    run_case(true, None, None, None).await
}
