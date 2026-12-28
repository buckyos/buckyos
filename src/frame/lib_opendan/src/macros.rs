use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_tool::runtime::files::{RuntimeFiles, WholeWriteMode, WriteChunk};
use agent_tool::runtime::node::RemoteNodeTarget;
use async_trait::async_trait;
use base64::Engine;
use buckyos_api::{executor_content_hash, ExecutorChannel, ExecutorError, ExecutorErrorCode, ExecutorOp, ExecutorOpState, ExecutorOpStatus, AIWORKSPACE_SERVICE_NAME};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;

use crate::error::{OpenDanError, Result};
use crate::protocol::{HOST_NAME, RuntimeAvailability, RuntimeLifecycle, RuntimeUpdate};
use crate::state::AgentStateClient;

pub const MACRO_RUNS_DIR: &str = "macro_runs";
const BRIDGE: &str = "\u{1e}aiws ";
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);
const PROBE_KEEP: Duration = Duration::from_secs(30);
const HEARTBEAT: Duration = Duration::from_secs(5);
const CALL_RETRY: Duration = Duration::from_secs(5 * 60);
const REACH_NEW: Duration = Duration::from_secs(60);
const REACH_STARTED: Duration = Duration::from_secs(10 * 60);
const BUSY_WAIT: Duration = Duration::from_secs(30 * 60);
const POLL: Duration = Duration::from_secs(5);
const CANCEL_WAIT: Duration = Duration::from_secs(30);
const LOG_MAX: usize = 64 * 1024;
const COPY_MAX: u64 = 256 * 1024 * 1024;
const CALL_MAX: usize = 8 * 1024 * 1024;
const RESULT_MAX: usize = 6 * 1024 * 1024;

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
}

pub struct ZoneMacroService;

#[async_trait]
impl MacroService for ZoneMacroService {
    async fn call(&self, method: &str, params: Value) -> std::result::Result<Value, ServiceError> {
        let lost = |e: String| ServiceError { code: "UNAVAILABLE".into(), detail: e, answered: false };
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
            code: e.get("sub_code").and_then(Value::as_str).or(e.get("code").and_then(Value::as_str)).unwrap_or("ERROR").into(),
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
    probes: Mutex<HashMap<String, (Instant, Value)>>,
    lanes: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl MacroHost {
    pub fn new(agent: Arc<dyn AgentStateClient>, agent_root: &Path, service: Arc<dyn MacroService>) -> Arc<Self> {
        let deno = crate::goal_check::DenoCheckRunner::discover(std::env::temp_dir()).map(|d| d.deno);
        let dir = agent_root.join("state").join(MACRO_RUNS_DIR);
        let _ = std::fs::remove_dir_all(&dir);
        Arc::new(Self { agent, dir, service, deno, probes: Default::default(), lanes: Default::default() })
    }

    pub fn ready(&self) -> bool {
        self.deno.is_some()
    }

    async fn probed(&self, key: &str, w: &Value, refresh: bool) -> Value {
        let id = w["runtime_id"].as_str().unwrap_or("");
        let asked = Instant::now();
        let kept = || self.probes.lock().unwrap().get(key).filter(|(at, _)| *at >= asked || !refresh && at.elapsed() < PROBE_KEEP).map(|(_, v)| v.clone());
        if let Some(v) = kept() {
            return v;
        }
        let lane = self.lanes.lock().unwrap().entry(id.to_string()).or_default().clone();
        let _turn = lane.lock().await;
        if let Some(v) = kept() {
            return v;
        }
        let v = probe(self.agent.as_ref(), &self.dir.join("ops"), w).await;
        if v["error"].is_null() {
            let mut probes = self.probes.lock().unwrap();
            probes.retain(|_, (at, _)| at.elapsed() < PROBE_KEEP);
            probes.insert(key.to_string(), (Instant::now(), v.clone()));
        }
        v
    }

    pub async fn targets(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let refresh = params["refresh"] == json!(true);
        let wanted = match params["targets"].as_array() {
            Some(list) => list.clone(),
            None => self
                .agent
                .runtimes()
                .list()
                .await?
                .into_iter()
                .filter(|r| r.connector.is_node() && r.lifecycle == RuntimeLifecycle::Active)
                .map(|r| json!({ "runtime_id": r.runtime_id, "commands": params["commands"] }))
                .collect(),
        };
        if wanted.len() > 256 {
            return Err(OpenDanError::InvalidArgument("at most 256 devices at once".into()));
        }
        let mut probing = tokio::task::JoinSet::new();
        let mut out = vec![Value::Null; wanted.len()];
        for (i, w) in wanted.into_iter().enumerate() {
            let mut key = w.clone();
            key["alias"] = Value::Null;
            let (host, key) = (self.clone(), key.to_string());
            probing.spawn(async move {
                let v = match tokio::time::timeout(PROBE_TIMEOUT, host.probed(&key, &w, refresh)).await {
                    Ok(v) => v,
                    Err(_) => refused(w["runtime_id"].as_str().unwrap_or(""), "TARGET_OFFLINE", "the device did not answer in time"),
                };
                (i, w["alias"].clone(), v)
            });
        }
        while let Some(done) = probing.join_next().await {
            let (i, alias, mut v) = done.map_err(|e| OpenDanError::Bind(format!("a device check stopped: {e}")))?;
            v["alias"] = alias;
            out[i] = v;
        }
        Ok(json!({ "targets": out }))
    }

    pub fn start(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let text = |k: &str| params[k].as_str().filter(|s| !s.is_empty()).map(str::to_string).ok_or_else(|| OpenDanError::InvalidArgument(format!("param `{k}` is required")));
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
        let claimed = self.service.call("proc.claim", json!({ "workspace_id": ws, "run_id": run_id, "claim_token": claim, "executor": { "agent": self.agent.agent_id() } })).await?;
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
            targets: claimed["stage"]["targets"].clone(),
            devices: Default::default(),
            asked: Default::default(),
            halted: AtomicBool::new(false),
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
        "macro.targets" => host.targets(params).await,
        "macro.start" => host.start(params),
        other => Err(OpenDanError::InvalidArgument(format!("unknown method `{other}`"))),
    }
}

fn refused(runtime_id: &str, code: &str, detail: impl Into<String>) -> Value {
    json!({ "runtime_id": runtime_id, "online": false, "exec": false, "tools": {}, "checked_at": stamp(crate::now_ms()), "error": { "code": code, "detail": detail.into() } })
}

fn stamp(ms: u64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms as i64).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)).unwrap_or_default()
}

