use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_tool::runtime::node::RemoteNodeTarget;
use agent_tool::runtime::RuntimeConfig;
use async_trait::async_trait;
use base64::Engine;
use buckyos_api::{ExecutorChannel, ExecutorError, ExecutorErrorCode, ExecutorOpState, ExecutorOpStatus, AIWORKSPACE_SERVICE_NAME};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;

use crate::agent_tools::{self, MacroFailure, MacroToolsFile};
use crate::error::{OpenDanError, Result};
use crate::protocol::{is_private_runtime, RuntimeConnector, RuntimeLifecycle, RuntimeRecord, PRIVATE_RUNTIME};
use crate::state::AgentStateClient;
use crate::transfer::{copy_between, CopyRequest, CopyWatch, Endpoint, Halt, Side, TransferState};

pub const MACRO_RUNS_DIR: &str = "macro_runs";
const BRIDGE: &str = "\u{1e}aiws ";
const HEARTBEAT: Duration = Duration::from_secs(5);
const CALL_RETRY: Duration = Duration::from_secs(5 * 60);
const REACH_NEW: Duration = Duration::from_secs(60);
const CHECK_LIMIT: Duration = Duration::from_secs(10);
const REACH_STARTED: Duration = Duration::from_secs(10 * 60);
const POLL: Duration = Duration::from_secs(5);
const CANCEL_WAIT: Duration = Duration::from_secs(30);
const SAID_KEEP: usize = 24 * 1024;
const SAID_EVERY: Duration = Duration::from_secs(2);
const LOG_MAX: usize = 64 * 1024;
const OUTPUT_MAX: u64 = 1024 * 1024;
const OUTPUT_CALL_MAX: usize = 3 * 1024 * 1024;
const COPIES_DIR: &str = "transfers";
const FILE_COPY: &str = "file.copy";
const CALL_MAX: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    pub code: String,
    pub detail: String,
    pub answered: bool,
}

impl ServiceError {
    fn value(&self) -> Value {
        json!({ "code": self.code, "detail": self.detail })
    }
}

#[async_trait]
pub trait MacroService: Send + Sync {
    async fn call(&self, method: &str, params: Value) -> std::result::Result<Value, ServiceError>;

    async fn command_session(&self, agent_id: &str) -> Option<(String, String, String)> {
        let rt = buckyos_api::get_buckyos_api_runtime().ok()?;
        if rt.app_id != agent_id || !rt.zone_id.is_valid() || !matches!(rt.runtime_type, buckyos_api::BuckyOSRuntimeType::AppService) {
            return None;
        }
        let endpoint = format!("http://{}:{}", rt.get_local_gateway_host(), rt.node_gateway_port);
        Some((endpoint, rt.zone_id.to_string(), rt.get_session_token().await))
    }
}

pub struct ZoneMacroService;

#[async_trait]
impl MacroService for ZoneMacroService {
    async fn call(&self, method: &str, params: Value) -> std::result::Result<Value, ServiceError> {
        let lost = |e: String| ServiceError {
            code: "UNAVAILABLE".into(),
            detail: e,
            answered: false,
        };
        let client = buckyos_api::get_buckyos_api_runtime()
            .map_err(|e| lost(e.to_string()))?
            .get_zone_service_krpc_client_with_default_timeout(AIWORKSPACE_SERVICE_NAME, Some(60))
            .await
            .map_err(|e| lost(e.to_string()))?;
        answer(client.call(method, params).await.map_err(|e| lost(e.to_string()))?)
    }
}

pub fn answer(v: Value) -> std::result::Result<Value, ServiceError> {
    match v["error"].as_object() {
        Some(e) if v["ok"] != json!(true) => Err(ServiceError {
            code: e
                .get("sub_code")
                .and_then(Value::as_str)
                .or(e.get("code").and_then(Value::as_str))
                .unwrap_or("ERROR")
                .into(),
            detail: e.get("detail").and_then(Value::as_str).unwrap_or("").into(),
            answered: true,
        }),
        _ => Ok(v),
    }
}

pub struct MacroHost {
    agent: Arc<dyn AgentStateClient>,
    dir: PathBuf,
    tools: PathBuf,
    uses: Arc<MacroToolsFile>,
    service: Arc<dyn MacroService>,
    deno: Option<PathBuf>,
}

impl MacroHost {
    pub fn new(agent: Arc<dyn AgentStateClient>, agent_root: &Path, service: Arc<dyn MacroService>) -> Arc<Self> {
        let deno = crate::goal_check::DenoCheckRunner::discover(std::env::temp_dir()).map(|d| d.deno);
        let dir = agent_root.join("state").join(MACRO_RUNS_DIR);
        let _ = std::fs::remove_dir_all(&dir);
        Arc::new(Self { agent, dir, tools: agent_root.join(agent_tools::TOOLS_DIR), uses: Arc::new(MacroToolsFile::new(agent_root)), service, deno })
    }

    pub fn ready(&self) -> bool {
        self.deno.is_some()
    }

    pub fn start(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let text = |k: &str| {
            params[k]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .ok_or_else(|| OpenDanError::InvalidArgument(format!("param `{k}` is required")))
        };
        let (ws, run_id, claim) = (text("workspace_id")?, text("run_id")?, text("claim_token")?);
        if !run_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(OpenDanError::InvalidArgument("param `run_id` is not a run id".into()));
        }
        let deno = self.deno.clone().ok_or_else(|| OpenDanError::Bind("no Deno on this host: macros cannot run".into()))?;
        let host = self.clone();
        let id = run_id.clone();
        tokio::spawn(async move {
            if let Err(e) = host.run(&ws, &run_id, &claim, &deno).await {
                log::warn!("macro run {run_id}: {}: {}", e.code, e.detail);
            }
        });
        Ok(json!({ "accepted": true, "run_id": id }))
    }

    /// The machines a macro can use now: those a session of this Agent can, without the Agent's own container.
    pub async fn runtimes(&self) -> Result<Value> {
        let agent = self.agent.as_ref();
        let mut machines = Vec::new();
        for record in agent.runtimes().list().await? {
            if let Some(id) = machine_id(&record).map(str::to_string) {
                if device_config(&record, &id, agent.agent_did()).is_ok() {
                    machines.push(id);
                }
            }
        }
        let asked: Vec<_> = machines
            .iter()
            .map(|id| {
                let (agent, id) = (self.agent.clone(), id.clone());
                tokio::spawn(async move { checked(agent.as_ref(), &id).await })
            })
            .collect();
        let mut list = Vec::new();
        for (id, asked) in machines.iter().zip(asked) {
            if let Ok(Some(r)) = asked.await {
                list.push(json!({ "runtime_id": id, "name": machine_name(&r), "os": r.caps.platform.os, "default": r.default }));
            }
        }
        Ok(json!({ "runtimes": list }))
    }

    async fn run(&self, ws: &str, run_id: &str, claim: &str, deno: &Path) -> std::result::Result<(), ServiceError> {
        let claimed = self
            .service
            .call(
                "proc.claim",
                json!({ "workspace_id": ws, "run_id": run_id, "claim_token": claim, "executor": { "agent": self.agent.agent_id() } }),
            )
            .await?;
        let attempt = claimed["attempt"].as_u64().unwrap_or(0);
        let recalled = claimed["stage"]["cancel"] == json!(true);
        let (stop, stopped) = watch::channel(if recalled { Stop::Cancelled } else { Stop::No });
        let dir = self.dir.join(run_id).join(format!("a{attempt}"));
        let run = Arc::new(MacroRun {
            agent: self.agent.clone(),
            service: self.service.clone(),
            ws: ws.into(),
            run_id: run_id.into(),
            attempt,
            runtime: claimed["stage"]["runtime"]["runtime_id"].as_str().map(str::to_string),
            copies: self.dir.join(run_id).join(COPIES_DIR),
            tools: self.tools.clone(),
            uses: self.uses.clone(),
            served: Default::default(),
            placed: Default::default(),
            devices: Default::default(),
            asked: Default::default(),
            stop,
            stopped,
            dir,
        });
        let lease = Duration::from_millis(claimed["lease_ms"].as_u64().unwrap_or(90_000)) / 3;
        let beat = tokio::spawn(run.clone().beat(lease.min(HEARTBEAT)));
        let outcome = run.carry_out(&claimed["stage"], deno).await;
        let outcome = match (outcome, *run.stopped.borrow()) {
            (Outcome::Interrupted(_), Stop::Cancelled) | (Outcome::Failed(_), Stop::Cancelled) => Outcome::Cancelled,
            (_, Stop::Gone) => Outcome::Gone,
            (o, _) => o,
        };
        let report = match &outcome {
            Outcome::Finished => json!({ "finished": true }),
            Outcome::Failed(e) => json!({ "error": e }),
            Outcome::Cancelled => json!({ "cancelled": true }),
            Outcome::Interrupted(e) => json!({ "interrupted": true, "error": e }),
            Outcome::Gone => Value::Null,
        };
        if !report.is_null() {
            let told = run.call("proc.report", report).await;
            if let Err(e) = told {
                log::warn!("macro run {run_id}: its end was not taken: {}: {}", e.code, e.detail);
            }
        }
        beat.abort();
        let kept = matches!(outcome, Outcome::Interrupted(_) | Outcome::Gone);
        let _ = std::fs::remove_dir_all(if kept { run.dir.clone() } else { self.dir.join(run_id) });
        Ok(())
    }
}

