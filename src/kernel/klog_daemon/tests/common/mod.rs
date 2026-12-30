#![allow(dead_code)]

pub mod fault_proxy;

#[path = "../../test_support/security.rs"]
pub mod security;
pub use security::SignedTestRequest;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep};

#[derive(Debug, Clone, Deserialize)]
pub struct ClusterState {
    pub node_id: u64,
    pub membership_version: Option<u64>,
    pub server_state: String,
    pub current_leader: Option<u64>,
    pub voters: Vec<u64>,
    pub learners: Vec<u64>,
}

#[derive(Debug, Serialize)]
pub struct AppendLogBody {
    pub message: String,
    pub timestamp: Option<u64>,
    pub node_id: Option<u64>,
    pub request_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AppendLogResponse {
    pub id: u64,
}

#[derive(Debug, Deserialize)]
pub struct QueryLogEntry {
    pub id: u64,
    pub timestamp: u64,
    pub node_id: u64,
    pub message: String,
}

#[derive(Debug, Deserialize)]
pub struct QueryLogResponse {
    pub items: Vec<QueryLogEntry>,
}

#[derive(Debug, Clone, Copy)]
pub struct TestRaftTiming {
    pub election_timeout_min_ms: u64,
    pub election_timeout_max_ms: u64,
    pub heartbeat_interval_ms: u64,
    pub install_snapshot_timeout_ms: u64,
}

pub struct TestNode {
    pub node_id: u64,
    pub port: u16,
    pub inter_node_port: u16,
    pub admin_port: u16,
    pub rpc_port: u16,
    pub data_dir: PathBuf,
    pub config_path: PathBuf,
    pub child: Child,
}

impl TestNode {
    pub async fn stop(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

impl Drop for TestNode {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        unregister_admin_port(self.port);
        unregister_node_ports(self.port);
        if keep_test_data() {
            return;
        }
        let _ = std::fs::remove_file(&self.config_path);
        let _ = std::fs::remove_file(self.config_path.with_extension("pem"));
        let _ = std::fs::remove_file(self.config_path.with_extension("daemon.log"));
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

static RAFT_TO_ADMIN_PORT_MAP: OnceLock<Mutex<HashMap<u16, u16>>> = OnceLock::new();
static RAFT_TO_NODE_PORTS_MAP: OnceLock<Mutex<HashMap<u16, TestNodePorts>>> = OnceLock::new();
static RESERVED_PORTS: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
static CLUSTER_BOOTSTRAP_IDS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
static TMP_PATH_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy)]
struct TestNodePorts {
    inter_node_port: u16,
    admin_port: u16,
    rpc_port: u16,
}

fn admin_port_map() -> &'static Mutex<HashMap<u16, u16>> {
    RAFT_TO_ADMIN_PORT_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn node_ports_map() -> &'static Mutex<HashMap<u16, TestNodePorts>> {
    RAFT_TO_NODE_PORTS_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn reserved_ports() -> &'static Mutex<HashSet<u16>> {
    RESERVED_PORTS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn derive_admin_port(raft_port: u16) -> u16 {
    const OFFSET: u16 = 1_000;
    if raft_port <= u16::MAX - OFFSET {
        raft_port + OFFSET
    } else {
        raft_port - OFFSET
    }
}

fn register_admin_port(raft_port: u16, admin_port: u16) {
    if let Ok(mut m) = admin_port_map().lock() {
        m.insert(raft_port, admin_port);
    }
}

fn unregister_admin_port(raft_port: u16) {
    if let Ok(mut m) = admin_port_map().lock() {
        m.remove(&raft_port);
    }
}

pub fn resolve_admin_port(port_or_admin: u16) -> u16 {
    if let Ok(m) = admin_port_map().lock() {
        if let Some(admin_port) = m.get(&port_or_admin) {
            return *admin_port;
        }
        if m.values().any(|v| *v == port_or_admin) {
            return port_or_admin;
        }
    }
    derive_admin_port(port_or_admin)
}

fn register_node_ports(raft_port: u16, inter_node_port: u16, admin_port: u16, rpc_port: u16) {
    if let Ok(mut m) = node_ports_map().lock() {
        m.insert(
            raft_port,
            TestNodePorts {
                inter_node_port,
                admin_port,
                rpc_port,
            },
        );
    }
}

fn unregister_node_ports(raft_port: u16) {
    if let Ok(mut m) = node_ports_map().lock() {
        m.remove(&raft_port);
    }
}

fn resolve_node_ports(raft_port: u16) -> TestNodePorts {
    if let Ok(m) = node_ports_map().lock()
        && let Some(ports) = m.get(&raft_port)
    {
        return *ports;
    }

    TestNodePorts {
        inter_node_port: raft_port,
        admin_port: resolve_admin_port(raft_port),
        rpc_port: raft_port,
    }
}

fn reserve_port_pair(port: u16) -> bool {
    let admin_port = derive_admin_port(port);
    if port == admin_port {
        return false;
    }

    let Ok(mut reserved) = reserved_ports().lock() else {
        return false;
    };
    if reserved.contains(&port) || reserved.contains(&admin_port) {
        return false;
    }
    if std::net::TcpListener::bind(("127.0.0.1", port)).is_err()
        || std::net::TcpListener::bind(("127.0.0.1", admin_port)).is_err()
    {
        return false;
    }

    reserved.insert(port);
    reserved.insert(admin_port);
    true
}

fn normalize_join_targets_as_admin_endpoints(targets: &[String]) -> Vec<String> {
    targets
        .iter()
        .map(|target| {
            let trimmed = target.trim();
            if let Some((host, port_str)) = trimmed.rsplit_once(':')
                && let Ok(port) = port_str.parse::<u16>()
            {
                return format!("{}:{}", host, resolve_admin_port(port));
            }
            trimmed.to_string()
        })
        .collect()
}

pub fn unique_tmp_path(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TMP_PATH_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "buckyos_klog_daemon_it_{}_{}_{}_{}",
        std::process::id(),
        nanos,
        seq,
        tag
    ))
}

