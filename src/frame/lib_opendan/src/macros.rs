use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_tool::runtime::files::{FileStat, PathType, RuntimeFiles, WholeWriteMode, WriteChunk};
use agent_tool::runtime::node::RemoteNodeTarget;
use agent_tool::runtime::RuntimeConfig;
use async_trait::async_trait;
use base64::Engine;
use buckyos_api::{ExecutorChannel, ExecutorError, ExecutorErrorCode, ExecutorOp, ExecutorOpState, ExecutorOpStatus, AIWORKSPACE_SERVICE_NAME};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;

use crate::error::{OpenDanError, Result};
use crate::protocol::{is_private_runtime, RuntimeConnector, RuntimeLifecycle, RuntimeRecord, PRIVATE_RUNTIME};
use crate::state::AgentStateClient;

pub const MACRO_RUNS_DIR: &str = "macro_runs";
const BRIDGE: &str = "\u{1e}aiws ";
const HEARTBEAT: Duration = Duration::from_secs(5);
const CALL_RETRY: Duration = Duration::from_secs(5 * 60);
const REACH_NEW: Duration = Duration::from_secs(60);
const PROFILE_SYNC: Duration = Duration::from_secs(12);
const REACH_STARTED: Duration = Duration::from_secs(10 * 60);
const BUSY_WAIT: Duration = Duration::from_secs(30 * 60);
const POLL: Duration = Duration::from_secs(5);
const CANCEL_WAIT: Duration = Duration::from_secs(30);
const LOG_MAX: usize = 64 * 1024;
const COPY_MAX: u64 = 256 * 1024 * 1024;
const GIT_BUNDLE_MAX: u64 = 1024 * 1024 * 1024;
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
    service: Arc<dyn MacroService>,
    deno: Option<PathBuf>,
}

impl MacroHost {
    pub fn new(agent: Arc<dyn AgentStateClient>, agent_root: &Path, service: Arc<dyn MacroService>) -> Arc<Self> {
        let deno = crate::goal_check::DenoCheckRunner::discover(std::env::temp_dir()).map(|d| d.deno);
        let dir = agent_root.join("state").join(MACRO_RUNS_DIR);
        let _ = std::fs::remove_dir_all(&dir);
        Arc::new(Self { agent, dir, service, deno })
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
            grants: claimed["stage"]["grants"].as_array().cloned().unwrap_or_default(),
            profile_sync_until: tokio::time::Instant::now() + PROFILE_SYNC,
            artifacts: Default::default(),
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
        let _ = std::fs::remove_dir_all(&run.dir);
        let _ = std::fs::remove_dir(self.dir.join(run_id));
        Ok(())
    }
}

pub async fn call(host: &Arc<MacroHost>, method: &str, params: &Value) -> Result<Value> {
    match method {
        "macro.start" => host.start(params),
        other => Err(OpenDanError::InvalidArgument(format!("unknown method `{other}`"))),
    }
}

fn identity(node: &RemoteNodeTarget) -> (Option<String>, Option<String>) {
    let t = &node.described().target;
    match t.executor_id.clone().filter(|e| !e.is_empty()) {
        Some(e) => (Some(e), None),
        None => (None, Some(t.node_did.clone()).filter(|d| !d.is_empty())),
    }
}