pub async fn call(host: &Arc<MacroHost>, method: &str, params: &Value) -> Result<Value> {
    match method {
        "macro.start" => host.start(params),
        "macro.runtimes" => host.runtimes().await,
        other => Err(OpenDanError::InvalidArgument(format!("unknown method `{other}`"))),
    }
}

/// The id a machine goes by. A native Agent's own environment is a machine under the id its owner gave that computer.
fn machine_id(record: &RuntimeRecord) -> Option<&str> {
    match &record.connector {
        RuntimeConnector::Native { aliases, .. } => aliases.first().map(String::as_str),
        _ => Some(&record.runtime_id),
    }
}

/// What people call the machine: a node by its device, everything else as its record says.
fn machine_name(record: &RuntimeRecord) -> String {
    let did = match &record.connector {
        RuntimeConnector::Native { computer, .. } => computer.as_ref().map(|c| c.node_did.as_str()),
        RuntimeConnector::NodeExecutor { node_did, .. } => node_did.as_deref(),
        _ => None,
    };
    did.and_then(|d| name_lib::DID::from_str(d).ok())
        .filter(|d| matches!(d.method.as_str(), "web" | "bns"))
        .and_then(|d| d.id.split('.').next().filter(|n| !n.is_empty()).map(str::to_string))
        .unwrap_or_else(|| record.name.clone())
}

/// A machine as it is now, if it can be used.
async fn checked(agent: &dyn AgentStateClient, id: &str) -> Option<RuntimeRecord> {
    let mut record = agent.runtimes().lookup(id).await.ok()??;
    if record.checked_at_ms.is_none_or(|t| crate::now_ms().saturating_sub(t) >= crate::api::RUNTIME_RECHECK_MS) {
        record = tokio::time::timeout(CHECK_LIMIT, agent.runtimes().check(&record.runtime_id)).await.ok()?.ok()?;
    }
    record.usable().then_some(record)
}

/// How a machine is reached: always through its Node Executor and with the Agent's own profile there.
fn device_config(record: &RuntimeRecord, id: &str, agent_did: &str) -> std::result::Result<RuntimeConfig, String> {
    let denied = || format!("{} is not a machine this Agent can run macros on", record.name);
    if record.lifecycle != RuntimeLifecycle::Active || !record.enabled || is_private_runtime(id) {
        return Err(denied());
    }
    let exec = match &record.connector {
        RuntimeConnector::NodeExecutor { .. } if record.runtime_id == id => record.connector.exec(),
        RuntimeConnector::Native { aliases, computer: Some(computer) }
            if record.builtin
                && record.runtime_id == PRIVATE_RUNTIME
                && record.runtime_host == crate::runtime::native_host_id()
                && matches!(aliases.as_slice(), [alias] if alias == id)
                && !computer.endpoint.trim().is_empty()
                && name_lib::DID::from_str(&computer.node_did).is_ok()
                && computer.profile_id == buckyos_api::owner_agent_profile_id(agent_did) =>
        {
            RuntimeConnector::node(&computer.node_did, agent_did).exec()
        }
        _ => return Err(denied()),
    };
    crate::runtime::node_config_of(id, &exec).map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    No,
    Cancelled,
    Gone,
}

impl Stop {
    fn cancel(&mut self) -> bool {
        if *self != Self::No {
            return false;
        }
        *self = Self::Cancelled;
        true
    }
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Finished,
    Failed(Value),
    Cancelled,
    Interrupted(Value),
    Gone,
}

enum Ended {
    Done(Value),
    Unknown(String),
    Unverified(String),
    Stopped,
}

struct Device {
    node: RemoteNodeTarget,
    name: String,
    root: String,
    expires_at_ms: Option<u64>,
}

impl Device {
    /// A path on the machine: a relative one starts at the Agent's work root there. Which paths are open is the machine's
    /// to say.
    fn path(&self, path: &str) -> String {
        if buckyos_api::is_absolute_node_path(path) {
            return path.into();
        }
        let parts: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
        crate::runtime::target_join(&self.root, &parts)
    }

    fn described(&self) -> Value {
        let described = self.node.described();
        let home = described.info.home.as_deref().and_then(|h| h.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()).filter(|n| !n.is_empty());
        let account = home.map(str::to_string).or_else(|| described.target.uid.map(|u| u.to_string()));
        json!({ "name": self.name, "store_id": self.node.store_id(), "os": self.node.os(), "account": account })
    }
}

struct MacroRun {
    agent: Arc<dyn AgentStateClient>,
    service: Arc<dyn MacroService>,
    ws: String,
    run_id: String,
    attempt: u64,
    runtime: Option<String>,
    devices: tokio::sync::Mutex<HashMap<String, Arc<Device>>>,
    asked: Mutex<HashMap<String, u64>>,
    stop: watch::Sender<Stop>,
    stopped: watch::Receiver<Stop>,
    dir: PathBuf,
    copies: PathBuf,
    tools: PathBuf,
    uses: Arc<MacroToolsFile>,
    /// The Agent's own tools that answered this run.
    served: Mutex<BTreeSet<String>>,
    /// The Agent's own tools this run found or brought to a machine, with the words that start them there.
    placed: tokio::sync::Mutex<HashMap<(String, String), Option<Vec<String>>>>,
}

fn failure(code: &str, detail: impl Into<String>) -> Value {
    json!({ "code": "DEPENDENCY_UNAVAILABLE", "sub_code": code, "detail": detail.into() })
}

fn thrown(code: &str, detail: impl Into<String>) -> Value {
    json!({ "error": { "code": code, "detail": detail.into() } })
}

// The final heartbeat may see cancellation before the periodic one. Notify the
// entire run and still settle the already recorded step before reporting.
fn before_dispatch(stop: &watch::Sender<Stop>, heartbeat: std::result::Result<Value, ServiceError>) -> Option<Ended> {
    if matches!(&heartbeat, Ok(v) if v["cancel"] == true) {
        stop.send_if_modified(Stop::cancel);
    }
    match *stop.borrow() {
        Stop::Gone => Some(Ended::Stopped),
        Stop::Cancelled => Some(Ended::Done(thrown("RUN_CANCELLED", "the job was cancelled before dispatch"))),
        Stop::No if heartbeat.is_err() => Some(Ended::Done(thrown("COMMAND_DENIED", "the workspace could not confirm this job"))),
        Stop::No => None,
    }
}

impl MacroRun {
    async fn call(&self, method: &str, mut params: Value) -> std::result::Result<Value, ServiceError> {
        params["workspace_id"] = json!(self.ws);
        params["run_id"] = json!(self.run_id);
        params["attempt"] = json!(self.attempt);
        let until = Instant::now() + CALL_RETRY;
        let mut wait = Duration::from_millis(500);
        loop {
            match self.service.call(method, params.clone()).await {
                Err(e) if !e.answered && Instant::now() < until && *self.stopped.borrow() != Stop::Gone => {
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(Duration::from_secs(10));
                }
                Err(e) => {
                    if e.code == "RUN_REVOKED" {
                        let _ = self.stop.send(Stop::Gone);
                    }
                    return Err(e);
                }
                ok => return ok,
            }
        }
    }