pub fn choose_free_port() -> std::io::Result<u16> {
    for _ in 0..200 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        drop(listener);

        if reserve_port_pair(port) {
            return Ok(port);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AddrNotAvailable,
        "failed to choose free port pair for raft/admin",
    ))
}

pub fn choose_unique_ports(count: usize) -> Result<Vec<u16>, String> {
    require_localhost()?;
    let mut ports = Vec::with_capacity(count);
    let mut guard = HashSet::new();
    let mut attempts = 0usize;
    while ports.len() < count && attempts < 200 {
        attempts += 1;
        let p = choose_free_port().map_err(|e| format!("choose free port failed: {}", e))?;
        let admin_port = derive_admin_port(p);
        if p == admin_port || guard.contains(&p) || guard.contains(&admin_port) {
            continue;
        }
        guard.insert(p);
        guard.insert(admin_port);
        ports.push(p);
    }
    if ports.len() != count {
        return Err(format!(
            "failed to choose {} unique ports after {} attempts; chosen={:?}",
            count, attempts, ports
        ));
    }
    Ok(ports)
}

pub fn require_localhost() -> Result<(), String> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .map(|_| ())
        .map_err(|error| format!("KLOG_TEST_NOT_RUN: loopback bind unavailable: {error}"))
}

pub fn keep_test_data() -> bool {
    std::env::var("KLOG_TEST_KEEP_DATA").is_ok_and(|value| value == "1")
}

pub fn make_targets_toml(targets: &[String]) -> String {
    let quoted = targets
        .iter()
        .map(|x| format!("\"{}\"", x))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{}]", quoted)
}

pub fn write_config_file(
    path: &PathBuf,
    node_id: u64,
    port: u16,
    inter_node_port: u16,
    admin_port: u16,
    rpc_port: u16,
    data_dir: &PathBuf,
    cluster_name: &str,
    auto_bootstrap: bool,
    join_targets: &[String],
    target_role: &str,
    raft_timing: Option<TestRaftTiming>,
) -> Result<(), String> {
    let raft_section = raft_timing
        .map(|timing| {
            format!(
                r#"
[raft]
election_timeout_min_ms = {}
election_timeout_max_ms = {}
heartbeat_interval_ms = {}
install_snapshot_timeout_ms = {}
"#,
                timing.election_timeout_min_ms,
                timing.election_timeout_max_ms,
                timing.heartbeat_interval_ms,
                timing.install_snapshot_timeout_ms
            )
        })
        .unwrap_or_default();

    let bootstrap_node_id = *CLUSTER_BOOTSTRAP_IDS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .entry(cluster_name.to_string())
        .or_insert(if auto_bootstrap { node_id } else { 1 });
    let content = format!(
        r#"
node_id = {node_id}

[network]
listen_addr = "127.0.0.1:{port}"
inter_node_listen_addr = "127.0.0.1:{inter_node_port}"
admin_listen_addr = "127.0.0.1:{admin_port}"
rpc_listen_addr = "127.0.0.1:{rpc_port}"
advertise_addr = "127.0.0.1"
advertise_port = {port}
advertise_inter_port = {inter_node_port}
advertise_admin_port = {admin_port}
rpc_advertise_port = {rpc_port}

[storage]
data_dir = "{data_dir}"
state_store_sync_write = true
{raft_section}

[cluster]
bootstrap_node_id = {bootstrap_node_id}
name = "{cluster_name}"
id = "{cluster_name}"
auto_bootstrap = {auto_bootstrap}

[join]
targets = {join_targets}
blocking = true
target_role = "{target_role}"

[join.retry]
strategy = "fixed"
initial_interval_ms = 500
max_interval_ms = 500
multiplier = 1.0
jitter_ratio = 0.0
max_attempts = 0
request_timeout_ms = 2000
shuffle_targets_each_round = false
config_change_conflict_extra_backoff_ms = 0
"#,
        node_id = node_id,
        port = port,
        inter_node_port = inter_node_port,
        admin_port = admin_port,
        rpc_port = rpc_port,
        data_dir = data_dir.display(),
        raft_section = raft_section,
        cluster_name = cluster_name,
        auto_bootstrap = auto_bootstrap,
        join_targets = make_targets_toml(join_targets),
        target_role = target_role,
    );

    let content = content
        + &security::configure(
            path,
            cluster_name,
            bootstrap_node_id,
            node_id,
            [port, inter_node_port, admin_port, rpc_port],
            32,
        )?;
    std::fs::write(path, content)
        .map_err(|e| format!("failed to write config {}: {}", path.display(), e))
}