fn device_config(record: &RuntimeRecord, id: &str, agent_did: &str) -> std::result::Result<RuntimeConfig, String> {
    let denied = || format!("the Agent may no longer use {}", record.name);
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

fn bound_device_config(
    record: &RuntimeRecord,
    id: &str,
    agent_did: &str,
    ws: &str,
    grant: &Value,
) -> std::result::Result<RuntimeConfig, String> {
    let mut config = device_config(record, id, agent_did)?;
    let denied = || "the bound device or its permission changed".to_string();
    let node = config.remote_node.as_mut().ok_or_else(denied)?;
    let binding = &grant["binding"];
    if node.executor_id.is_some() || node.profile_id.as_deref() == binding["profile_id"].as_str() {
        return Ok(config);
    }
    let did = node.node_did.as_deref().filter(|d| !d.is_empty()).ok_or_else(denied)?;
    if !record.builtin
        || node.profile_id.as_deref() != Some(buckyos_api::owner_agent_profile_id(agent_did).as_str())
        || binding["node_did"] != did
        || !binding["executor_id"].is_null()
        || grant["did"] != agent_did
        || grant["contract"]["device"] != true
        || ws.is_empty()
    {
        return Err(denied());
    }
    let command = grant["id"].as_str().and_then(|id| id.split_once('.')).map(|(kind, _)| kind);
    let coding = match (grant["contract"]["resource_kind"].as_str(), command) {
        (Some("coding"), Some("coding")) => true,
        (Some("github"), Some("github")) => false,
        _ => return Err(denied()),
    };
    let profile = buckyos_api::aiws_node_profile_id(did, agent_did, ws, coding);
    let isolated = binding["isolated"].as_bool().ok_or_else(denied)?;
    if (isolated && !coding) || binding["profile_id"] != profile {
        return Err(denied());
    }
    node.profile_id = Some(profile);
    Ok(config)
}

async fn open_syncing_profile<T, F>(
    id: &str,
    until: tokio::time::Instant,
    mut open: impl FnMut() -> F,
) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    let mut result = open().await;
    let unknown = agent_tool::AgentToolError::InvalidArgs("unknown executor profile".into());
    let missing = format!("runtime `{id}`: {unknown}");
    while matches!(&result, Err(OpenDanError::Bind(reason)) if reason == &missing) {
        if tokio::time::Instant::now() + Duration::from_secs(1) >= until {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        match tokio::time::timeout_at(until, open()).await {
            Ok(next) => result = next,
            Err(_) => break,
        }
    }
    result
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
    expires_at_ms: Option<u64>,
}

struct MacroRun {
    agent: Arc<dyn AgentStateClient>,
    service: Arc<dyn MacroService>,
    ws: String,
    run_id: String,
    attempt: u64,
    grants: Vec<Value>,
    profile_sync_until: tokio::time::Instant,
    artifacts: Mutex<HashMap<(String, String), String>>,
    devices: tokio::sync::Mutex<HashMap<String, Arc<Device>>>,
    asked: Mutex<HashMap<String, u64>>,
    stop: watch::Sender<Stop>,
    stopped: watch::Receiver<Stop>,
    dir: PathBuf,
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
        for step in stage["steps"].as_array().into_iter().flatten().filter(|s| s["kind"] == "command") {
            if let Err(o) = self.settle(step).await {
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
        let root = std::fs::canonicalize(&self.dir).map_err(|e| broken(e.to_string()))?;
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
                            let nth = (op == "buckyos.command").then(|| run.ordinal(&op, &m["req"]));
                            tokio::spawn(async move {
                                if nth.is_some() {
                                    let mut w = at_work.lock().unwrap();
                                    if w.0 == 0 {
                                        w.2 = Instant::now();
                                    }
                                    w.0 += 1;
                                }
                                let body = match nth {
                                    Some(n) => run.step(&m["req"], n).await,
                                    None => Ok(run.tool(&op, &m["req"]).await),
                                };
                                if nth.is_some() {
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

    fn ordinal(&self, op: &str, req: &Value) -> u64 {
        let key = format!("{op}/{}/{}", req["resource"], req["id"]);
        let mut asked = self.asked.lock().unwrap();
        let n = asked.entry(key).or_insert(0);
        *n += 1;
        *n - 1
    }

    async fn step(&self, req: &Value, nth: u64) -> std::result::Result<Value, Outcome> {
        if *self.stopped.borrow() != Stop::No {
            return Ok(json!({"error":"command dispatch stopped","code":"RUN_HALTED"}));
        }
        let Some(g) = self
            .grants
            .iter()
            .find(|g| g["id"] == req["id"] && g["resource"] == req["resource"] && g["version"] == req["version"] && g["did"] == self.agent.agent_did())
        else {
            return Ok(json!({"error":"the command is not approved for this run","code":"COMMAND_DENIED"}));
        };
        if nth >= g["max_calls"].as_u64().unwrap_or(0) {
            return Ok(json!({"error":"command call limit reached","code":"COMMAND_CALLS_EXCEEDED"}));
        }
        let check = json!({"op":"validate","id":g["id"],"version":g["version"],"args":req["args"],"binding":g["binding"],"trigger":"manual"});
        if let Some(error) = command_validation_error(buckyos_api::aiws_command::invoke(check).await, &g["contract"]) {
            return Ok(error);
        }
        let alias = req["resource"].as_str().unwrap_or("");
        let mut p = json!({"phase":"begin","kind":"command","id":g["id"],"version":g["version"],"resource":alias,"args":req["args"],"nth":nth});
        if g["contract"]["device"] == true {
            let opened = tokio::select! {
                biased;
                _ = self.halted() => return Err(self.stop_outcome()),
                result = self.open_device(alias, true) => result,
            };
            let device = match opened {
                Ok(d) => d,
                Err(e) => return Ok(json!({"error":e,"code":"TARGET_UNAVAILABLE"})),
            };
            p["store_id"] = json!(device.node.store_id());
        }
        let begun = match self.call("proc.step", p).await {
            Ok(v) => v,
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
        let result = match begun["state"].as_str() {
            Some("done") => begun["result"].clone(),
            Some("unknown") => return Err(Outcome::Interrupted(unknown("the device no longer knows an operation of this run"))),
            _ => self.settle(&begun).await?,
        };
        if let Some(e) = result["error"].as_object() {
            return Ok(json!({ "error": e.get("detail"), "code": e.get("code") }));
        }
        let producer = g["id"].as_str().unwrap_or("");
        for hash in produced_artifacts(producer, &result["result"]) {
            self.artifacts.lock().unwrap().insert((producer.into(), hash.into()), alias.into());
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

    async fn settle(&self, step: &Value) -> std::result::Result<Value, Outcome> {
        let started = Instant::now();
        let mut request = step["request"].clone();
        let op_id = &step["op_id"];
        request["operation_id"] = op_id.clone();
        let grant = &step["grant"];
        if request["identity"] != self.agent.agent_did() || request["run_id"] != self.run_id || request["workspace_id"] != self.ws || !self.grants.contains(grant) {
            return Err(Outcome::Failed(failure("COMMAND_DENIED", "invalid execution context")));
        }
        let alias = grant["resource"].as_str().unwrap_or("");
        let ended = if grant["contract"]["device"] == true {
            self.job(alias, step, request).await
        } else if step["state"] != "new" && grant["contract"]["recovery"] != "retry" {
            Ended::Unknown("the service has not confirmed this operation".into())
        } else {
            let agent = self.agent.agent_id();
            let Some((endpoint, zone, token)) = self.service.command_session(agent).await.filter(|(_, _, t)| !t.is_empty()) else {
                return Err(Outcome::Failed(failure("INVALID_SESSION", "a delegated Agent session is required")));
            };
            request["agent_id"] = json!(agent);
            request["zone"] = json!(zone);
            request["endpoint"] = json!(endpoint);
            request["token"] = json!(token);
            request["op"] = json!("execute");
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
            Ok(v) if state == "done" => Ok(v["result"].clone()),
            Ok(v) => Err(Outcome::Interrupted(unknown(v["result"]["error"]["detail"].as_str().unwrap_or("")))),
            Err(e) if e.answered => Err(Outcome::Failed(e.value())),
            Err(e) => Err(Outcome::Interrupted(
                json!({ "code": "INTERRUPTED", "detail": format!("the workspace could not be reached: {}", e.detail) }),
            )),
        }
    }

    async fn device(&self, alias: &str) -> std::result::Result<Arc<Device>, String> {
        self.open_device(alias, false).await
    }

    async fn open_device(&self, alias: &str, preflight: bool) -> std::result::Result<Arc<Device>, String> {
        let mut devices = self.devices.lock().await;
        let first = preflight && devices.remove(alias).is_none();
        if let Some(d) = devices.get(alias).filter(|d| d.expires_at_ms.is_none_or(|t| t > crate::now_ms() + 30_000)) {
            return Ok(d.clone());
        }
        let grant = self
            .grants
            .iter()
            .find(|g| g["resource"] == alias && g["contract"]["device"] == true)
            .ok_or_else(|| "unapproved device".to_string())?;
        let binding = &grant["binding"];
        let id = binding["runtime_id"].as_str().ok_or_else(|| format!("{alias} is not a target of this run"))?;
        let record = self
            .agent
            .runtimes()
            .lookup(id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("the Agent has no device {id}"))?;
        let config = bound_device_config(&record, id, self.agent.agent_did(), &self.ws, grant)?;
        let ops = self.dir.join("ops");
        let open = || crate::runtime::open_node_target_of(id, &config, &ops);
        let managed = record.builtin && config.remote_node.as_ref().is_some_and(|node| {
            node.executor_id.is_none() && node.profile_id.as_deref().is_some_and(buckyos_api::is_aiws_node_profile_id)
        });
        let target = if first && managed {
            open_syncing_profile(id, self.profile_sync_until, open).await
        } else {
            open().await
        }.map_err(|e| e.to_string())?;
        let expires_at_ms = target.expires_at_ms();
        let d = Arc::new(Device {
            node: target.into_inner().in_run(&self.run_id),
            expires_at_ms,
        });
        let (executor, node) = identity(&d.node);
        if binding["executor_id"] != json!(executor)
            || binding["node_did"] != json!(node)
            || binding["profile_id"] != d.node.described().target.profile_id
            || !d.node.caps().contains(&ExecutorOp::AiwsJob)
        {
            return Err("the bound device or its permission changed".into());
        }
        devices.insert(alias.to_string(), d.clone());
        Ok(d)
    }

    async fn forget(&self, alias: &str) {
        self.devices.lock().await.remove(alias);
    }

    async fn reach(&self, alias: &str, patience: Duration) -> std::result::Result<Arc<Device>, Reached> {
        let until = Instant::now() + patience;
        let mut wait = Duration::from_secs(1);
        loop {
            let e = match self.device(alias).await {
                Ok(d) => return Ok(d),
                Err(e) => e,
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

    async fn job(&self, alias: &str, step: &Value, mut request: Value) -> Ended {
        let op_id = step["op_id"].as_str().unwrap_or("");
        let timeout_ms = step["grant"]["contract"]["timeout_ms"].as_u64().unwrap_or(60_000);
        let mut plan = Value::Null;
        if step["state"] == "new" {
            request["op"] = json!("plan");
            plan = match buckyos_api::aiws_command::invoke(request.clone()).await {
                Ok(p) => p,
                Err(e) => return Ended::Done(provider_failure(&e)),
            };
            for file in plan["imports"].as_array().into_iter().flatten() {
                if let Err(e) = self.transfer(&step["grant"], file, op_id).await {
                    // An interrupted import cannot have dispatched this new job.
                    return if matches!(e, Ended::Stopped) { self.unsent() } else { e };
                }
            }
        }
        let begun = Instant::now();
        let mut sent = step["state"] != json!("new");
        let mut lost_since: Option<Instant> = None;
        let mut status = loop {
            if *self.stopped.borrow() != Stop::No {
                return if sent { self.abandon(alias, op_id).await } else { self.unsent() };
            }
            let patience = if sent { REACH_STARTED } else { REACH_NEW };
            let d = match self.reach(alias, patience).await {
                Ok(d) => d,
                Err(Reached::Stopped) => continue,
                Err(Reached::Lost(e)) if sent => return Ended::Unverified(format!("the device cannot be reached, it is not known whether the command ran: {e}")),
                Err(Reached::Lost(e)) => return Ended::Done(thrown("TARGET_OFFLINE", format!("the device cannot be reached, the command was not started: {e}"))),
            };
            if let Some(store) = step["device"]["store_id"].as_str().filter(|s| *s != d.node.store_id()) {
                return Ended::Unknown(format!("the device's record of operations was replaced ({store}): it is not known whether the command ran"));
            }
            if *self.stopped.borrow() != Stop::No {
                continue;
            }
            if !sent {
                if let Some(ended) = before_dispatch(&self.stop, self.call("proc.heartbeat", json!({})).await) {
                    return ended;
                }
            }
            let submitted = if sent {
                d.node.operation(op_id, POLL).await
            } else {
                d.node.submit_aiws_job(op_id, &plan["job"], timeout_ms, Duration::from_secs(5)).await
            };
            let e = match submitted {
                Ok(s) => break s,
                Err(e) => e,
            };
            sent |= e.effect_unknown;
            match e.code {
                ExecutorErrorCode::Busy if begun.elapsed() < BUSY_WAIT => {}
                ExecutorErrorCode::Busy => return Ended::Done(thrown("TARGET_BUSY", "the device was busy for too long, the command was not started")),
                ExecutorErrorCode::StoreMismatch | ExecutorErrorCode::ResultExpired => return Ended::Unknown(e.message),
                ExecutorErrorCode::Unavailable
                | ExecutorErrorCode::AuthExpired
                | ExecutorErrorCode::Unauthenticated
                | ExecutorErrorCode::Internal
                | ExecutorErrorCode::ProtocolError => {
                    self.forget(alias).await;
                    let since = *lost_since.get_or_insert_with(Instant::now);
                    if since.elapsed() > patience {
                        return if sent {
                            Ended::Unverified(format!("it is not known whether the command reached the device: {}", e.message))
                        } else {
                            Ended::Done(thrown("TARGET_OFFLINE", format!("the command was not started: {}", e.message)))
                        };
                    }
                }
                _ if sent => return Ended::Unknown(e.message),
                _ => return Ended::Done(thrown("TARGET_REFUSED", format!("the device refused the command: {}", e.message))),
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                _ = self.halted() => {}
            }
        };
        let mut lost_since: Option<Instant> = None;
        while !status.state.is_terminal() {
            if *self.stopped.borrow() != Stop::No {
                return self.abandon(alias, op_id).await;
            }
            let asked = match self.device(alias).await {
                Ok(d) => tokio::select! {
                    r = d.node.operation(op_id, POLL) => r,
                    _ = self.halted() => return self.abandon(alias, op_id).await,
                },
                Err(e) => Err(ExecutorError::new(ExecutorErrorCode::Unavailable, e)),
            };
            match asked {
                Ok(s) => {
                    lost_since = None;
                    status = s;
                }
                Err(e) if matches!(e.code, ExecutorErrorCode::NotFound | ExecutorErrorCode::ResultExpired | ExecutorErrorCode::StoreMismatch) => return Ended::Unknown(e.message),
                Err(e) => {
                    self.forget(alias).await;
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
        let raw = match self.outcome_of(alias, &status).await {
            Ended::Done(v) if v["error"].is_null() => v,
            other => return other,
        };
        let parsed = serde_json::from_str::<Value>(raw["stdout"].as_str().unwrap_or("")).ok();
        let Some(receipt) = parsed.filter(|r| raw["exit_code"] == 0 && raw["truncated"] == false && r["ok"].is_boolean()) else {
            return Ended::Unknown("the device returned no verifiable receipt".into());
        };
        if receipt["ok"] != true {
            if receipt["error"]["code"] == "OUTCOME_UNKNOWN" {
                return Ended::Unknown("check the original operation".into());
            }
            return Ended::Done(provider_failure(&receipt["error"]));
        }
        request["op"] = json!("check");
        request["result"] = receipt["result"].clone();
        match buckyos_api::aiws_command::invoke(request).await {
            Ok(result) => Ended::Done(json!({"result":result})),
            Err(_) => Ended::Unknown("the operation result does not match its contract".into()),
        }
    }

    fn unsent(&self) -> Ended {
        match *self.stopped.borrow() {
            Stop::Gone => Ended::Stopped,
            _ => Ended::Done(thrown("RUN_CANCELLED", "the command had not started")),
        }
    }

    async fn abandon(&self, alias: &str, op_id: &str) -> Ended {
        if *self.stopped.borrow() == Stop::Gone {
            let v = self.service.call("proc.get", json!({ "workspace_id": self.ws, "run_id": self.run_id })).await;
            if !v.is_ok_and(|v| v["state"] == json!("cancelled")) {
                return Ended::Stopped;
            }
        }
        let until = Instant::now() + CANCEL_WAIT;
        loop {
            let asked = match self.device(alias).await {
                Ok(d) => match d.node.cancel_operation(op_id).await {
                    Ok(s) if s.state.is_terminal() => Ok(s),
                    Ok(_) => d.node.operation(op_id, POLL).await,
                    Err(e) => Err(e),
                },
                Err(e) => Err(ExecutorError::new(ExecutorErrorCode::Unavailable, e)),
            };
            match asked {
                Ok(s) if s.state.is_terminal() => return self.outcome_of(alias, &s).await,
                Err(e) if e.code == ExecutorErrorCode::NotFound => return Ended::Done(thrown("RUN_CANCELLED", "the command had not started")),
                _ if Instant::now() > until => return Ended::Stopped,
                Err(_) => {
                    self.forget(alias).await;
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                Ok(_) => {}
            }
        }
    }

    async fn outcome_of(&self, alias: &str, s: &ExecutorOpStatus) -> Ended {
        let r = s.result.as_ref();
        let said = r.and_then(|r| r.error.as_ref()).map(|e| e.message.clone()).unwrap_or_default();
        if s.state == ExecutorOpState::Unknown || s.expired {
            return Ended::Unknown(if said.is_empty() {
                "the device does not know how the command ended".into()
            } else {
                said
            });
        }
        let mut truncated = false;
        let mut texts = Vec::new();
        for (channel, kept) in [
            (ExecutorChannel::Stdout, r.and_then(|r| r.stdout.clone())),
            (ExecutorChannel::Stderr, r.and_then(|r| r.stderr.clone())),
        ] {
            let Some(kept) = kept.filter(|k| k.retained_bytes > 0) else {
                texts.push(String::new());
                continue;
            };
            truncated |= kept.truncated;
            let mut bytes = Err(String::new());
            for _ in 0..6 {
                bytes = match self.device(alias).await {
                    Ok(d) => d.node.operation_output(&s.op_id, channel, kept.retained_bytes as usize).await.map_err(|e| e.message),
                    Err(e) => Err(e),
                };
                if bytes.is_ok() {
                    break;
                }
                self.forget(alias).await;
                tokio::time::sleep(POLL).await;
            }
            match bytes {
                Ok(b) => texts.push(String::from_utf8_lossy(&b).into_owned()),
                Err(e) => return Ended::Unverified(format!("the command ended, but its output could not be read: {e}")),
            }
        }
        let stderr = texts.pop().unwrap_or_default();
        let stdout = texts.pop().unwrap_or_default();
        let took = r.map(|r| r.finished_at_ms.saturating_sub(s.started_at_ms.unwrap_or(s.accepted_at_ms))).unwrap_or(0);
        let mut v = json!({ "exit_code": r.and_then(|r| r.exit_code), "stdout": stdout, "stderr": stderr, "truncated": truncated, "duration_ms": took });
        let error = match s.state {
            ExecutorOpState::TimedOut => Some(("COMMAND_TIMED_OUT", format!("the command was stopped after {} s", took / 1000))),
            ExecutorOpState::Cancelled if *self.stopped.borrow() != Stop::No => Some(("RUN_CANCELLED", "the command was cancelled".to_string())),
            ExecutorOpState::Cancelled => Some(("COMMAND_INTERRUPTED", if said.is_empty() { "the device stopped the command".to_string() } else { said })),
            _ if v["exit_code"].is_null() => Some(("COMMAND_FAILED", if said.is_empty() { "the command did not start".to_string() } else { said })),
            _ => None,
        };
        if let Some((code, detail)) = error {
            v["error"] = json!({ "code": code, "detail": detail });
        }
        Ended::Done(v)
    }

    async fn file<T, F>(&self, alias: &str, f: impl Fn(Arc<Device>) -> F) -> std::result::Result<T, Ended>
    where
        F: std::future::Future<Output = std::result::Result<T, ExecutorError>>,
    {
        let begun = Instant::now();
        loop {
            let d = match self.reach(alias, REACH_NEW).await {
                Ok(d) => d,
                Err(Reached::Stopped) => return Err(Ended::Stopped),
                Err(Reached::Lost(e)) => return Err(Ended::Done(thrown("TARGET_OFFLINE", format!("the device cannot be reached: {e}")))),
            };
            match f(d).await {
                Ok(v) => return Ok(v),
                Err(e) if matches!(e.code, ExecutorErrorCode::Unavailable | ExecutorErrorCode::AuthExpired | ExecutorErrorCode::Busy) && begun.elapsed() < REACH_NEW => {
                    if e.code != ExecutorErrorCode::Busy {
                        self.forget(alias).await;
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                        _ = self.halted() => return Err(Ended::Stopped),
                    }
                }
                Err(e) => {
                    let code = match e.code {
                        ExecutorErrorCode::NotFound => "FILE_NOT_FOUND",
                        ExecutorErrorCode::Unavailable | ExecutorErrorCode::AuthExpired | ExecutorErrorCode::Busy => "TARGET_OFFLINE",
                        ExecutorErrorCode::Forbidden | ExecutorErrorCode::Capability | ExecutorErrorCode::Disabled => "TARGET_REFUSED",
                        _ => "FILE_FAILED",
                    };
                    return Err(Ended::Done(thrown(code, e.message)));
                }
            }
        }
    }

    async fn transfer(&self, grant: &Value, file: &Value, op_id: &str) -> std::result::Result<(), Ended> {
        let refused = || Ended::Done(thrown("ARTIFACT_DENIED", "a verified artifact of this run is required"));
        let alias = grant["resource"].as_str().ok_or_else(refused)?;
        let hash = file["sha256"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) && file["id"] == *s)
            .ok_or_else(refused)?;
        let key = (file["producer"].as_str().unwrap_or("").to_string(), hash.to_string());
        let origin = self.artifacts.lock().unwrap().get(&key).cloned().ok_or_else(refused)?;
        let bundle = is_github_bundle_import(grant, &key.0);
        let source = origin.as_str();
        let src = self.device(source).await.map_err(|_| refused())?;
        let dst = self.device(alias).await.map_err(|_| refused())?;
        let dir = |d: &Device| {
            let root = d.node.workdir_roots().first().ok_or_else(refused)?;
            let sep = if d.node.described().info.os == "windows" { "\\" } else { "/" };
            Ok([root.trim_end_matches(['/', '\\']), ".buckyos-aiws", "artifacts"].join(sep))
        };
        let dest = dir(&dst)?;
        dst.node.mkdir(&dest).await.map_err(|_| refused())?;
        let location = |d: &Device, dir: String| {
            let sep = if d.node.described().info.os == "windows" { "\\" } else { "/" };
            format!("{dir}{sep}{hash}")
        };
        let (from, to) = (location(&src, dir(&src)?), location(&dst, dest));
        let part = format!("{to}.part-{op_id}");
        let (to, from, part) = (to.as_str(), from.as_str(), part.as_str());
        let begin = self.file(source, |d| async move { d.node.stat(from, true).await }).await?;
        if !valid_artifact_source(&begin, hash, bundle) {
            return Err(refused());
        }
        if bundle {
            // Only reuse a local copy after verifying the producer and source in this run.
            let cached = self.file(alias, |d| async move { d.node.stat(to, true).await }).await?;
            if cached.path == to && cached.path_type == PathType::File && same_artifact(&begin, &cached) {
                return Ok(());
            }
        }
        let max = src.node.limits().max_chunk_bytes.min(dst.node.limits().max_chunk_bytes);
        if max == 0 {
            return Err(refused());
        }
        let mut offset = 0u64;
        while offset < begin.size || offset == 0 {
            let want = begin.size - offset;
            let data = if want == 0 {
                Vec::new()
            } else {
                match self
                    .file(source, |d| async move {
                        let n = want.min(max);
                        d.node.read_range(from, offset, n).await
                    })
                    .await
                {
                    Ok(r) if r.file_size == begin.size && !r.data.is_empty() && r.data.len() as u64 <= want.min(max) => r.data,
                    Ok(_) => return Err(refused()),
                    Err(e) => return Err(e),
                }
            };
            let bytes = data.as_slice();
            let mode = |first: bool| {
                if first {
                    (WholeWriteMode::Replace, None)
                } else {
                    (WholeWriteMode::Append, Some(offset))
                }
            };
            let wrote = self
                .file(alias, |d| async move {
                    let (mode, expected_size) = mode(offset == 0);
                    d.node
                        .write_chunk(
                            part,
                            WriteChunk {
                                mode,
                                expected_size,
                                expected_hash: None,
                                data: bytes,
                            },
                        )
                        .await
                })
                .await;
            if let Err(e) = wrote {
                return Err(e);
            }
            offset += data.len() as u64;
            if begin.size == 0 {
                break;
            }
        }
        let landed = match self.file(alias, |d| async move { d.node.stat(part, true).await }).await {
            Ok(s) => s,
            Err(e) => return Err(e),
        };
        if !same_artifact(&begin, &landed) {
            let _ = self.file(alias, |d| async move { d.node.remove(part).await }).await;
            return Err(refused());
        }
        self.file(alias, |d| async move { d.node.rename(part, to, true).await }).await?;
        Ok(())
    }
}

fn produced_artifacts<'a>(producer: &str, result: &'a Value) -> impl Iterator<Item = &'a str> {
    let outputs = match producer {
        "coding.project" => result["repos"].as_array().map(Vec::as_slice).unwrap_or_default(),
        _ => std::slice::from_ref(result),
    };
    outputs.iter().filter_map(|item| {
        let artifact = &item["artifact"];
        let hash = artifact["sha256"].as_str()?;
        (artifact["id"] == hash && hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit())).then_some(hash)
    })
}

fn is_github_bundle_import(grant: &Value, producer: &str) -> bool {
    producer == "github.bundle"
        && grant["version"] == 1
        && grant["contract"]["device"] == true
        && grant["contract"]["resource_kind"] == "coding"
        && matches!(grant["id"].as_str(), Some("coding.worktree" | "coding.project" | "coding.develop" | "coding.verify"))
}

fn valid_artifact_source(source: &FileStat, hash: &str, bundle: bool) -> bool {
    let limit = if bundle { GIT_BUNDLE_MAX } else { COPY_MAX };
    source.size <= limit && source.hash == Some(format!("sha256:{hash}"))
}

fn same_artifact(source: &FileStat, copy: &FileStat) -> bool {
    copy.size == source.size && source.hash.is_some() && copy.hash == source.hash
}

enum Reached {
    Lost(String),
    Stopped,
}

fn unknown(detail: impl Into<String>) -> Value {
    failure("OUTCOME_UNKNOWN", detail)
}

fn command_validation_error(result: std::result::Result<Value, Value>, approved: &Value) -> Option<Value> {
    match result {
        Ok(v) if approved.is_object() && &v["contract"] == approved => None,
        Err(e) if e["code"] == "COMMAND_UNAVAILABLE" => {
            Some(json!({"error":"the installed BuckyOS command provider did not answer","code":"COMMAND_UNAVAILABLE"}))
        }
        _ => Some(json!({"error":"local command contract or arguments differ from the approval","code":"COMMAND_DENIED"})),
    }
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
    fn collect_project_bundles_by_repository_without_trusting_unrelated_output() {
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let result = json!({
            "repos": [
                {"artifact":{"id": a, "sha256": a}},
                {"artifact":{"id": b, "sha256": a}},
                {"dirty": 2},
                {"artifact":{"id": b, "sha256": b}},
            ]
        });
        assert_eq!(produced_artifacts("coding.project", &result).collect::<Vec<_>>(), [a.as_str(), b.as_str()]);
        assert!(produced_artifacts("coding.develop", &result).next().is_none());
        assert_eq!(produced_artifacts("github.bundle", &result["repos"][0]).next(), Some(a.as_str()));
    }

    #[test]
    fn only_github_bundles_imported_by_authorized_coding_commands_get_the_larger_limit() {
        let mut grant = json!({
            "id":"coding.worktree", "version":1, "resource":"dev",
            "contract":{"device":true, "resource_kind":"coding"}
        });
        for id in ["coding.worktree", "coding.project", "coding.develop", "coding.verify"] {
            grant["id"] = json!(id);
            assert!(is_github_bundle_import(&grant, "github.bundle"));
            assert!(!is_github_bundle_import(&grant, "github.pull"));
            assert!(!is_github_bundle_import(&grant, "github.candidate"));
        }
        for (path, value) in [
            ("/id", json!("coding.analyze")),
            ("/id", json!("coding.test")),
            ("/id", json!("github.accept")),
            ("/version", json!(2)),
            ("/contract/resource_kind", json!("github")),
            ("/contract/device", json!(false)),
        ] {
            let mut other = grant.clone();
            *other.pointer_mut(path).unwrap() = value;
            assert!(!is_github_bundle_import(&other, "github.bundle"), "{path}");
        }
    }

    #[test]
    fn artifact_limits_and_cached_content_are_checked_before_reuse() {
        let hash = "a".repeat(64);
        let mut source = FileStat {
            path: "/source".into(), path_type: PathType::File,
            size: 256 * 1024 * 1024, hash: Some(format!("sha256:{hash}")),
        };
        assert!(valid_artifact_source(&source, &hash, false));
        source.size += 1;
        assert!(!valid_artifact_source(&source, &hash, false));
        assert!(valid_artifact_source(&source, &hash, true));
        source.size = 1 << 30;
        assert!(valid_artifact_source(&source, &hash, true));
        assert!(!valid_artifact_source(&source, &"b".repeat(64), true));
        let mut cached = FileStat { path: "/dest".into(), ..source.clone() };
        assert!(same_artifact(&source, &cached));
        cached.size -= 1;
        assert!(!same_artifact(&source, &cached));
        cached.size = source.size;
        cached.hash = None;
        assert!(!same_artifact(&source, &cached));
        cached.hash = Some(format!("sha256:{}", "b".repeat(64)));
        assert!(!same_artifact(&source, &cached));
        source.size += 1;
        assert!(!valid_artifact_source(&source, &hash, true));
    }

    #[test]
    fn command_validation_distinguishes_an_unavailable_provider_from_denied_commands() {
        let contract = json!({"device":true,"resource_kind":"github"});
        assert!(command_validation_error(Ok(json!({"contract":contract})), &contract).is_none());
        let unavailable = Err(json!({"code":"COMMAND_UNAVAILABLE","message":"private details"}));
        assert_eq!(
            command_validation_error(unavailable, &contract).unwrap(),
            json!({"error":"the installed BuckyOS command provider did not answer","code":"COMMAND_UNAVAILABLE"})
        );
        for invalid in [Err(json!({"code":"COMMAND_DENIED"})), Err(json!({})), Ok(json!({"contract":{"device":false}}))] {
            assert_eq!(command_validation_error(invalid, &contract).unwrap()["code"], "COMMAND_DENIED");
        }
        assert_eq!(command_validation_error(Ok(json!({})), &Value::Null).unwrap()["code"], "COMMAND_DENIED");
    }

    fn node_grant(id: &str, did: &str, node: &str, isolated: bool) -> Value {
        json!({
            "id": if isolated { "coding.analyze" } else { "github.status" },
            "did": did,
            "contract": { "device": true, "resource_kind": if isolated { "coding" } else { "github" } },
            "binding": {
                "runtime_id": id, "node_did": node, "isolated": isolated,
                "profile_id": buckyos_api::aiws_node_profile_id(node, did, "ws_a", isolated),
            },
        })
    }

    #[tokio::test]
    async fn profile_sync_retries_only_an_unknown_profile_and_preserves_other_failures() {
        let missing = "runtime `host`: invalid args: unknown executor profile";
        let until = tokio::time::Instant::now() + PROFILE_SYNC;
        let mut attempts = 0;
        let login = open_syncing_profile("host", until, || {
            attempts += 1;
            std::future::ready(if attempts == 1 { Err(OpenDanError::Bind(missing.into())) } else { Ok(()) })
        }).await;
        assert!(login.is_ok());
        assert_eq!(attempts, 2);
        for (reason, deadline) in [
            (missing, tokio::time::Instant::now()),
            ("runtime `other`: invalid args: unknown executor profile", until),
            ("runtime `host`: invalid args: RBAC denies executor.open_stream", until),
            ("runtime `host`: invalid args: the Agent is not a principal of this profile", until),
            ("runtime `host`: execution failed: remote_node Unauthenticated: invalid session token", until),
        ] {
            let mut attempts = 0;
            let result = open_syncing_profile("host", deadline, || {
                attempts += 1;
                std::future::ready(Err::<(), _>(OpenDanError::Bind(reason.into())))
            }).await;
            assert!(matches!(result, Err(OpenDanError::Bind(message)) if message == reason));
            assert_eq!(attempts, 1);
        }
    }

    #[tokio::test]
    async fn only_the_assigned_node_can_select_the_workspace_and_role_profile() {
        let temp = tempfile::tempdir().unwrap();
        let did = "did:web:agent.example.com";
        let other = "did:web:other.example.com";
        let node = "did:web:ood.example.com";
        let state = crate::FsAgentStateClient::open(temp.path(), did, None, None).unwrap();
        let mut settings = buckyos_api::AgentSettings::default();
        settings.runtimes.insert("ood".into(), buckyos_api::AgentRuntimeSettings {
            enabled: true,
            target: buckyos_api::AgentRuntimeTarget::Node { node_id: "ood".into(), node_did: node.into() },
        });
        let builtins = builtin_runtimes(&settings, did, &PrivateRuntimeInfo::default());
        state.runtimes().ensure_builtin(&builtins, "test").await.unwrap();
        let record = state.runtimes().lookup("ood").await.unwrap().unwrap();
        let resolve = |r: &RuntimeRecord, grant: &Value| bound_device_config(r, "ood", did, "ws_a", grant);
        for (coding, isolated) in [(false, false), (true, true), (true, false)] {
            let mut grant = node_grant("ood", did, node, coding);
            grant["binding"]["isolated"] = json!(isolated);
            let selected = resolve(&record, &grant).unwrap().remote_node.unwrap();
            assert_eq!(selected.node_did.as_deref(), Some(node));
            assert_eq!(selected.profile_id.as_deref(), grant["binding"]["profile_id"].as_str());
            assert!(selected.executor_id.is_none());
            assert!(bound_device_config(&record, "ood", did, "ws_b", &grant).is_err());
            for (path, value) in [
                ("/did", json!(other)),
                ("/id", json!("other.status")),
                ("/contract/resource_kind", json!("other")),
                ("/binding/isolated", if coding { Value::Null } else { json!(true) }),
                ("/binding/node_did", json!(other)),
                ("/binding/profile_id", json!("arbitrary")),
                ("/binding/profile_id", json!(buckyos_api::aiws_node_profile_id(node, did, "ws_a", !coding))),
            ] {
                let mut invalid = grant.clone();
                *invalid.pointer_mut(path).unwrap() = value;
                assert!(resolve(&record, &invalid).is_err(), "{path}");
            }
            let mut mixed = grant.clone();
            mixed["binding"]["executor_id"] = json!("standalone");
            assert!(resolve(&record, &mixed).is_err());
        }
        let grant = node_grant("ood", did, node, true);
        assert!(bound_device_config(&record, "ood", other, "ws_a", &node_grant("ood", other, node, true)).is_err());
        let custom = RuntimeRecord { builtin: false, ..record.clone() };
        assert!(resolve(&custom, &grant).is_err());
        let mut exact = grant.clone();
        exact["binding"]["profile_id"] = json!(buckyos_api::owner_agent_profile_id(did));
        assert_eq!(resolve(&custom, &exact).unwrap().remote_node, device_config(&custom, "ood", did).unwrap().remote_node);
        let daemon = RuntimeRecord { connector: RuntimeConnector::executor("standalone", None), ..record };
        let mut standalone = grant;
        standalone["binding"] = json!({"runtime_id": "ood", "executor_id": "standalone", "profile_id": "issued", "isolated": true});
        assert_eq!(resolve(&daemon, &standalone).unwrap().remote_node, device_config(&daemon, "ood", did).unwrap().remote_node);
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
        let grant = node_grant("host", did, node, true);
        let selected = bound_device_config(&host, "host", did, "ws_a", &grant).unwrap().remote_node.unwrap();
        assert_eq!(selected.profile_id.as_deref(), grant["binding"]["profile_id"].as_str());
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