    async fn beat(self: Arc<Self>, every: Duration) {
        loop {
            tokio::time::sleep(every).await;
            let p = json!({ "workspace_id": self.ws, "run_id": self.run_id, "attempt": self.attempt });
            match self.service.call("proc.heartbeat", p).await {
                Ok(v) if v["cancel"] == json!(true) => {
                    self.stop.send_if_modified(Stop::cancel);
                }
                Err(e) if e.answered && e.code == "RUN_REVOKED" => {
                    let _ = self.stop.send(Stop::Gone);
                    return;
                }
                _ => {}
            }
        }
    }

    async fn halted(&self) -> Stop {
        let mut rx = self.stopped.clone();
        let stop = rx.wait_for(|s| *s != Stop::No).await.map(|s| *s);
        stop.unwrap_or(Stop::Gone)
    }

    async fn carry_out(self: &Arc<Self>, stage: &Value, deno: &Path) -> Outcome {
        for step in stage["steps"].as_array().into_iter().flatten() {
            if let Err(o) = self.settle(step, None).await {
                return o;
            }
        }
        if *self.stopped.borrow() == Stop::Cancelled {
            return Outcome::Cancelled;
        }
        let files = match self.call("proc.files", json!({})).await {
            Ok(v) => v,
            Err(e) => return Outcome::Failed(e.value()),
        };
        let source = stage["source"].as_str().unwrap_or("");
        if let Err(e) = write_stage(&self.dir, &files["files"], source) {
            return Outcome::Failed(failure("AGENT_UNAVAILABLE", format!("the run directory could not be written: {e}")));
        }
        let limit = Duration::from_secs(stage["budget"]["program_timeout_secs"].as_u64().unwrap_or(120));
        let log = match self.program(deno, limit).await {
            Ok(log) => log,
            Err(o) => return o,
        };
        if *self.stopped.borrow() == Stop::Cancelled {
            return Outcome::Cancelled;
        }
        let results: Value = std::fs::read(self.dir.join("output/.aiws/results.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Value::Null);
        if let Some(thrown) = results["error"].as_str() {
            for tool in std::mem::take(&mut *self.served.lock().unwrap()) {
                self.uses.note(&tool, true, false, Some(self.failure(None, "macro", thrown.into())));
            }
        }
        let mut out = Map::new();
        collect(&self.dir, &self.dir.join("output"), &mut out);
        let done = json!({ "source": source, "results": results, "log": log, "files": out });
        if done.to_string().len() > CALL_MAX {
            return Outcome::Failed(json!({ "code": "LIMIT_EXCEEDED", "detail": format!("the macro's results and files are over {} MiB", CALL_MAX / 1024 / 1024) }));
        }
        match self.call("proc.program", done).await {
            Ok(_) => Outcome::Finished,
            Err(e) => Outcome::Failed(e.value()),
        }
    }

    async fn program(self: &Arc<Self>, deno: &Path, limit: Duration) -> std::result::Result<String, Outcome> {
        let broken = |e: String| Outcome::Failed(failure("AGENT_UNAVAILABLE", format!("the macro did not start: {e}")));
        // Not `std::fs::canonicalize`: on Windows Deno does not match a grant on `\\?\C:\…` with the path `C:\…`.
        let root = dunce::canonicalize(&self.dir).map_err(|e| broken(e.to_string()))?;
        let mut cmd = tokio::process::Command::new(deno);
        cmd.env_clear().env("NO_COLOR", "1").env("DENO_NO_UPDATE_CHECK", "1").env("DENO_DIR", root.join(".deno"));
        if let Some(v) = std::env::var_os("SYSTEMROOT") {
            cmd.env("SYSTEMROOT", v);
        }
        cmd.args(["run", "--no-prompt", "--quiet", "--no-remote", "--no-npm", "--no-config"])
            .arg(format!("--allow-read={}", root.display()))
            .arg(format!("--allow-write={}", root.join("output").display()))
            .args(["lib/run.js", "--bridge"])
            .current_dir(&root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| broken(e.to_string()))?;
        let stdin = Arc::new(tokio::sync::Mutex::new(child.stdin.take()));
        let mut lines = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        let mut stderr = child.stderr.take().expect("piped stderr");
        let errors = tokio::spawn(async move {
            let mut kept = Vec::new();
            let mut chunk = [0u8; 8192];
            while let Ok(n) = stderr.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                let room = LOG_MAX.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
            String::from_utf8_lossy(&kept).into_owned()
        });
        let (tx, mut asked) = tokio::sync::mpsc::unbounded_channel::<Outcome>();
        let at_work = Arc::new(Mutex::new((0usize, Duration::ZERO, Instant::now())));
        let started = Instant::now();
        let mut log = String::new();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let ended = loop {
            tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(l)) => match l.strip_prefix(BRIDGE).and_then(|m| serde_json::from_str::<Value>(m).ok()) {
                        Some(m) => {
                            let (run, stdin, tx, at_work) = (self.clone(), stdin.clone(), tx.clone(), at_work.clone());
                            let op = m["op"].as_str().unwrap_or("").to_string();
                            let asked = matches!(op.as_str(), "buckyos.command" | "exec").then(|| run.asked_step(&op, &m["req"]));
                            let stepping = asked.is_some();
                            tokio::spawn(async move {
                                if stepping {
                                    let mut w = at_work.lock().unwrap();
                                    if w.0 == 0 {
                                        w.2 = Instant::now();
                                    }
                                    w.0 += 1;
                                }
                                let body = match asked {
                                    Some(Ok(p)) => run.step(p).await,
                                    Some(Err(why)) => Ok(json!({ "error": why, "code": "COMMAND_REFUSED" })),
                                    None => Ok(run.tool(&op, &m["req"]).await),
                                };
                                if stepping {
                                    let mut w = at_work.lock().unwrap();
                                    w.0 -= 1;
                                    if w.0 == 0 {
                                        let took = w.2.elapsed();
                                        w.1 += took;
                                    }
                                }
                                match body {
                                    Ok(body) => {
                                        let line = format!("{}\n", json!({ "id": m["id"], "body": body }));
                                        if let Some(s) = stdin.lock().await.as_mut() {
                                            let _ = s.write_all(line.as_bytes()).await;
                                        }
                                    }
                                    Err(o) => {
                                        let _ = tx.send(o);
                                    }
                                }
                            });
                        }
                        None if log.len() < LOG_MAX => {
                            log.push_str(&l);
                            log.push('\n');
                        }
                        None => {}
                    },
                    _ => break None,
                },
                Some(o) = asked.recv() => break Some(o),
                _ = tick.tick() => {
                    let w = at_work.lock().unwrap();
                    let waited = w.1 + if w.0 > 0 { w.2.elapsed() } else { Duration::ZERO };
                    if started.elapsed().saturating_sub(waited) > limit {
                        break Some(Outcome::Failed(json!({ "code": "INVALID_OPERATION", "sub_code": "PROGRAM_FAILED", "detail": format!("the macro itself took more than {} s", limit.as_secs()) })));
                    }
                    if *self.stopped.borrow() == Stop::Gone {
                        break Some(Outcome::Gone);
                    }
                    if *self.stopped.borrow() == Stop::Cancelled && w.0 == 0 {
                        break Some(Outcome::Cancelled);
                    }
                }
            }
        };
        if let Some(o) = ended {
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Err(o);
        }
        stdin.lock().await.take();
        let _ = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
        let _ = child.start_kill();
        let errors = tokio::time::timeout(Duration::from_secs(2), errors).await.ok().and_then(|r| r.ok()).unwrap_or_default();
        Ok([log.trim_end(), errors.trim_end()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n"))
    }

    async fn tool(&self, op: &str, req: &Value) -> Value {
        if op != "sql" {
            return json!({ "error": format!("{op} is not available to a macro with delegated commands"), "code": "NOT_AVAILABLE" });
        }
        match self
            .call("proc.tool", json!({ "name": "sql", "args": { "query": req["query"], "params": req["params"] } }))
            .await
        {
            Ok(r) if r["status"] == json!("ok") => r["sql"].clone(),
            Ok(r) => json!({ "error": r["text"], "code": r["code"] }),
            Err(e) => json!({ "error": e.detail, "code": e.code }),
        }
    }

    /// What the macro asked for as a step of the run, before anything is opened: the same call of a later attempt is the
    /// same step.
    fn asked_step(&self, op: &str, req: &Value) -> std::result::Result<Value, String> {
        let name = req["name"].as_str().unwrap_or("");
        let machine = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string).or_else(|| self.runtime.clone()).ok_or_else(|| format!("{name} needs a machine: this run has no default one"));
        let mut p = json!({ "name": name });
        if op == "exec" {
            p["runtime_id"] = json!(machine(&req["runtime"])?);
            p["request"] = json!({ "argv": req["argv"], "cwd": req["cwd"], "env": req["env"], "timeout_ms": req["timeout_ms"] });
            p["request"].as_object_mut().unwrap().retain(|_, v| !v.is_null());
        } else if name == FILE_COPY {
            let args = &req["args"];
            let end = |k: &str| match args[k]["path"].as_str().filter(|s| !s.is_empty()) {
                Some(path) => Ok(json!({ "runtime": machine(&args[k]["runtime"])?, "path": path })),
                None => Err(format!("{FILE_COPY} needs {k}: {{ runtime, path }}")),
            };
            p["request"] = json!({ "from": end("from")?, "to": end("to")? });
            if !args["sha256"].is_null() {
                let hash = args["sha256"].as_str().map(str::to_ascii_lowercase).filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()));
                p["request"]["sha256"] = json!(hash.ok_or_else(|| format!("{FILE_COPY}: sha256 is 64 hexadecimal digits"))?);
            }
            p["runtime_id"] = p["request"]["to"]["runtime"].clone();
        } else {
            p["request"] = req["args"].clone();
        }
        let key = format!("{} {} {}", p["runtime_id"], p["name"], p["request"]);
        let mut asked = self.asked.lock().unwrap();
        let n = asked.entry(key).or_insert(0);
        p["nth"] = json!(*n);
        *n += 1;
        Ok(p)
    }

    async fn step(&self, mut p: Value) -> std::result::Result<Value, Outcome> {
        if *self.stopped.borrow() != Stop::No {
            return Ok(json!({"error":"command dispatch stopped","code":"RUN_HALTED"}));
        }
        let mut machines = Vec::new();
        if let Some(id) = p["runtime_id"].as_str() {
            machines.push(id.to_string());
            machines.extend(p["request"]["from"]["runtime"].as_str().map(str::to_string));
        }
        let mut refused = None;
        let mut replay = self.attempt > 1 && !machines.is_empty();
        let mut begun = loop {
            p["phase"] = json!(if replay { "replay" } else { "begin" });
            if !replay && !machines.is_empty() {
                p["device"] = json!({ "name": machines[0] });
                for (i, id) in machines.iter().enumerate() {
                    match self.reach(id, REACH_NEW).await {
                        Ok(d) if i == 0 => p["device"] = d.described(),
                        Ok(d) => p["device"]["source_name"] = json!(d.name),
                        Err(Reached::Stopped) => return Err(self.stop_outcome()),
                        Err(Reached::Lost(why)) => refused = Some(("TARGET_OFFLINE", why)),
                        Err(Reached::Refused(why)) => refused = Some(("TARGET_REFUSED", why)),
                    }
                }
            }
            match self.call("proc.step", p.clone()).await {
                Ok(v) if replay && v["state"] == "absent" => replay = false,
                Ok(v) if !replay || matches!(v["state"].as_str(), Some("done" | "unknown")) => break v,
                Ok(_) => return Err(Outcome::Interrupted(unknown("the workspace could not confirm the prior step"))),
                Err(e) if e.code == "RUN_CANCELLED" => {
                    self.stop.send_if_modified(Stop::cancel);
                    return Err(Outcome::Cancelled);
                }
                Err(e) if e.answered => return Ok(json!({ "error": e.detail, "code": e.code })),
                Err(e) => {
                    return Err(Outcome::Interrupted(
                        json!({ "code": "INTERRUPTED", "detail": format!("the workspace could not be reached: {}", e.detail) }),
                    ))
                }
            };
        };
        begun["action"] = p["name"].clone();
        begun["target"] = p["runtime_id"].clone();
        begun["device"] = p["device"].clone();
        let result = match begun["state"].as_str() {
            Some("done") => begun["result"].clone(),
            Some("unknown") => return Err(Outcome::Interrupted(unknown("the device no longer knows an operation of this run"))),
            _ => self.settle(&begun, refused).await?,
        };
        if let Some(e) = result["error"].as_object() {
            return Ok(json!({ "error": e.get("detail"), "code": e.get("code") }));
        }
        Ok(result)
    }

    fn stop_outcome(&self) -> Outcome {
        if *self.stopped.borrow() == Stop::Gone {
            Outcome::Gone
        } else {
            Outcome::Cancelled
        }
    }

    async fn settle(&self, step: &Value, refused: Option<(&str, String)>) -> std::result::Result<Value, Outcome> {
        let started = Instant::now();
        let action = step["action"].as_str().unwrap_or("");
        let ended = if action == FILE_COPY {
            match refused {
                Some((code, why)) => Ended::Done(thrown(code, why)),
                None => self.transfer(step).await,
            }
        } else if !action.contains('.') {
            receipt(match refused {
                Some((code, why)) => Ended::Done(thrown(code, why)),
                None => self.exec(step).await,
            })
        } else {
            let agent = self.agent.agent_id();
            let Some((endpoint, zone, token)) = self.service.command_session(agent).await.filter(|(_, _, t)| !t.is_empty()) else {
                return Err(Outcome::Failed(failure("INVALID_SESSION", "a delegated Agent session is required")));
            };
            let request = json!({ "op": "execute", "name": action, "args": step["request"], "operation_id": step["op_id"], "identity": self.agent.agent_did(),
                                  "agent_id": agent, "zone": zone, "endpoint": endpoint, "token": token });
            match buckyos_api::aiws_command::invoke(request).await {
                Ok(v) => Ended::Done(json!({"result":v})),
                Err(e) => Ended::Done(provider_failure(&e)),
            }
        };
        let (state, mut result) = match ended {
            Ended::Done(r) => ("done", r),
            Ended::Unknown(why) => ("unknown", thrown("OUTCOME_UNKNOWN", why)),
            Ended::Unverified(why) => return Err(Outcome::Interrupted(failure("STEP_UNVERIFIED", why))),
            Ended::Stopped => return Err(self.stop_outcome()),
        };
        result["duration_ms"] = json!(started.elapsed().as_millis());
        match self
            .call("proc.step", json!({ "phase": "end", "key": step["key"], "state": state, "result": result }))
            .await
        {
            Ok(v) if state == "done" => {
                self.note(step, &v["result"]["result"]);
                Ok(v["result"].clone())
            }
            Ok(v) => Err(Outcome::Interrupted(unknown(v["result"]["error"]["detail"].as_str().unwrap_or("")))),
            Err(e) if e.answered => Err(Outcome::Failed(e.value())),
            Err(e) => Err(Outcome::Interrupted(
                json!({ "code": "INTERRUPTED", "detail": format!("the workspace could not be reached: {}", e.detail) }),
            )),
        }
    }

    fn failure(&self, machine: Option<&str>, failed: &str, said: String) -> MacroFailure {
        MacroFailure { at_ms: crate::now_ms(), workspace_id: self.ws.clone(), run_id: self.run_id.clone(), machine: machine.map(str::to_string), failed: failed.into(), said }
    }

    /// Keeps what became of a command the Agent has a part in, as the workspace answered it: without what it took out.
    fn note(&self, step: &Value, ended: &Value) {
        let Some(program) = step["request"]["command"][0].as_str() else { return };
        let own = agent_tools::interpreter(&self.tools, program, false, None).is_some();
        let failed = match ended["state"].as_str() {
            Some("exited") => ended["exit_code"] != json!(0),
            Some("start_failed" | "timed_out") => true,
            _ => return,
        };
        if !own && ended["state"] != "start_failed" {
            return;
        }
        let text = |v: &Value| v.as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        let failure = failed.then(|| {
            let said = [text(&ended["error"]["detail"]), text(&ended["stderr"]).or_else(|| text(&ended["stdout"]))];
            let said = said.into_iter().flatten().collect::<Vec<_>>().join("\n");
            self.failure(step["device"]["name"].as_str(), "command", if said.is_empty() { format!("exit code {}", ended["exit_code"]) } else { said })
        });
        if own && !failed {
            self.served.lock().unwrap().insert(program.into());
        } else {
            self.served.lock().unwrap().remove(program);
        }
        self.uses.note(program, own, true, failure);
    }

    async fn device(&self, id: &str) -> std::result::Result<Arc<Device>, Reached> {
        let mut devices = self.devices.lock().await;
        if let Some(d) = devices.get(id).filter(|d| d.expires_at_ms.is_none_or(|t| t > crate::now_ms() + 30_000)) {
            return Ok(d.clone());
        }
        let agent = self.agent.as_ref();
        let record = match crate::runtime::usable_runtime(agent, id).await {
            Ok(record) => record,
            Err(e) => {
                let away = agent.runtimes().lookup(id).await.ok().flatten().is_some_and(|r| r.enabled && r.lifecycle == RuntimeLifecycle::Active);
                return Err(if away { Reached::Lost(e.to_string()) } else { Reached::Refused(e.to_string()) });
            }
        };
        let config = device_config(&record, id, agent.agent_did()).map_err(Reached::Refused)?;
        let target = crate::runtime::open_node_target_of(id, &config, &self.dir.join("ops")).await.map_err(|e| Reached::Lost(e.to_string()))?;
        let expires_at_ms = target.expires_at_ms();
        let node = target.into_inner().in_run(&self.run_id);
        let root = crate::runtime::node_base(&node, id).map_err(|e| Reached::Refused(e.to_string()))?;
        let d = Arc::new(Device { node, name: machine_name(&record), root, expires_at_ms });
        devices.insert(id.to_string(), d.clone());
        Ok(d)
    }

    async fn forget(&self, id: &str) {
        self.devices.lock().await.remove(id);
    }

    /// Opens a machine for something new, waiting for one that is away. One taken from the Agent is not used again.
    async fn reach(&self, id: &str, patience: Duration) -> std::result::Result<Arc<Device>, Reached> {
        if !self.agent.runtimes().lookup(id).await.ok().flatten().is_some_and(|r| r.enabled && r.lifecycle == RuntimeLifecycle::Active) {
            self.forget(id).await;
        }
        let until = Instant::now() + patience;
        let mut wait = Duration::from_secs(1);
        loop {
            let opened = tokio::select! {
                biased;
                _ = self.halted() => return Err(Reached::Stopped),
                opened = self.device(id) => opened,
            };
            let e = match opened {
                Err(Reached::Lost(e)) => e,
                other => return other,
            };
            if Instant::now() + wait > until {
                return Err(Reached::Lost(e));
            }
            tokio::select! {
                _ = tokio::time::sleep(wait) => wait = (wait * 2).min(Duration::from_secs(10)),
                _ = self.halted() => return Err(Reached::Stopped),
            }
        }
    }

    /// One program on a machine: submitted once, then only asked about under its operation id.
    async fn exec(&self, step: &Value) -> Ended {
        let id = step["target"].as_str().unwrap_or("");
        let op_id = step["op_id"].as_str().unwrap_or("");
        let store = step["device"]["store_id"].as_str().unwrap_or("");
        let request = &step["request"];
        let timeout_ms = request["timeout_ms"].as_u64().unwrap_or(60_000);
        let words: Vec<String> = request["command"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let Some((program, args)) = words.split_first() else {
            return Ended::Done(thrown("COMMAND_REFUSED", "the command has no program"));
        };
        let mut status = None;
        let mut started = program.clone();
        if step["state"] == "new" {
            let d = match self.reach(id, REACH_NEW).await {
                Ok(d) => d,
                Err(Reached::Stopped) => return self.unsent(),
                Err(Reached::Lost(e)) => return Ended::Done(thrown("TARGET_OFFLINE", e)),
                Err(Reached::Refused(e)) => return Ended::Done(thrown("TARGET_REFUSED", e)),
            };
            let env: BTreeMap<String, String> = match request.get("env").map(|v| serde_json::from_value(v.clone())).transpose() {
                Ok(env) => env.unwrap_or_default(),
                Err(_) => return Ended::Done(thrown("COMMAND_REFUSED", "env is an object of texts")),
            };
            let cwd = d.path(request["cwd"].as_str().unwrap_or(""));
            let own = match self.own_tool(id, &d, program).await {
                Ok(own) => own,
                Err(ended) => return ended,
            };
            if let Some(own) = &own {
                started = format!("{program} (the Agent's own, run by {})", own[0]);
            }
            let words: Vec<String> = own.unwrap_or_else(|| vec![program.clone()]).into_iter().chain(args.iter().cloned()).collect();
            if let Some(ended) = before_dispatch(&self.stop, self.call("proc.heartbeat", json!({})).await) {
                return ended;
            }
            match d.node.submit_program(op_id, &words[0], &words[1..], &cwd, &env, timeout_ms, OUTPUT_MAX, Duration::ZERO).await {
                Ok(s) => status = Some(s),
                Err(e) if e.effect_unknown => self.forget(id).await,
                Err(e) => {
                    return match e.code {
                        ExecutorErrorCode::StoreMismatch | ExecutorErrorCode::ResultExpired => Ended::Unknown(e.message),
                        ExecutorErrorCode::Busy => Ended::Done(thrown("TARGET_BUSY", format!("{} is busy: {}", d.name, e.message))),
                        ExecutorErrorCode::Unavailable => Ended::Done(thrown("TARGET_OFFLINE", format!("{}: {}", d.name, e.message))),
                        ExecutorErrorCode::ProtocolError => Ended::Done(thrown(
                            "TARGET_OUTDATED",
                            format!("{}: BuckyOS on this machine is too old to start commands for macros; update it", d.name),
                        )),
                        _ => Ended::Done(thrown("TARGET_REFUSED", format!("{} refused the command: {}", d.name, e.message))),
                    }
                }
            }
        }
        let begun = Instant::now();
        let mut lost_since: Option<Instant> = None;
        let mut said = Said::default();
        loop {
            if let Some(s) = status.as_ref().filter(|s| s.state.is_terminal()) {
                return self.outcome_of(id, store, s, &started).await;
            }
            if *self.stopped.borrow() != Stop::No {
                return self.abandon(id, store, op_id, &started).await;
            }
            let asked = match self.device(id).await {
                Ok(d) if d.node.store_id() != store => return Ended::Unknown("operation ledger changed during execution".into()),
                Ok(d) => tokio::select! {
                    r = said.follow(&d.node, op_id) => r,
                    _ = self.halted() => continue,
                },
                Err(e) => Err(ExecutorError::new(ExecutorErrorCode::Unavailable, e.to_string())),
            };
            match asked {
                Ok(s) => {
                    lost_since = None;
                    status = Some(s);
                    said.tell(self, &step["key"]).await;
                }
                Err(e)
                    if matches!(
                        e.code,
                        ExecutorErrorCode::NotFound | ExecutorErrorCode::ResultExpired | ExecutorErrorCode::StoreMismatch
                    ) =>
                {
                    return Ended::Unknown(e.message)
                }
                Err(e) => {
                    self.forget(id).await;
                    let since = *lost_since.get_or_insert_with(Instant::now);
                    if since.elapsed() > REACH_STARTED && begun.elapsed() > Duration::from_millis(timeout_ms) {
                        return Ended::Unverified(format!("the device cannot be asked how the command ended: {}", e.message));
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(POLL) => {}
                        _ = self.halted() => {}
                    }
                }
            }
        }
    }

    /// A command that is a tool of the Agent's own, as in a session of it: brought to the machine and started from there.
    /// `None`: a program of the machine.
    async fn own_tool(&self, id: &str, d: &Device, name: &str) -> std::result::Result<Option<Vec<String>>, Ended> {
        let mut placed = self.placed.lock().await;
        let key = (id.to_string(), name.to_string());
        if let Some(words) = placed.get(&key) {
            return Ok(words.clone());
        }
        let root = d.node.described().info.buckyos_root.as_deref();
        let mut words = agent_tools::interpreter(&self.tools, name, d.node.os() == "windows", root);
        if let Some(words) = &mut words {
            let dir = crate::runtime::target_join(&d.root, &[".opendan", self.agent.agent_id(), agent_tools::TOOLS_DIR]);
            if let Err(e) = agent_tools::place(&self.tools, name, id, &d.node, &dir, &self.copies, &self.run_id).await {
                let why = format!("{}: the Agent's own {name} could not be brought there: {}", d.name, e.error);
                if agent_tools::turned_away(e.code) {
                    return Err(Ended::Done(thrown("TARGET_REFUSED", why)));
                }
                self.forget(id).await;
                return Err(Ended::Done(thrown("TARGET_OFFLINE", why)));
            }
            log::info!("macro run {}: {name} on {} is the Agent's own, started with {}", self.run_id, d.name, words[0]);
            words.push(crate::runtime::target_join(&dir, &[name]));
        }
        placed.insert(key, words.clone());
        Ok(words)
    }

    fn unsent(&self) -> Ended {
        match *self.stopped.borrow() {
            Stop::Gone => Ended::Stopped,
            _ => Ended::Done(thrown("RUN_CANCELLED", "the command had not started")),
        }
    }

    async fn abandon(&self, id: &str, store: &str, op_id: &str, program: &str) -> Ended {
        if *self.stopped.borrow() == Stop::Gone {
            let v = self.service.call("proc.get", json!({ "workspace_id": self.ws, "run_id": self.run_id })).await;
            if !v.is_ok_and(|v| v["state"] == json!("cancelled")) {
                return Ended::Stopped;
            }
        }
        let until = Instant::now() + CANCEL_WAIT;
        loop {
            let asked = match self.device(id).await {
                Ok(d) if d.node.store_id() != store => return Ended::Unknown("operation ledger changed before cancellation".into()),
                Ok(d) => match d.node.cancel_operation(op_id).await {
                    Ok(s) if s.state.is_terminal() => Ok(s),
                    Ok(_) => d.node.operation(op_id, POLL).await,
                    Err(e) => Err(e),
                },
                Err(e) => Err(ExecutorError::new(ExecutorErrorCode::Unavailable, e.to_string())),
            };
            match asked {
                Ok(s) if s.state.is_terminal() => return self.outcome_of(id, store, &s, program).await,
                Err(e) if e.code == ExecutorErrorCode::NotFound => return Ended::Unknown(e.message),
                _ if Instant::now() > until => return Ended::Stopped,
                Err(_) => {
                    self.forget(id).await;
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                Ok(_) => {}
            }
        }
    }

    async fn not_started(&self, id: &str, program: &str, said: &str) -> String {
        let name = self.device(id).await.map(|d| d.name.clone()).unwrap_or_else(|_| id.to_string());
        format!("{program} did not start on {name}: {}", if said.is_empty() { "no reason was given" } else { said })
    }

    async fn outcome_of(&self, id: &str, store: &str, s: &ExecutorOpStatus, program: &str) -> Ended {
        let r = s.result.as_ref();
        let said = r.and_then(|r| r.error.as_ref()).map(|e| e.message.clone()).unwrap_or_default();
        if s.state == ExecutorOpState::Unknown || s.expired {
            return Ended::Unknown(if said.is_empty() {
                "the device does not know how the command ended".into()
            } else {
                said
            });
        }
        let mut texts = Vec::new();
        for (channel, kept) in [
            (ExecutorChannel::Stdout, r.and_then(|r| r.stdout.clone())),
            (ExecutorChannel::Stderr, r.and_then(|r| r.stderr.clone())),
        ] {
            let truncated = kept.as_ref().is_some_and(|k| k.truncated);
            let Some(kept) = kept.filter(|k| k.retained_bytes > 0) else {
                texts.push((String::new(), truncated));
                continue;
            };
            let mut bytes = Err(String::new());
            for _ in 0..6 {
                bytes = match self.device(id).await {
                    Ok(d) if d.node.store_id() != store => return Ended::Unknown("operation ledger changed while reading output".into()),
                    Ok(d) => d
                        .node
                        .operation_output(&s.op_id, channel, kept.retained_bytes as usize)
                        .await
                        .map_err(|e| e.message),
                    Err(e) => Err(e.to_string()),
                };
                if bytes.is_ok() {
                    break;
                }
                self.forget(id).await;
                tokio::time::sleep(POLL).await;
            }
            match bytes {
                Ok(b) if b.len() as u64 != kept.retained_bytes => return Ended::Unverified("incomplete device output".into()),
                Ok(b) => texts.push(fitting(String::from_utf8_lossy(&b).into_owned(), truncated)),
                Err(e) => return Ended::Unverified(format!("the command ended, but its output could not be read: {e}")),
            }
        }
        let (stderr, stderr_cut) = texts.pop().unwrap_or_default();
        let (stdout, stdout_cut) = texts.pop().unwrap_or_default();
        let took = r
            .map(|r| r.finished_at_ms.saturating_sub(s.started_at_ms.unwrap_or(s.accepted_at_ms)))
            .unwrap_or(0);
        let mut v = json!({ "exit_code": r.and_then(|r| r.exit_code), "signal": r.and_then(|r| r.signal), "stdout": stdout, "stderr": stderr,
                            "stdout_truncated": stdout_cut, "stderr_truncated": stderr_cut, "duration_ms": took });
        v["state"] = json!(match s.state {
            ExecutorOpState::TimedOut => "timed_out",
            ExecutorOpState::Cancelled => "cancelled",
            _ if v["exit_code"].is_null() && v["signal"].is_null() => "start_failed",
            _ => "exited",
        });
        let error = match s.state {
            ExecutorOpState::TimedOut => Some((
                "COMMAND_TIMED_OUT",
                if said.is_empty() {
                    format!("the command was stopped after {took} ms")
                } else {
                    said
                },
            )),
            ExecutorOpState::Cancelled if *self.stopped.borrow() != Stop::No => Some(("RUN_CANCELLED", "the command was cancelled".to_string())),
            ExecutorOpState::Cancelled => Some((
                "COMMAND_INTERRUPTED",
                if said.is_empty() {
                    "the device stopped the command".to_string()
                } else {
                    said
                },
            )),
            _ if v["state"] == "start_failed" => Some(("COMMAND_FAILED", self.not_started(id, program, &said).await)),
            _ => None,
        };
        if let Some((code, detail)) = error {
            v["error"] = json!({ "code": code, "detail": detail });
        }
        Ended::Done(v)
    }

    /// The Agent's own copy between two of its machines. What arrived is always checked by its digest, so a copy that lost a
    /// connection is taken up again and never in doubt.
    async fn transfer(&self, step: &Value) -> Ended {
        let request = &step["request"];
        let end = |k: &str| Endpoint { runtime: request[k]["runtime"].as_str().unwrap_or("").into(), path: request[k]["path"].as_str().unwrap_or("").into() };
        let copy = CopyRequest { from: end("from"), to: end("to"), replace: true, call_id: step["op_id"].as_str().map(str::to_string) };
        if let Some(ended) = before_dispatch(&self.stop, self.call("proc.heartbeat", json!({})).await) {
            return ended;
        }
        let progress = CopyProgress { run: self, key: &step["key"] };
        let mut lost: Option<(Instant, u64)> = None;
        loop {
            let mut sides = Vec::new();
            let mut names = Vec::new();
            for ep in [&copy.from, &copy.to] {
                match self.reach(&ep.runtime, REACH_NEW).await {
                    Ok(d) if ep.path.split(['/', '\\']).any(|p| p == "..") => {
                        return Ended::Done(thrown("FILE_FAILED", format!("{}: the path {} contains ..", d.name, ep.path)))
                    }
                    Ok(d) => {
                        names.push(d.name.clone());
                        sides.push(Side::on_node(&ep.runtime, &ep.path, d.path(&ep.path), Box::new(d.node.clone())))
                    }
                    Err(Reached::Stopped) => return self.unsent(),
                    Err(Reached::Lost(e)) => return Ended::Unverified(format!("reconnect to resume the file copy: {e}")),
                    Err(Reached::Refused(e)) => return Ended::Done(thrown("TARGET_REFUSED", e)),
                }
            }
            let (dst, src) = (sides.pop().unwrap(), sides.pop().unwrap());
            let between = names.join(" → ");
            let (code, why, arrived) = match copy_between(&self.copies, &self.run_id, src, dst, &copy, request["sha256"].as_str(), Some(&progress)).await {
                Ok(r) if r.state == TransferState::Committed => {
                    let hash = r.hash.as_deref().map(|h| h.trim_start_matches("sha256:"));
                    return Ended::Done(json!({ "result": { "state": "completed", "sha256": hash, "size": r.size, "bytes_copied": r.bytes_done } }));
                }
                Ok(r) => (r.code, r.error.unwrap_or_default(), r.bytes_done),
                Err(e) => (e.code, e.error.to_string(), 0),
            };
            if *self.stopped.borrow() != Stop::No {
                return self.unsent();
            }
            let reason = match code {
                Some(ExecutorErrorCode::Unavailable | ExecutorErrorCode::AuthExpired | ExecutorErrorCode::Busy) => {
                    let (since, before) = *lost.get_or_insert((Instant::now(), arrived));
                    if arrived > before {
                        lost = Some((Instant::now(), arrived));
                    } else if since.elapsed() >= REACH_NEW {
                        return Ended::Unverified(why);
                    }
                    self.forget(&copy.from.runtime).await;
                    self.forget(&copy.to.runtime).await;
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                        _ = self.halted() => return self.unsent(),
                    }
                    continue;
                }
                Some(ExecutorErrorCode::Forbidden | ExecutorErrorCode::Capability | ExecutorErrorCode::Disabled) => "TARGET_REFUSED",
                Some(ExecutorErrorCode::NotFound) => "FILE_NOT_FOUND",
                _ => "FILE_FAILED",
            };
            return Ended::Done(thrown(reason, format!("{between}: {why}")));
        }
    }
}