pub fn daemon_bin_filename() -> &'static str {
    if cfg!(windows) {
        "klog_daemon.exe"
    } else {
        "klog_daemon"
    }
}

pub fn daemon_bin_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Ok(v) = std::env::var("KLOG_DAEMON_BIN") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            candidates.push(PathBuf::from(trimmed));
        }
    }

    if let Ok(v) = std::env::var("CARGO_BIN_EXE_klog_daemon") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            candidates.push(PathBuf::from(trimmed));
        }
    }

    if let Ok(current_exe) = std::env::current_exe()
        && let Some(debug_dir) = current_exe.parent().and_then(|p| p.parent())
    {
        candidates.push(debug_dir.join(daemon_bin_filename()));
    }

    if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
        let base = PathBuf::from(manifest_dir);
        candidates.push(base.join("../../target/debug").join(daemon_bin_filename()));
        candidates.push(
            base.join("../../target/release")
                .join(daemon_bin_filename()),
        );
    }

    // PATH fallback.
    candidates.push(PathBuf::from(daemon_bin_filename()));

    let mut dedup = HashSet::new();
    let mut unique = Vec::new();
    for c in candidates {
        let key = c.to_string_lossy().to_string();
        if dedup.insert(key) {
            unique.push(c);
        }
    }
    unique
}

pub fn resolve_daemon_bin() -> Result<(PathBuf, Vec<PathBuf>), String> {
    let candidates = daemon_bin_candidates();

    for c in &candidates {
        if c.components().count() > 1 || c.is_absolute() {
            if c.exists() {
                return Ok((c.clone(), candidates));
            }
            continue;
        }
    }

    if let Some(last) = candidates.last() {
        return Ok((last.clone(), candidates));
    }

    Err("no daemon binary candidates available".to_string())
}

pub async fn spawn_node(
    node_id: u64,
    port: u16,
    cluster_name: &str,
    auto_bootstrap: bool,
    join_targets: &[String],
    target_role: &str,
) -> Result<TestNode, String> {
    spawn_node_with_optional_raft_timing(
        node_id,
        port,
        cluster_name,
        auto_bootstrap,
        join_targets,
        target_role,
        (None, None),
    )
    .await
}

pub async fn spawn_node_with_raft_timing(
    node_id: u64,
    port: u16,
    cluster_name: &str,
    auto_bootstrap: bool,
    join_targets: &[String],
    target_role: &str,
    raft_timing: TestRaftTiming,
) -> Result<TestNode, String> {
    spawn_node_with_optional_raft_timing(
        node_id,
        port,
        cluster_name,
        auto_bootstrap,
        join_targets,
        target_role,
        (Some(raft_timing), None),
    )
    .await
}

pub async fn spawn_node_with_raft_proxy(
    node_id: u64,
    port: u16,
    cluster: &str,
    bootstrap: bool,
    targets: &[String],
    proxy_port: u16,
) -> Result<TestNode, String> {
    spawn_node_with_optional_raft_timing(
        node_id,
        port,
        cluster,
        bootstrap,
        targets,
        "voter",
        (None, Some(proxy_port)),
    )
    .await
}
pub async fn spawn_learner_with_raft_proxy(
    node_id: u64,
    port: u16,
    cluster: &str,
    bootstrap: bool,
    targets: &[String],
    proxy_port: u16,
) -> Result<TestNode, String> {
    spawn_node_with_optional_raft_timing(
        node_id,
        port,
        cluster,
        bootstrap,
        targets,
        "learner",
        (None, Some(proxy_port)),
    )
    .await
}

async fn spawn_node_with_optional_raft_timing(
    node_id: u64,
    port: u16,
    cluster_name: &str,
    auto_bootstrap: bool,
    join_targets: &[String],
    target_role: &str,
    options: (Option<TestRaftTiming>, Option<u16>),
) -> Result<TestNode, String> {
    let (raft_timing, advertised_raft_port) = options;
    let data_dir = unique_tmp_path(&format!("node{}_data", node_id));
    let config_path = unique_tmp_path(&format!("node{}_config.toml", node_id));
    std::fs::create_dir_all(&data_dir)
        .map_err(|e| format!("failed to create data dir {}: {}", data_dir.display(), e))?;
    let rpc_port = loop {
        let p = choose_free_port().map_err(|e| format!("choose rpc port failed: {}", e))?;
        if p != port {
            break p;
        }
    };
    let admin_port = derive_admin_port(port);
    let inter_node_port = loop {
        let p = choose_free_port().map_err(|e| format!("choose inter-node port failed: {}", e))?;
        if p != port && p != rpc_port && p != admin_port {
            break p;
        }
    };
    let normalized_join_targets = normalize_join_targets_as_admin_endpoints(join_targets);
    write_config_file(
        &config_path,
        node_id,
        port,
        inter_node_port,
        admin_port,
        rpc_port,
        &data_dir,
        cluster_name,
        auto_bootstrap,
        &normalized_join_targets,
        target_role,
        raft_timing,
    )?;

    if let Some(advertised) = advertised_raft_port {
        let content = std::fs::read_to_string(&config_path).map_err(|e| e.to_string())?;
        let content = content.replace(
            &format!("advertise_port = {port}\n"),
            &format!("advertise_port = {advertised}\n"),
        );
        std::fs::write(&config_path, content).map_err(|e| e.to_string())?;
    }

    let mut child = spawn_daemon_child(&config_path).await?;
    register_admin_port(port, admin_port);
    register_node_ports(port, inter_node_port, admin_port, rpc_port);

    if let Err(e) = wait_node_listeners_after_spawn(
        &mut child,
        node_id,
        port,
        inter_node_port,
        admin_port,
        rpc_port,
        Duration::from_secs(12),
    )
    .await
    {
        unregister_admin_port(port);
        unregister_node_ports(port);
        let _ = child.kill().await;
        let _ = child.wait().await;
        if !keep_test_data() {
            let _ = std::fs::remove_file(&config_path);
            let _ = std::fs::remove_file(config_path.with_extension("pem"));
            let _ = std::fs::remove_dir_all(&data_dir);
        }
        return Err(e);
    }

    Ok(TestNode {
        node_id,
        port,
        inter_node_port,
        admin_port,
        rpc_port,
        data_dir,
        config_path,
        child,
    })
}