fn identity(node: &RemoteNodeTarget) -> (Option<String>, Option<String>) {
    let t = &node.described().target;
    match t.executor_id.clone().filter(|e| !e.is_empty()) {
        Some(e) => (Some(e), None),
        None => (None, Some(t.node_did.clone()).filter(|d| !d.is_empty())),
    }
}

async fn probe(agent: &dyn AgentStateClient, ops_dir: &Path, w: &Value) -> Value {
    let id = w["runtime_id"].as_str().unwrap_or("");
    let record = match agent.runtimes().lookup(id).await {
        Ok(Some(r)) => r,
        Ok(None) => return refused(id, "TARGET_NOT_FOUND", "the Agent has no such device"),
        Err(e) => return refused(id, "TARGET_UNAVAILABLE", e.to_string()),
    };
    let about = |mut v: Value| {
        v["name"] = json!(record.name);
        if v["os"].is_null() {
            v["os"] = json!(record.caps.platform.os);
            v["arch"] = json!(record.caps.platform.arch);
        }
        v
    };
    if !record.connector.is_node() {
        return about(refused(id, "TARGET_NOT_ALLOWED", "macros do not run commands inside the Agent"));
    }
    if record.lifecycle == RuntimeLifecycle::Retired || !record.enabled {
        return about(refused(id, "TARGET_REVOKED", "the device was taken away from this Agent"));
    }
    let checked = match agent.runtimes().check(id).await {
        Ok(r) => r,
        Err(e) => return about(refused(id, "TARGET_OFFLINE", e.to_string())),
    };
    if checked.availability != RuntimeAvailability::Available {
        let code = if checked.availability == RuntimeAvailability::PermissionDenied { "TARGET_REVOKED" } else { "TARGET_OFFLINE" };
        return about(refused(id, code, checked.last_error.clone().unwrap_or_else(|| "the device is offline".into())));
    }
    let node = match crate::runtime::open_node_target(&checked, ops_dir).await {
        Ok(t) => t,
        Err(e) => return about(refused(id, "TARGET_OFFLINE", e.to_string())),
    };
    let given = node.device_name().or_else(|| Some(checked.name.clone()).filter(|n| n != id && n != HOST_NAME));
    let node = node.into_inner();
    let described = node.described().clone();
    let name = given.or_else(|| Some(described.info.hostname.clone()).filter(|n| !n.is_empty())).unwrap_or_else(|| id.to_string());
    if checked.name == id && name != id {
        let named = RuntimeUpdate { expected_revision: checked.revision, name: Some(name.clone()), ..Default::default() };
        if let Err(e) = agent.runtimes().update(id, &named, "macro").await {
            log::warn!("the name of {id} was not kept: {e}");
        }
    }
    let home = described.info.home.clone();
    let asked = w["root"].as_str().map(str::trim).filter(|r| !r.is_empty());
    let root = match asked {
        Some(r) => match node.canonical_dir(r).await {
            Ok(found) => Some(found),
            Err(e) => return about(refused(id, "ROOT_UNAVAILABLE", format!("the working directory {r}: {e}"))),
        },
        None => node.workdir_roots().first().cloned().or(home.clone()),
    };
    let (executor_id, node_did) = identity(&node);
    let exec = node.caps().contains(&ExecutorOp::Exec);
    let roots = node.workdir_roots().to_vec();
    drop(node);
    let commands: Vec<String> = w["commands"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let mut tools = Map::new();
    let mut error = Value::Null;
    if exec && !commands.is_empty() {
        match agent.runtimes().check_commands(id, &commands, true).await {
            Ok(found) if found.error.is_none() => {
                for c in &commands {
                    let at = found.resolved.get(c);
                    tools.insert(c.clone(), json!({ "present": found.present.contains(c), "version": at.and_then(|r| r.version.clone()) }));
                }
            }
            Ok(found) => error = json!({ "code": "TOOLS_UNKNOWN", "detail": found.error }),
            Err(e) => error = json!({ "code": "TOOLS_UNKNOWN", "detail": e.to_string() }),
        }
    }
    if !exec {
        error = json!({ "code": "EXEC_NOT_GRANTED", "detail": "the device does not let this Agent run commands" });
    }
    let account = home.as_deref().map(|h| h.trim_end_matches(['/', '\\'])).and_then(|h| h.rsplit(['/', '\\']).next()).unwrap_or("").to_string();
    json!({
        "runtime_id": id, "name": name, "os": described.info.os, "arch": described.info.arch, "hostname": described.info.hostname, "online": true, "exec": exec, "tools": tools,
        "checked_at": stamp(crate::now_ms()), "profile_id": described.target.profile_id, "executor_id": executor_id, "node_did": node_did, "root": root, "roots": roots,
        "account": account, "hosts_buckyos": node_did.is_some() || described.info.buckyos_root.is_some(), "expires_at": checked.grant.expires_at_ms.map(stamp), "error": error,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    No,
    Cancelled,
    Gone,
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
    targets: Value,
    devices: tokio::sync::Mutex<HashMap<String, Arc<Device>>>,
    asked: Mutex<HashMap<String, u64>>,
    halted: AtomicBool,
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
                    self.stop.send_if_modified(|s| {
                        let first = *s == Stop::No;
                        if first {
                            *s = Stop::Cancelled;
                        }
                        first
                    });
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
        for step in stage["steps"].as_array().into_iter().flatten().filter(|s| s["kind"] == json!("exec")) {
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
        let results: Value = std::fs::read(self.dir.join("output/.aiws/results.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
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
        cmd.args(["run", "--no-prompt", "--quiet", "--no-remote", "--no-config"])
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
                            let nth = op.starts_with("runtime.").then(|| run.ordinal(&op, &m["req"]));
                            tokio::spawn(async move {
                                if nth.is_some() {
                                    let mut w = at_work.lock().unwrap();
                                    if w.0 == 0 {
                                        w.2 = Instant::now();
                                    }
                                    w.0 += 1;
                                }
                                let body = match nth {
                                    Some(n) => run.step(&op[8..], &m["req"], n).await,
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
            return json!({ "error": format!("{op} is not available to a macro that runs commands on devices"), "code": "NOT_AVAILABLE" });
        }
        match self.call("proc.tool", json!({ "name": "sql", "args": { "query": req["query"], "params": req["params"] } })).await {
            Ok(r) if r["status"] == json!("ok") => r["sql"].clone(),
            Ok(r) => json!({ "error": r["text"], "code": r["code"] }),
            Err(e) => json!({ "error": e.detail, "code": e.code }),
        }
    }

    fn ordinal(&self, op: &str, req: &Value) -> u64 {
        let end = if op == "runtime.copy" { &req["to"] } else { req };
        let key = format!("{op}/{}/{}", end["target"].as_str().unwrap_or(""), end["action"].as_str().or(end["file"].as_str()).unwrap_or(""));
        let mut asked = self.asked.lock().unwrap();
        let n = asked.entry(key).or_insert(0);
        *n += 1;
        *n - 1
    }

    async fn step(&self, kind: &str, req: &Value, nth: u64) -> std::result::Result<Value, Outcome> {
        if self.halted.load(Ordering::SeqCst) {
            return Ok(json!({ "error": "an earlier command of this run timed out or was refused: no further command is started", "code": "RUN_HALTED" }));
        }
        let mut p = json!({ "phase": "begin", "kind": kind, "target": req["target"], "action": req["action"], "params": req["params"], "file": req["file"], "nth": nth });
        if kind == "write" {
            p["text"] = req["text"].clone();
        }
        if kind == "copy" {
            p["target"] = req["to"]["target"].clone();
            p["file"] = req["to"]["file"].clone();
            p["from"] = req["from"].clone();
        }
        let alias = p["target"].as_str().unwrap_or("").to_string();
        let device = match self.reach(&alias, REACH_NEW).await {
            Ok(d) => d,
            Err(Reached::Stopped) => return Err(self.stop_outcome()),
            Err(Reached::Lost(e)) if self.attempt > 1 => return Err(Outcome::Interrupted(failure("STEP_UNVERIFIED", format!("the device could not be asked what became of this run: {e}")))),
            Err(Reached::Lost(e)) => {
                self.halted.store(true, Ordering::SeqCst);
                return Ok(json!({ "error": format!("the device cannot be reached, the step was not started: {e}"), "code": "TARGET_OFFLINE" }));
            }
        };
        p["device"] = self.device_of(&alias, &device);
        let begun = match self.call("proc.step", p).await {
            Ok(v) => v,
            Err(e) if e.code == "RUN_CANCELLED" => {
                self.stop.send_if_modified(|s| {
                    *s = if *s == Stop::No { Stop::Cancelled } else { *s };
                    true
                });
                return Err(Outcome::Cancelled);
            }
            Err(e) if e.answered => return Ok(json!({ "error": e.detail, "code": e.code })),
            Err(e) => return Err(Outcome::Interrupted(json!({ "code": "INTERRUPTED", "detail": format!("the workspace could not be reached: {}", e.detail) }))),
        };
        let result = match begun["state"].as_str() {
            Some("done") => begun["result"].clone(),
            Some("unknown") => return Err(Outcome::Interrupted(unknown("the device no longer knows an operation of this run"))),
            _ => self.settle(&begun, req["text"].as_str()).await?,
        };
        if let Some(e) = result["error"].as_object() {
            self.halted.fetch_or(kind == "exec", Ordering::SeqCst);
            return Ok(json!({ "error": e.get("detail"), "code": e.get("code") }));
        }
        Ok(result)
    }

    fn stop_outcome(&self) -> Outcome {
        if *self.stopped.borrow() == Stop::Gone { Outcome::Gone } else { Outcome::Cancelled }
    }

    async fn settle(&self, step: &Value, text: Option<&str>) -> std::result::Result<Value, Outcome> {
        let alias = step["target"].as_str().unwrap_or("");
        let ended = match step["kind"].as_str() {
            Some("exec") => self.exec(alias, step).await,
            Some("write") => self.write(alias, &step["request"], text).await,
            Some("read") => self.read(alias, &step["request"]).await,
            Some("copy") => self.copy(alias, &step["request"]).await,
            _ => Ended::Done(thrown("NOT_AVAILABLE", "this Agent does not know this kind of step: update BuckyOS")),
        };
        let (state, result) = match ended {
            Ended::Done(r) => ("done", r),
            Ended::Unknown(why) => ("unknown", thrown("OUTCOME_UNKNOWN", why)),
            Ended::Unverified(why) => return Err(Outcome::Interrupted(failure("STEP_UNVERIFIED", why))),
            Ended::Stopped => return Err(self.stop_outcome()),
        };
        match self.call("proc.step", json!({ "phase": "end", "key": step["key"], "state": state, "result": trimmed(result) })).await {
            Ok(v) if state == "done" => Ok(v["result"].clone()),
            Ok(v) => Err(Outcome::Interrupted(unknown(v["result"]["error"]["detail"].as_str().unwrap_or("")))),
            Err(e) if e.answered => Err(Outcome::Failed(e.value())),
            Err(e) => Err(Outcome::Interrupted(json!({ "code": "INTERRUPTED", "detail": format!("the workspace could not be reached: {}", e.detail) }))),
        }
    }

    fn device_of(&self, alias: &str, d: &Device) -> Value {
        let bound = &self.targets[alias];
        let (executor_id, node_did) = identity(&d.node);
        json!({ "runtime_id": bound["runtime_id"], "profile_id": d.node.described().target.profile_id, "executor_id": executor_id, "node_did": node_did, "store_id": d.node.store_id() })
    }

    async fn device(&self, alias: &str) -> std::result::Result<Arc<Device>, String> {
        let mut devices = self.devices.lock().await;
        if let Some(d) = devices.get(alias).filter(|d| d.expires_at_ms.is_none_or(|t| t > crate::now_ms() + 30_000)) {
            return Ok(d.clone());
        }
        let id = self.targets[alias]["runtime_id"].as_str().ok_or_else(|| format!("{alias} is not a target of this run"))?;
        let record = self.agent.runtimes().lookup(id).await.map_err(|e| e.to_string())?.ok_or_else(|| format!("the Agent has no device {id}"))?;
        if record.lifecycle == RuntimeLifecycle::Retired || !record.enabled || record.is_private() {
            return Err(format!("the Agent may no longer use {}", record.name));
        }
        let target = crate::runtime::open_node_target(&record, &self.dir.join("ops")).await.map_err(|e| e.to_string())?;
        let expires_at_ms = target.expires_at_ms();
        let d = Arc::new(Device { node: target.into_inner().in_run(&self.run_id), expires_at_ms });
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

    async fn exec(&self, alias: &str, step: &Value) -> Ended {
        let req = &step["request"];
        let op_id = step["op_id"].as_str().unwrap_or("");
        let env: BTreeMap<String, String> = req["env"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
        let timeout_ms = req["timeout_ms"].as_u64().unwrap_or(120_000);
        let (cmd, cwd) = (req["cmd"].as_str().unwrap_or(""), req["cwd"].as_str().unwrap_or(""));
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
            let e = match d.node.submit_command(op_id, cmd, cwd, &env, timeout_ms, Duration::from_secs(5)).await {
                Ok(s) => break s,
                Err(e) => e,
            };
            sent |= e.effect_unknown;
            match e.code {
                ExecutorErrorCode::Busy if begun.elapsed() < BUSY_WAIT => {}
                ExecutorErrorCode::Busy => return Ended::Done(thrown("TARGET_BUSY", "the device was busy for too long, the command was not started")),
                ExecutorErrorCode::StoreMismatch | ExecutorErrorCode::ResultExpired => return Ended::Unknown(e.message),
                ExecutorErrorCode::Unavailable | ExecutorErrorCode::AuthExpired | ExecutorErrorCode::Unauthenticated | ExecutorErrorCode::Internal | ExecutorErrorCode::ProtocolError => {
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
        self.outcome_of(alias, &status).await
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
            return Ended::Unknown(if said.is_empty() { "the device does not know how the command ended".into() } else { said });
        }
        let mut truncated = false;
        let mut texts = Vec::new();
        for (channel, kept) in [(ExecutorChannel::Stdout, r.and_then(|r| r.stdout.clone())), (ExecutorChannel::Stderr, r.and_then(|r| r.stderr.clone()))] {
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

    async fn write(&self, alias: &str, req: &Value, text: Option<&str>) -> Ended {
        let (path, data) = (req["path"].as_str().unwrap_or(""), text.unwrap_or("").as_bytes());
        let written = self
            .file(alias, |d| async move { d.node.write_chunk(path, WriteChunk { mode: WholeWriteMode::Replace, expected_size: None, expected_hash: None, data }).await })
            .await;
        match written {
            Ok(w) if w.size == data.len() as u64 && w.hash.as_deref().is_none_or(|h| h == executor_content_hash(data)) => Ended::Done(json!({ "size": w.size, "digest": executor_content_hash(data) })),
            Ok(_) => Ended::Done(thrown("FILE_FAILED", format!("{path} was not written as it was sent"))),
            Err(e) => e,
        }
    }

    async fn read(&self, alias: &str, req: &Value) -> Ended {
        let (path, max) = (req["path"].as_str().unwrap_or(""), req["max_bytes"].as_u64().unwrap_or(1024 * 1024));
        let read = self
            .file(alias, |d| async move {
                let size = d.node.stat(path, false).await?.size;
                if size > max {
                    return Err(ExecutorError::new(ExecutorErrorCode::InvalidArgument, format!("{path} is {size} bytes: a macro reads at most {max}")));
                }
                let mut data = Vec::with_capacity(size as usize);
                while (data.len() as u64) < size {
                    let part = d.node.read_range(path, data.len() as u64, (size - data.len() as u64).min(d.node.limits().max_chunk_bytes)).await?;
                    if part.data.is_empty() || part.file_size != size {
                        return Err(ExecutorError::new(ExecutorErrorCode::Conflict, format!("{path} changed while it was read")));
                    }
                    data.extend_from_slice(&part.data);
                }
                Ok(data)
            })
            .await;
        match read.map(String::from_utf8) {
            Ok(Ok(text)) => Ended::Done(json!({ "size": text.len(), "text": text })),
            Ok(Err(_)) => Ended::Done(thrown("FILE_NOT_TEXT", format!("{path} is not UTF-8 text"))),
            Err(e) => e,
        }
    }

    async fn copy(&self, alias: &str, req: &Value) -> Ended {
        let (to, from) = (req["path"].as_str().unwrap_or(""), req["from"]["path"].as_str().unwrap_or(""));
        let source = req["from"]["target"].as_str().unwrap_or("");
        let part = format!("{to}.part-{}", self.run_id);
        let part = part.as_str();
        let begin = match self.file(source, |d| async move { d.node.stat(from, true).await }).await {
            Ok(s) => s,
            Err(e) => return e,
        };
        if begin.size > COPY_MAX {
            return Ended::Done(thrown("FILE_TOO_LARGE", format!("{from} is {} bytes: at most {COPY_MAX} are copied", begin.size)));
        }
        let mut offset = 0u64;
        while offset < begin.size || offset == 0 {
            let want = begin.size - offset;
            let data = if want == 0 {
                Vec::new()
            } else {
                match self.file(source, |d| async move { let n = want.min(d.node.limits().max_chunk_bytes); d.node.read_range(from, offset, n).await }).await {
                    Ok(r) if r.file_size == begin.size && !r.data.is_empty() => r.data,
                    Ok(_) => return Ended::Done(thrown("FILE_FAILED", format!("{from} changed while it was copied"))),
                    Err(e) => return e,
                }
            };
            let bytes = data.as_slice();
            let mode = |first: bool| if first { (WholeWriteMode::Replace, None) } else { (WholeWriteMode::Append, Some(offset)) };
            let wrote = self
                .file(alias, |d| async move {
                    let (mode, expected_size) = mode(offset == 0);
                    d.node.write_chunk(part, WriteChunk { mode, expected_size, expected_hash: None, data: bytes }).await
                })
                .await;
            if let Err(e) = wrote {
                return e;
            }
            offset += data.len() as u64;
            if begin.size == 0 {
                break;
            }
        }
        let landed = match self.file(alias, |d| async move { d.node.stat(part, true).await }).await {
            Ok(s) => s,
            Err(e) => return e,
        };
        if landed.size != begin.size || begin.hash.is_none() || landed.hash != begin.hash {
            let _ = self.file(alias, |d| async move { d.node.remove(part).await }).await;
            return Ended::Done(thrown("FILE_FAILED", format!("the copy of {from} does not match it")));
        }
        match self.file(alias, |d| async move { d.node.rename(part, to, true).await }).await {
            Ok(()) => Ended::Done(json!({ "size": begin.size, "digest": begin.hash })),
            Err(e) => e,
        }
    }
}

enum Reached {
    Lost(String),
    Stopped,
}

fn unknown(detail: impl Into<String>) -> Value {
    failure("OUTCOME_UNKNOWN", detail)
}

fn trimmed(mut result: Value) -> Value {
    while result.to_string().len() > RESULT_MAX {
        let long = ["stdout", "stderr"].into_iter().max_by_key(|k| result[*k].as_str().map_or(0, str::len)).unwrap_or("stdout");
        let Some(t) = result[long].as_str().filter(|t| !t.is_empty()) else { break };
        let from = (t.len().div_ceil(2)..=t.len()).find(|i| t.is_char_boundary(*i)).unwrap_or(t.len());
        result[long] = json!(t[from..]);
        result["truncated"] = json!(true);
    }
    result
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
            (_, Some(b)) => std::fs::write(path, base64::engine::general_purpose::STANDARD.decode(b).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?)?,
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