/// Puts what a copy has moved into the run's record, and stops it with the run.
/// What a command prints while it is at work: the end of each stream, told to the service for whoever follows the run.
/// The command's own outcome is read in full when it ends; this is only to look at meanwhile.
#[derive(Default)]
struct Said {
    /// stdout, stderr: how far each was read, and the end of it.
    streams: [(u64, Vec<u8>); 2],
    fresh: bool,
    told: Option<Instant>,
    /// The service does not take it: nothing more is read for it.
    deaf: bool,
}

impl Said {
    /// How the operation stands. Waits for what it says next: on stderr, where a tool says what it is doing; stdout is
    /// looked at after it.
    async fn follow(&mut self, node: &RemoteNodeTarget, op_id: &str) -> std::result::Result<ExecutorOpStatus, ExecutorError> {
        if self.deaf {
            return node.operation(op_id, POLL).await;
        }
        let mut got = false;
        let mut read = |kept: &mut (u64, Vec<u8>), data: Vec<u8>| {
            got |= !data.is_empty();
            kept.0 += data.len() as u64;
            kept.1.extend_from_slice(&data);
            let over = kept.1.len().saturating_sub(SAID_KEEP);
            let cut = (over..kept.1.len()).find(|&i| over == 0 || kept.1[i] & 0xC0 != 0x80).unwrap_or(over);
            kept.1.drain(..cut);
        };
        let (status, data) = node.operation_output_from(op_id, ExecutorChannel::Stderr, self.streams[1].0, POLL).await?;
        read(&mut self.streams[1], data);
        let (status, data) = match node.operation_output_from(op_id, ExecutorChannel::Stdout, self.streams[0].0, Duration::ZERO).await {
            Ok(more) => more,
            Err(_) => (status, Vec::new()),
        };
        read(&mut self.streams[0], data);
        if got {
            self.fresh = true;
            if !status.state.is_terminal() {
                // much said at once is read in a few larger pieces
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
        Ok(status)
    }

    async fn tell(&mut self, run: &MacroRun, key: &Value) {
        if !self.fresh || self.deaf || self.told.is_some_and(|at| at.elapsed() < SAID_EVERY) {
            return;
        }
        let text = |i: usize| String::from_utf8_lossy(&self.streams[i].1).into_owned();
        let p = json!({ "workspace_id": run.ws, "run_id": run.run_id, "attempt": run.attempt, "phase": "progress", "key": key, "stdout": text(0), "stderr": text(1) });
        // once: the next piece says the same and more
        if let Err(e) = run.service.call("proc.step", p).await {
            self.deaf = e.answered && e.code != "RUN_CANCELLED";
        }
        self.fresh = false;
        self.told = Some(Instant::now());
    }
}

struct CopyProgress<'a> {
    run: &'a MacroRun,
    key: &'a Value,
}

#[async_trait]
impl CopyWatch for CopyProgress<'_> {
    async fn moved(&self, done: u64, size: u64) -> std::result::Result<(), Halt> {
        let halted = |why: &str| match *self.run.stopped.borrow() {
            Stop::No => None,
            stop => Some(Halt { why: why.into(), discard: stop == Stop::Cancelled }),
        };
        if let Some(halt) = halted("the run was stopped") {
            return Err(halt);
        }
        match self.run.call("proc.step", json!({ "phase": "progress", "key": self.key, "size": size, "bytes_copied": done })).await {
            Err(e) if e.answered => {
                if e.code == "RUN_CANCELLED" {
                    self.run.stop.send_if_modified(Stop::cancel);
                }
                Err(halted(&e.detail).unwrap_or(Halt { why: e.detail, discard: true }))
            }
            _ => Ok(()),
        }
    }
}