pub async fn restart_node(node: &mut TestNode) -> Result<(), String> {
    restart_node_with_log_level(node, "warn").await
}

pub async fn restart_node_with_log_level(node: &mut TestNode, level: &str) -> Result<(), String> {
    node.stop().await;
    let mut child = spawn_daemon_child_with_log_level(&node.config_path, level).await?;
    register_admin_port(node.port, node.admin_port);
    if let Err(e) = wait_node_listeners_after_spawn(
        &mut child,
        node.node_id,
        node.port,
        node.inter_node_port,
        node.admin_port,
        node.rpc_port,
        Duration::from_secs(12),
    )
    .await
    {
        unregister_admin_port(node.port);
        return Err(e);
    }
    node.child = child;
    Ok(())
}

async fn spawn_daemon_child(config_path: &PathBuf) -> Result<Child, String> {
    spawn_daemon_child_with_log_level(config_path, "warn").await
}

async fn spawn_daemon_child_with_log_level(
    config_path: &PathBuf,
    level: &str,
) -> Result<Child, String> {
    let (daemon_bin, candidates) = resolve_daemon_bin()?;
    let mut cmd = Command::new(&daemon_bin);
    cmd.kill_on_drop(true);
    cmd.env("KLOG_CONFIG_FILE", config_path)
        .env("RUST_LOG", level);
    if keep_test_data() || level != "warn" {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(config_path.with_extension("daemon.log"))
            .map_err(|e| e.to_string())?;
        cmd.stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?))
            .stderr(Stdio::from(log));
    } else {
        cmd.stdout(Stdio::inherit()).stderr(Stdio::inherit());
    }

    let child = cmd.spawn().map_err(|e| {
        let candidate_strings = candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let cwd = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "<unknown>".to_string());
        format!(
            "failed to spawn klog_daemon: bin={}, cwd={}, config={}, candidates=[{}], err={}. If running outside cargo, set KLOG_DAEMON_BIN or run `cargo build -p klog_daemon` first",
            daemon_bin.display(),
            cwd,
            config_path.display(),
            candidate_strings,
            e
        )
    })?;
    if keep_test_data() {
        use std::io::Write;
        let mut events = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(config_path.with_extension("processes.jsonl"))
            .map_err(|e| e.to_string())?;
        let event = serde_json::json!({"event":"spawn", "pid":child.id(), "config":config_path,
            "binary":daemon_bin, "unix_ms": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()});
        writeln!(events, "{event}").map_err(|e| e.to_string())?;
    }
    Ok(child)
}

pub async fn wait_node_listeners_after_spawn(
    child: &mut Child,
    node_id: u64,
    port: u16,
    inter_node_port: u16,
    admin_port: u16,
    rpc_port: u16,
    timeout: Duration,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(500))
        .build()
        .map_err(|e| format!("failed to build readiness http client: {}", e))?;
    let deadline = Instant::now() + timeout;
    let mut last_err = String::new();

    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("failed to poll node process status: {}", e))?
        {
            return Err(format!(
                "node process exited before listeners available: node_id={}, port={}, status={}, last_err={}",
                node_id, port, status, last_err
            ));
        }

        let mut listening = true;
        for (target, path) in [
            (admin_port, "/klog/admin/health"),
            (inter_node_port, "/klog/data/query?limit=1"),
            (rpc_port, "/klog/data/query?limit=1"),
        ] {
            match client
                .get(format!("http://127.0.0.1:{target}{path}"))
                .send_signed()
                .await
            {
                Ok(response)
                    if response.status().is_success()
                        || response.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE => {}
                result => {
                    listening = false;
                    last_err = format!("listener {target}: {result:?}");
                    break;
                }
            }
        }
        if listening {
            return Ok(());
        }

        if Instant::now() > deadline {
            return Err(format!(
                "timeout waiting node listeners: node_id={}, port={}, last_err={}",
                node_id, port, last_err
            ));
        }

        sleep(Duration::from_millis(120)).await;
    }
}

pub async fn fetch_cluster_state(
    client: &reqwest::Client,
    port: u16,
) -> Result<ClusterState, String> {
    let admin_port = resolve_admin_port(port);
    let url = format!("http://127.0.0.1:{}/klog/admin/cluster-state", admin_port);
    let resp = client
        .get(&url)
        .send_signed()
        .await
        .map_err(|e| format!("request {} failed: {}", url, e))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_else(|_| String::new());
        return Err(format!("request {} returned {}: {}", url, status, body));
    }
    resp.json::<ClusterState>()
        .await
        .map_err(|e| format!("decode {} failed: {}", url, e))
}

pub async fn append_log(
    client: &reqwest::Client,
    port: u16,
    message: &str,
    timestamp: Option<u64>,
    node_id: Option<u64>,
) -> Result<AppendLogResponse, String> {
    append_log_with_request_id(client, port, message, timestamp, node_id, None).await
}

pub async fn append_log_with_request_id(
    client: &reqwest::Client,
    port: u16,
    message: &str,
    timestamp: Option<u64>,
    node_id: Option<u64>,
    request_id: Option<&str>,
) -> Result<AppendLogResponse, String> {
    let url = format!("http://127.0.0.1:{}/klog/data/append", port);
    let body = AppendLogBody {
        message: message.to_string(),
        timestamp,
        node_id,
        request_id: request_id.map(|v| v.to_string()),
    };

    let resp = client
        .post(&url)
        .json(&body)
        .send_signed()
        .await
        .map_err(|e| format!("request {} failed: {}", url, e))?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_else(|_| String::new());
        return Err(format!("request {} returned {}: {}", url, status, text));
    }

    resp.json::<AppendLogResponse>()
        .await
        .map_err(|e| format!("decode {} failed: {}", url, e))
}

pub async fn query_logs(
    client: &reqwest::Client,
    port: u16,
    start_id: Option<u64>,
    end_id: Option<u64>,
    limit: Option<usize>,
    desc: Option<bool>,
) -> Result<QueryLogResponse, String> {
    query_logs_with_strong_read(client, port, start_id, end_id, limit, desc, None).await
}

pub async fn query_logs_with_strong_read(
    client: &reqwest::Client,
    port: u16,
    start_id: Option<u64>,
    end_id: Option<u64>,
    limit: Option<usize>,
    desc: Option<bool>,
    strong_read: Option<bool>,
) -> Result<QueryLogResponse, String> {
    let mut url = reqwest::Url::parse(&format!("http://127.0.0.1:{}/klog/data/query", port))
        .map_err(|e| format!("invalid query url: {}", e))?;
    {
        let mut q = url.query_pairs_mut();
        if let Some(v) = start_id {
            q.append_pair("start_id", &v.to_string());
        }
        if let Some(v) = end_id {
            q.append_pair("end_id", &v.to_string());
        }
        if let Some(v) = limit {
            q.append_pair("limit", &v.to_string());
        }
        if let Some(v) = desc {
            q.append_pair("desc", if v { "true" } else { "false" });
        }
        if let Some(v) = strong_read {
            q.append_pair("strong_read", if v { "true" } else { "false" });
        }
    }

    let resp = client
        .get(url.clone())
        .send_signed()
        .await
        .map_err(|e| format!("request {} failed: {}", url, e))?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_else(|_| String::new());
        return Err(format!("request {} returned {}: {}", url, status, text));
    }

    resp.json::<QueryLogResponse>()
        .await
        .map_err(|e| format!("decode {} failed: {}", url, e))
}

pub async fn wait_single_node_leader(
    port: u16,
    node_id: u64,
    timeout: Duration,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .map_err(|e| format!("failed to build http client: {}", e))?;
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() > deadline {
            return Err(format!(
                "timeout waiting for single-node leader: node_id={}, port={}",
                node_id, port
            ));
        }

        if let Ok(state) = fetch_cluster_state(&client, port).await {
            let voters = state.voters.iter().copied().collect::<BTreeSet<_>>();
            if state.current_leader == Some(node_id) && voters == BTreeSet::from([node_id]) {
                return Ok(());
            }
        }

        sleep(Duration::from_millis(200)).await;
    }
}

pub async fn wait_cluster_voters(
    ports: &[u16],
    expect_voters: &[u64],
    timeout: Duration,
) -> Result<Vec<ClusterState>, String> {
    wait_cluster_membership(ports, expect_voters, &[], timeout).await
}

pub async fn wait_cluster_membership(
    ports: &[u16],
    expect_voters: &[u64],
    expect_learners: &[u64],
    timeout: Duration,
) -> Result<Vec<ClusterState>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .map_err(|e| format!("failed to build http client: {}", e))?;
    let expected_voters = expect_voters.iter().copied().collect::<BTreeSet<_>>();
    let expected_learners = expect_learners.iter().copied().collect::<BTreeSet<_>>();
    let deadline = Instant::now() + timeout;

    loop {
        if Instant::now() > deadline {
            return Err(format!(
                "timeout waiting cluster membership voters={:?}, learners={:?} on ports={:?}",
                expect_voters, expect_learners, ports
            ));
        }

        let mut states = Vec::with_capacity(ports.len());
        let mut all_ok = true;
        for port in ports {
            match fetch_cluster_state(&client, *port).await {
                Ok(state) => {
                    let got_voters = state.voters.iter().copied().collect::<BTreeSet<_>>();
                    let got_learners = state.learners.iter().copied().collect::<BTreeSet<_>>();
                    if got_voters != expected_voters || got_learners != expected_learners {
                        all_ok = false;
                    }
                    states.push(state);
                }
                Err(_) => {
                    all_ok = false;
                    break;
                }
            }
        }

        if all_ok && states.len() == ports.len() {
            return Ok(states);
        }

        sleep(Duration::from_millis(250)).await;
    }
}