/// What the macro gets of a program, started or not.
fn receipt(outcome: Ended) -> Ended {
    let Ended::Done(mut r) = outcome else { return outcome };
    if r["state"].is_null() {
        let state = match r["error"]["code"].as_str() {
            Some("TARGET_REFUSED" | "TARGET_BUSY" | "COMMAND_REFUSED") => "refused",
            _ => "not_dispatched",
        };
        r = json!({ "state": state, "duration_ms": 0, "exit_code": null, "signal": null, "stdout": "", "stderr": "",
                    "stdout_truncated": false, "stderr_truncated": false, "error": r["error"] });
    }
    Ended::Done(json!({ "result": r }))
}

/// Output that the workspace still takes in one call after its control characters are escaped.
fn fitting(mut text: String, mut truncated: bool) -> (String, bool) {
    while serde_json::to_string(&text).map_or(0, |t| t.len()) > OUTPUT_CALL_MAX {
        text.truncate(text.floor_char_boundary(text.len() / 2));
        truncated = true;
    }
    (text, truncated)
}

enum Reached {
    /// Away for now.
    Lost(String),
    /// Not this Agent's to use.
    Refused(String),
    Stopped,
}

impl std::fmt::Display for Reached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lost(why) | Self::Refused(why) => f.write_str(why),
            Self::Stopped => f.write_str("the run was stopped"),
        }
    }
}