pub async fn send_remove_learner(port: u16, node_id: u64) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(1200))
        .build()
        .map_err(|e| format!("failed to build http client: {}", e))?;
    let admin_port = resolve_admin_port(port);
    let url = format!(
        "http://127.0.0.1:{}/klog/admin/remove-learner?node_id={}",
        admin_port, node_id
    );
    let resp = client
        .post(&url)
        .send_signed()
        .await
        .map_err(|e| format!("request {} failed: {}", url, e))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_else(|_| String::new());
    if status.is_success() {
        Ok(body)
    } else {
        Err(format!("request {} returned {}: {}", url, status, body))
    }
}

pub async fn send_add_learner(
    port: u16,
    node_id: u64,
    addr: &str,
    node_port: u16,
    blocking: bool,
) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(1200))
        .build()
        .map_err(|e| format!("failed to build http client: {}", e))?;
    let admin_port = resolve_admin_port(port);
    let node_ports = resolve_node_ports(node_port);
    let url = format!(
        "http://127.0.0.1:{}/klog/admin/add-learner?node_id={}&addr={}&port={}&inter_port={}&admin_port={}&rpc_port={}&blocking={}",
        admin_port,
        node_id,
        addr,
        node_port,
        node_ports.inter_node_port,
        node_ports.admin_port,
        node_ports.rpc_port,
        if blocking { "true" } else { "false" }
    );
    let resp = client
        .post(&url)
        .send_signed()
        .await
        .map_err(|e| format!("request {} failed: {}", url, e))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_else(|_| String::new());
    if status.is_success() {
        Ok(body)
    } else {
        Err(format!("request {} returned {}: {}", url, status, body))
    }
}

pub async fn add_learner_with_retry(
    voter_ports: &[u16],
    node_id: u64,
    node_port: u16,
    timeout: Duration,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .map_err(|e| format!("failed to build http client: {}", e))?;
    let deadline = Instant::now() + timeout;
    let mut last_err = String::new();

    loop {
        if Instant::now() > deadline {
            return Err(format!(
                "timeout adding learner node_id={}, node_port={}, voter_ports={:?}, last_err={}",
                node_id, node_port, voter_ports, last_err
            ));
        }

        let mut states = Vec::with_capacity(voter_ports.len());
        let mut all_ok = true;
        for port in voter_ports {
            match fetch_cluster_state(&client, *port).await {
                Ok(state) => states.push(state),
                Err(e) => {
                    all_ok = false;
                    last_err = format!("fetch cluster state failed on port {}: {}", port, e);
                    break;
                }
            }
        }

        if all_ok && states.len() == voter_ports.len() {
            let all_have_learner = states
                .iter()
                .all(|s| s.learners.iter().any(|id| *id == node_id));
            if all_have_learner {
                return Ok(());
            }

            let mut leader_port = None;
            if let Some(leader_id) = states.iter().find_map(|s| s.current_leader)
                && let Some(idx) = states.iter().position(|s| s.node_id == leader_id)
            {
                leader_port = voter_ports.get(idx).copied();
            }

            let mut candidate_ports = Vec::new();
            if let Some(p) = leader_port {
                candidate_ports.push(p);
            }
            for p in voter_ports {
                if !candidate_ports.contains(p) {
                    candidate_ports.push(*p);
                }
            }

            let mut errs = Vec::new();
            for p in candidate_ports {
                match send_add_learner(p, node_id, "127.0.0.1", node_port, false).await {
                    Ok(_) => {
                        errs.clear();
                        break;
                    }
                    Err(e) => errs.push(format!("port={}, err={}", p, e)),
                }
            }
            if errs.is_empty() {
                last_err = format!(
                    "add-learner accepted for node_id={}, waiting membership propagation",
                    node_id
                );
            } else {
                last_err = format!(
                    "add-learner failed for node_id={}: {}",
                    node_id,
                    errs.join(" | ")
                );
            }
        }

        sleep(Duration::from_millis(250)).await;
    }
}

pub async fn remove_learners_with_retry(
    voter_ports: &[u16],
    final_voters: &[u64],
    learner_ids: &[u64],
    timeout: Duration,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .map_err(|e| format!("failed to build http client: {}", e))?;
    let final_voters_set = final_voters.iter().copied().collect::<BTreeSet<_>>();
    let expected_learners_set = learner_ids.iter().copied().collect::<BTreeSet<_>>();
    let deadline = Instant::now() + timeout;
    let mut last_err = String::new();

    loop {
        if Instant::now() > deadline {
            return Err(format!(
                "timeout removing learners with voters={:?}, ports={:?}, last_err={}",
                final_voters, voter_ports, last_err
            ));
        }

        let mut states = Vec::with_capacity(voter_ports.len());
        let mut all_state_ok = true;
        for port in voter_ports {
            match fetch_cluster_state(&client, *port).await {
                Ok(state) => states.push(state),
                Err(e) => {
                    all_state_ok = false;
                    last_err = format!("fetch cluster state failed on port {}: {}", port, e);
                    break;
                }
            }
        }

        if all_state_ok && states.len() == voter_ports.len() {
            let mut all_voters_match = true;
            let mut all_learners_empty = true;
            for state in &states {
                let voters = state.voters.iter().copied().collect::<BTreeSet<_>>();
                if voters != final_voters_set {
                    all_voters_match = false;
                }
                if !state.learners.is_empty() {
                    all_learners_empty = false;
                }
            }
            if all_voters_match && all_learners_empty {
                return Ok(());
            }

            let mut pending_learners = BTreeSet::new();
            for state in &states {
                for learner in &state.learners {
                    pending_learners.insert(*learner);
                }
            }
            if !expected_learners_set.is_empty() {
                pending_learners = pending_learners
                    .intersection(&expected_learners_set)
                    .copied()
                    .collect();
            }

            let mut leader_port = None;
            for state in &states {
                if state.current_leader == Some(state.node_id)
                    && let Some(idx) = states.iter().position(|s| s.node_id == state.node_id)
                {
                    leader_port = voter_ports.get(idx).copied();
                    break;
                }
            }
            if leader_port.is_none()
                && let Some(leader_id) = states.iter().find_map(|s| s.current_leader)
            {
                if let Some(idx) = states.iter().position(|s| s.node_id == leader_id) {
                    leader_port = voter_ports.get(idx).copied();
                }
            }

            if pending_learners.is_empty() {
                last_err = format!(
                    "learners are not empty yet but no pending learner id extracted from voter states; states={:?}",
                    states
                        .iter()
                        .map(|s| format!("node_id={}, learners={:?}", s.node_id, s.learners))
                        .collect::<Vec<_>>()
                );
            } else if let Some(port) = leader_port {
                let mut remove_errors = Vec::new();
                for learner_id in pending_learners {
                    if let Err(e) = send_remove_learner(port, learner_id).await {
                        remove_errors.push(format!("node_id={}, err={}", learner_id, e));
                    }
                }
                if remove_errors.is_empty() {
                    last_err = format!(
                        "remove-learner accepted on leader port {}; waiting learners to drain",
                        port
                    );
                } else {
                    last_err = format!(
                        "remove-learner failed on leader port {}: {}",
                        port,
                        remove_errors.join(" | ")
                    );
                }
            } else {
                last_err = format!(
                    "leader not discovered from states: {:?}",
                    states
                        .iter()
                        .map(|s| format!("node_id={}, leader={:?}", s.node_id, s.current_leader))
                        .collect::<Vec<_>>()
                );
            }
        }

        sleep(Duration::from_millis(250)).await;
    }
}

pub async fn ensure_learners_absent_for_duration(
    voter_ports: &[u16],
    absent_learner_ids: &[u64],
    duration: Duration,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .map_err(|e| format!("failed to build http client: {}", e))?;
    let absent = absent_learner_ids.iter().copied().collect::<BTreeSet<_>>();
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        for port in voter_ports {
            let state = fetch_cluster_state(&client, *port).await?;
            let got = state.learners.iter().copied().collect::<BTreeSet<_>>();
            let overlap = got.intersection(&absent).copied().collect::<Vec<_>>();
            if !overlap.is_empty() {
                return Err(format!(
                    "unexpected learner rejoin observed: port={}, overlap={:?}, learners={:?}",
                    port, overlap, state.learners
                ));
            }
        }
        sleep(Duration::from_millis(250)).await;
    }
    Ok(())
}

pub async fn spawn_three_voter_cluster(
    cluster_name: &str,
    port1: u16,
    port2: u16,
    port3: u16,
) -> Result<Vec<TestNode>, String> {
    spawn_three_voter_cluster_with_optional_raft_timing(cluster_name, port1, port2, port3, None)
        .await
}

pub async fn spawn_three_voter_cluster_with_raft_timing(
    cluster_name: &str,
    port1: u16,
    port2: u16,
    port3: u16,
    raft_timing: TestRaftTiming,
) -> Result<Vec<TestNode>, String> {
    spawn_three_voter_cluster_with_optional_raft_timing(
        cluster_name,
        port1,
        port2,
        port3,
        Some(raft_timing),
    )
    .await
}