fn unknown(detail: impl Into<String>) -> Value {
    failure("OUTCOME_UNKNOWN", detail)
}

fn provider_failure(e: &Value) -> Value {
    thrown(e["code"].as_str().unwrap_or("COMMAND_FAILED"), e["message"].as_str().unwrap_or("command failed"))
}

fn write_stage(dir: &Path, files: &Value, source: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir.join("program"))?;
    std::fs::create_dir_all(dir.join("output"))?;
    for (name, f) in files.as_object().into_iter().flatten() {
        let rel = Path::new(name);
        if rel.is_absolute() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("bad file name {name}")));
        }
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match (f["text"].as_str(), f["base64"].as_str()) {
            (Some(t), _) => std::fs::write(path, t)?,
            (_, Some(b)) => std::fs::write(
                path,
                base64::engine::general_purpose::STANDARD
                    .decode(b)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?,
            )?,
            _ => {}
        }
    }
    std::fs::write(dir.join("program/main.js"), source)
}

fn collect(base: &Path, dir: &Path, out: &mut Map<String, Value>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let name = path.strip_prefix(base).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        if name.starts_with("output/.aiws") {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => collect(base, &path, out),
            Ok(t) if t.is_file() => {
                if let Ok(bytes) = std::fs::read(&path) {
                    let v = match String::from_utf8(bytes) {
                        Ok(text) if !text.contains('\0') => json!(text),
                        Ok(text) => json!({ "base64": base64::engine::general_purpose::STANDARD.encode(text) }),
                        Err(e) => json!({ "base64": base64::engine::general_purpose::STANDARD.encode(e.into_bytes()) }),
                    };
                    out.insert(name, v);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{builtin_runtimes, PrivateRuntimeInfo};

    #[test]
    fn a_refused_program_has_a_state_and_no_exit_code() {
        let Ended::Done(v) = receipt(Ended::Done(thrown("TARGET_REFUSED", "exec is not granted"))) else { panic!() };
        assert_eq!((v["result"]["state"].as_str(), v["result"]["error"]["detail"].as_str(), v["result"]["exit_code"].is_null()), (Some("refused"), Some("exec is not granted"), true));
        let Ended::Done(v) = receipt(Ended::Done(json!({ "state": "exited", "exit_code": 3 }))) else { panic!() };
        assert_eq!(v, json!({ "result": { "state": "exited", "exit_code": 3 } }));
        assert!(matches!(receipt(Ended::Unknown("lost".into())), Ended::Unknown(_)));
    }

    #[test]
    fn output_full_of_control_characters_is_cut_to_what_a_call_takes() {
        assert_eq!(fitting("plain\n".into(), false), ("plain\n".into(), false));
        let (text, cut) = fitting("\u{1}".repeat(OUTPUT_MAX as usize), false);
        assert!(cut && !text.is_empty() && serde_json::to_string(&text).unwrap().len() <= OUTPUT_CALL_MAX);
    }

    #[tokio::test]
    async fn a_native_owner_alias_uses_the_node_executor_and_only_the_agents_own_profile() {
        let temp = tempfile::tempdir().unwrap();
        let did = "did:web:agent.example.com";
        let node = "did:web:ood.example.com";
        let state = crate::FsAgentStateClient::open(temp.path(), did, None, None).unwrap();
        let mut settings = buckyos_api::AgentSettings::default();
        settings.runtimes.insert("host".into(), buckyos_api::AgentRuntimeSettings {
            enabled: true,
            target: buckyos_api::AgentRuntimeTarget::Node { node_id: "ood".into(), node_did: node.into() },
        });
        let mut private = PrivateRuntimeInfo {
            native_service: true,
            native_node_did: Some(node.into()),
            computer_endpoint: Some("local.sock".into()),
            ..Default::default()
        };
        let builtins = builtin_runtimes(&settings, did, &private);
        state.runtimes().ensure_builtin(&builtins, "test").await.unwrap();
        let host = state.runtimes().lookup("host").await.unwrap().unwrap();
        assert!(host.is_private());
        let config = device_config(&host, "host", did).unwrap();
        assert_eq!(config.kind(), "remote_node");
        let target = config.remote_node.unwrap();
        assert_eq!(target.node_did.as_deref(), Some(node));
        assert_eq!(target.profile_id, Some(buckyos_api::owner_agent_profile_id(did)));
        assert!(target.executor_id.is_none());
        assert_eq!(machine_id(&host), Some("host"));
        for id in ["private", "container", "elsewhere"] {
            assert!(device_config(&host, id, did).is_err());
        }
        assert!(device_config(&host, "host", "did:web:other.example.com").is_err());
        let mut ambiguous = host.clone();
        if let RuntimeConnector::Native { aliases, .. } = &mut ambiguous.connector {
            aliases.push("other".into());
        }
        for invalid in [
            ambiguous,
            RuntimeRecord { builtin: false, ..host.clone() },
            RuntimeRecord { enabled: false, ..host.clone() },
            RuntimeRecord { runtime_host: "another".into(), ..host.clone() },
            RuntimeRecord { lifecycle: RuntimeLifecycle::Retired, ..host },
        ] {
            assert!(device_config(&invalid, "host", did).is_err());
        }
        for (enabled, endpoint) in [(false, Some("local.sock")), (true, None)] {
            settings.runtimes.get_mut("host").unwrap().enabled = enabled;
            private.computer_endpoint = endpoint.map(str::to_owned);
            let builtins = builtin_runtimes(&settings, did, &private);
            state.runtimes().ensure_builtin(&builtins, "test").await.unwrap();
            let host = state.runtimes().lookup("host").await.unwrap().unwrap();
            assert!(device_config(&host, "host", did).is_err());
        }
        settings.runtimes.get_mut("host").unwrap().enabled = true;
        private.native_node_did = None;
        let builtins = builtin_runtimes(&settings, did, &private);
        state.runtimes().ensure_builtin(&builtins, "test").await.unwrap();
        let separate = state.runtimes().lookup("host").await.unwrap().unwrap();
        assert_eq!(device_config(&separate, "host", did).unwrap().remote_node, Some(target));
    }

    /// A service with one run to give away; it keeps what the host tells it.
    struct OneRun(Mutex<Vec<(String, Value)>>);

    #[async_trait]
    impl MacroService for OneRun {
        async fn call(&self, method: &str, params: Value) -> std::result::Result<Value, ServiceError> {
            self.0.lock().unwrap().push((method.into(), params));
            Ok(match method {
                "proc.claim" => json!({ "attempt": 1, "stage": { "source": "export default async () => Deno.writeTextFileSync(new URL('../output/said.txt', import.meta.url), 'done')" } }),
                "proc.files" => json!({ "files": {
                    "lib/run.js": { "text": include_str!("../../aiworkspace/aiws/run.js") },
                    "lib/aiws.js": { "text": include_str!("../../aiworkspace/aiws/aiws.js") },
                } }),
                _ => json!({}),
            })
        }
    }

    #[tokio::test]
    async fn a_macro_reads_its_files_and_writes_its_output() {
        let temp = tempfile::tempdir().unwrap();
        let state = crate::FsAgentStateClient::open(temp.path(), "did:web:agent.example.com", None, None).unwrap();
        let service = Arc::new(OneRun(Default::default()));
        let host = MacroHost::new(Arc::new(state), temp.path(), service.clone());
        let Some(deno) = host.deno.clone() else {
            eprintln!("skipped: no Deno on this host");
            return;
        };
        host.run("ws", "run_1", "claim", &deno).await.unwrap();
        let told = service.0.lock().unwrap();
        let of = |m: &str| told.iter().find(|(name, _)| name == m).map(|(_, p)| p.clone()).unwrap_or_else(|| panic!("no {m}: {told:?}"));
        let program = of("proc.program");
        assert_eq!(program["files"], json!({ "output/said.txt": "done" }), "{program}");
        assert!(program["results"].is_object(), "{program}");
        assert_eq!(of("proc.report")["finished"], json!(true));
    }

    #[test]
    fn cancellation_on_the_first_dispatch_heartbeat_stops_the_run_and_settles_the_step() {
        let (stop, stopped) = watch::channel(Stop::No);
        let Some(Ended::Done(result)) = before_dispatch(&stop, Ok(json!({ "cancel": true }))) else {
            panic!("an unsent step must have a known outcome");
        };
        assert_eq!(result["error"]["code"], "RUN_CANCELLED");
        assert_eq!(*stopped.borrow(), Stop::Cancelled);
        assert!(matches!(before_dispatch(&stop, Ok(json!({}))), Some(Ended::Done(_))));
    }

    #[test]
    fn dispatch_heartbeat_cannot_revive_a_replaced_attempt() {
        let (stop, stopped) = watch::channel(Stop::No);
        assert!(before_dispatch(&stop, Ok(json!({}))).is_none());
        stop.send(Stop::Gone).unwrap();
        assert!(matches!(before_dispatch(&stop, Ok(json!({ "cancel": true }))), Some(Ended::Stopped)));
        assert_eq!(*stopped.borrow(), Stop::Gone);
    }
}