async fn spawn_three_voter_cluster_with_optional_raft_timing(
    cluster_name: &str,
    port1: u16,
    port2: u16,
    port3: u16,
    raft_timing: Option<TestRaftTiming>,
) -> Result<Vec<TestNode>, String> {
    let join_seed = vec![format!("127.0.0.1:{}", port1)];
    let mut nodes = Vec::new();
    nodes.push(
        spawn_node_with_optional_raft_timing(
            1,
            port1,
            cluster_name,
            true,
            &[],
            "voter",
            (raft_timing, None),
        )
        .await?,
    );
    wait_single_node_leader(port1, 1, Duration::from_secs(20)).await?;

    nodes.push(
        spawn_node_with_optional_raft_timing(
            2,
            port2,
            cluster_name,
            false,
            &join_seed,
            "voter",
            (raft_timing, None),
        )
        .await?,
    );
    let _ = wait_cluster_voters(&[port1, port2], &[1, 2], Duration::from_secs(40)).await?;

    nodes.push(
        spawn_node_with_optional_raft_timing(
            3,
            port3,
            cluster_name,
            false,
            &join_seed,
            "learner",
            (raft_timing, None),
        )
        .await?,
    );
    wait_cluster_membership(
        &[port1, port2, port3],
        &[1, 2],
        &[3],
        Duration::from_secs(40),
    )
    .await?;
    let leader = wait_consistent_leader_on_ports(&[port1, port2], Duration::from_secs(40)).await?;
    let leader_admin_port = nodes
        .iter()
        .find(|node| node.node_id == leader)
        .ok_or_else(|| format!("cannot find leader node process for id={leader}"))?
        .admin_port;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|err| err.to_string())?;
    client
        .post(format!(
            "http://127.0.0.1:{leader_admin_port}/klog/admin/change-membership"
        ))
        .query(&[
            ("voters", "1,2,3".to_string()),
            (
                "expected_membership",
                fetch_cluster_state(&client, leader_admin_port)
                    .await?
                    .membership_version
                    .unwrap()
                    .to_string(),
            ),
        ])
        .send_signed()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|err| format!("could not commit three voters: {err}"))?;

    wait_cluster_voters(&[port1, port2, port3], &[1, 2, 3], Duration::from_secs(50)).await?;
    let leader =
        wait_consistent_leader_on_ports(&[port1, port2, port3], Duration::from_secs(40)).await?;
    if ![1_u64, 2_u64, 3_u64].contains(&leader) {
        return Err(format!(
            "unexpected leader id after voter cluster bootstrap: {}",
            leader
        ));
    }

    Ok(nodes)
}

pub fn rpc_port_by_node_id(nodes: &[TestNode], node_id: u64) -> Result<u16, String> {
    nodes
        .iter()
        .find(|n| n.node_id == node_id)
        .map(|n| n.rpc_port)
        .ok_or_else(|| format!("rpc port not found for node_id={}", node_id))
}

pub async fn wait_new_leader_on_ports(
    ports: &[u16],
    old_leader: u64,
    timeout: Duration,
) -> Result<u64, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .map_err(|e| format!("failed to build http client: {}", e))?;
    let deadline = Instant::now() + timeout;
    let mut last_observation = String::new();

    loop {
        if Instant::now() > deadline {
            return Err(format!(
                "timeout waiting new leader after old_leader={} on ports={:?}; last_observation={}",
                old_leader, ports, last_observation
            ));
        }

        let mut leader_by_role = None;
        let mut leaders = BTreeSet::new();
        let mut all_ok = true;
        let mut observations = Vec::new();
        for port in ports {
            match fetch_cluster_state(&client, *port).await {
                Ok(state) => {
                    observations.push(format!(
                        "port={}, node_id={}, state={}, current_leader={:?}, voters={:?}",
                        port, state.node_id, state.server_state, state.current_leader, state.voters
                    ));

                    if state.server_state == "Leader" && state.node_id != old_leader {
                        leader_by_role = Some(state.node_id);
                    }

                    if let Some(leader) = state.current_leader {
                        if leader != old_leader {
                            leaders.insert(leader);
                        } else {
                            all_ok = false;
                        }
                    } else {
                        all_ok = false;
                    }
                }
                Err(_) => {
                    observations.push(format!("port={}, state_fetch=err", port));
                    all_ok = false;
                }
            }
        }
        last_observation = observations.join(" | ");

        if let Some(leader) = leader_by_role {
            return Ok(leader);
        }

        if all_ok && leaders.len() == 1 {
            return leaders
                .iter()
                .next()
                .copied()
                .ok_or_else(|| "leader set unexpectedly empty".to_string());
        }

        sleep(Duration::from_millis(250)).await;
    }
}

pub async fn wait_consistent_leader_on_ports(
    ports: &[u16],
    timeout: Duration,
) -> Result<u64, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .map_err(|e| format!("failed to build http client: {}", e))?;
    let deadline = Instant::now() + timeout;
    let mut last_observation = String::new();

    loop {
        if Instant::now() > deadline {
            return Err(format!(
                "timeout waiting consistent leader on ports={:?}; last_observation={}",
                ports, last_observation
            ));
        }

        let mut leaders = BTreeSet::new();
        let mut all_ok = true;
        let mut observations = Vec::new();
        for port in ports {
            match fetch_cluster_state(&client, *port).await {
                Ok(state) => {
                    observations.push(format!(
                        "port={}, node_id={}, state={}, current_leader={:?}, voters={:?}",
                        port, state.node_id, state.server_state, state.current_leader, state.voters
                    ));
                    if let Some(leader) = state.current_leader {
                        leaders.insert(leader);
                    } else {
                        all_ok = false;
                    }
                }
                Err(e) => {
                    observations.push(format!("port={}, state_fetch_err={}", port, e));
                    all_ok = false;
                }
            }
        }
        last_observation = observations.join(" | ");

        if all_ok && leaders.len() == 1 {
            return leaders
                .iter()
                .next()
                .copied()
                .ok_or_else(|| "leader set unexpectedly empty".to_string());
        }

        sleep(Duration::from_millis(250)).await;
    }
}

pub fn regression_seed() -> Result<Option<u64>, String> {
    match std::env::var("KLOG_TEST_SEED") {
        Ok(value) => value
            .parse::<u64>()
            .map(Some)
            .map_err(|e| format!("Invalid KLOG_TEST_SEED: {e}")),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}
