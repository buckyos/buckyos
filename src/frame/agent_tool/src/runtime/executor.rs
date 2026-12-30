use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use buckyos_api::{
    agent_daemon_byte_stream, AgentDaemonOnlineTarget, AgentDaemonStreamRoute, ExecutorChannel,
    ExecutorError, ExecutorErrorCode, ExecutorWriteMode, AGENT_EXECUTOR_REVOKED,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use super::node::{
    no_token, read_locator_checked, tool_error, NodeClient, NodeExecutorConnector, NodeIo, OperationLocator,
    RemoteOp, TokenFuture, SUBMIT_RETRY_WINDOW,
};
use crate::llm_bash::{RunBinding, RunBindingSlot};
use crate::{AgentTool, AgentToolError, ToolCtx, TypedTool, TypedToolHandle};

#[derive(Debug, Clone, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExecutorTarget {
    pub executor_id: String,
    /// Ignored: the current connection is looked up.
    #[serde(default)]
    #[schemars(skip)]
    pub generation: u64,
    pub profile_id: String,
    pub store_id: String,
}

impl PartialEq for ExecutorTarget {
    fn eq(&self, other: &Self) -> bool {
        self.executor_id == other.executor_id && self.profile_id == other.profile_id && self.store_id == other.store_id
    }
}

pub struct ExecutorDirectory {
    token: Arc<dyn Fn() -> TokenFuture + Send + Sync>,
    /// The connection of each executor as last listed.
    generations: Mutex<HashMap<String, u64>>,
}

/// The process's BuckyOS runtime. The `agent-session` command has none until
/// something needs the Zone.
async fn zone_runtime() -> Result<&'static buckyos_api::BuckyOSRuntime, String> {
    crate::xllm::ensure_buckyos_runtime().await.map_err(|e| format!("BuckyOS runtime unavailable: {e}"))?;
    buckyos_api::get_buckyos_api_runtime().map_err(|e| e.to_string())
}

impl ExecutorDirectory {
    pub fn from_buckyos_runtime() -> Arc<Self> {
        Arc::new(Self {
            token: Arc::new(|| Box::pin(async { Ok(zone_runtime().await?.get_session_token().await) })),
            generations: Mutex::new(HashMap::new()),
        })
    }

    async fn endpoint(&self) -> Result<String, String> {
        zone_runtime()
            .await?
            .get_zone_service_url("control-panel", false)
            .await
            .map_err(|e| e.to_string())
    }

    async fn call(&self, method: &str, params: Value, token: String) -> Result<Value, ExecutorError> {
        let rpc = kRPC::kRPC::new_with_timeout_secs(&self.endpoint().await.map_err(offline)?, Some(token), 15);
        rpc.call(method, params).await.map_err(|e| match e.detail() {
            Some(detail) if detail.code == AGENT_EXECUTOR_REVOKED => {
                ExecutorError::new(ExecutorErrorCode::Disabled, detail.message.clone())
            }
            _ => offline(e),
        })
    }

    pub async fn list(&self) -> Result<Vec<AgentDaemonOnlineTarget>, String> {
        let response = self
            .call("executor.online.list", json!({}), (self.token)().await?)
            .await
            .map_err(|e| e.message)?;
        let online: Vec<AgentDaemonOnlineTarget> =
            serde_json::from_value(response.get("executors").cloned().unwrap_or(Value::Null))
                .map_err(|e| e.to_string())?;
        *self.generations.lock().unwrap() =
            online.iter().map(|target| (target.executor_id.clone(), target.generation)).collect();
        Ok(online)
    }

    pub fn connector(self: &Arc<Self>, target: ExecutorTarget) -> Result<Arc<WssExecutorConnector>, String> {
        if target.executor_id.is_empty() || target.profile_id.is_empty() || target.store_id.is_empty() {
            return Err("executor target requires executor_id, profile_id and store_id".into());
        }
        Ok(Arc::new(WssExecutorConnector {
            directory: self.clone(),
            target,
        }))
    }
}

fn offline(message: impl ToString) -> ExecutorError {
    ExecutorError::new(ExecutorErrorCode::Unavailable, message.to_string())
}

fn route_url(control_panel: &str, path: &str) -> Option<reqwest::Url> {
    let mut url = reqwest::Url::parse(control_panel).ok()?;
    let scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return None,
    };
    url.set_scheme(scheme).ok()?;
    url.set_path(path);
    url.set_query(None);
    Some(url)
}

pub struct WssExecutorConnector {
    directory: Arc<ExecutorDirectory>,
    target: ExecutorTarget,
}

impl WssExecutorConnector {
    async fn stream(&self, generation: u64, token: String) -> Result<Box<dyn NodeIo>, ExecutorError> {
        let value = self.directory.call("executor.stream.open", json!({
            "executor_id": self.target.executor_id, "generation": generation, "profile_id": self.target.profile_id,
        }), token).await?;
        let route: AgentDaemonStreamRoute = serde_json::from_value(value).map_err(offline)?;
        if route.executor_id != self.target.executor_id
            || route.generation != generation
            || route.profile_id != self.target.profile_id
            || route.expires_at_ms <= crate::now_ms()
        {
            return Err(offline("stale executor route"));
        }
        let path = reqwest::Url::parse(&route.ws_url)
            .map_err(|_| offline("invalid route URL"))?
            .path()
            .to_string();
        let url = route_url(&self.directory.endpoint().await.map_err(offline)?, &path)
            .ok_or_else(|| offline("invalid control-panel URL"))?;
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| offline("invalid route URL"))?;
        request.headers_mut().insert(
            "Authorization",
            format!("Bearer {}", route.ticket)
                .parse()
                .map_err(|_| offline("invalid route ticket"))?,
        );
        let (socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .map_err(|_| offline("executor WSS connection failed"))?;
        Ok(Box::new(agent_daemon_byte_stream(socket)))
    }

    /// The executor's connection as listed now; 0 while it is not listed.
    async fn generation(&self) -> Result<u64, ExecutorError> {
        let online = self.directory.list().await.map_err(offline)?;
        match online.iter().find(|t| t.executor_id == self.target.executor_id) {
            Some(t) if t.store_id != self.target.store_id => Err(ExecutorError::new(
                ExecutorErrorCode::StoreMismatch,
                format!(
                    "the executor's operation ledger changed ({} → {}); earlier operations cannot be resumed",
                    self.target.store_id, t.store_id
                ),
            )),
            Some(t) => Ok(t.generation),
            None => Ok(0),
        }
    }
}

#[async_trait]
impl NodeExecutorConnector for WssExecutorConnector {
    async fn connect(&self, executor_id: &str) -> std::io::Result<Box<dyn NodeIo>> {
        self.open(executor_id).await.map(|(stream, _)| stream).map_err(|e| std::io::Error::other(e.message))
    }

    async fn session_token(&self) -> Result<String, String> {
        (self.directory.token)().await
    }

    /// The daemon checks that the login token is the one its stream was
    /// asked for with, so both come from here. The last known connection is
    /// tried first, then the one listed now.
    async fn open(&self, executor_id: &str) -> Result<(Box<dyn NodeIo>, String), ExecutorError> {
        if executor_id != self.target.executor_id {
            return Err(ExecutorError::new(ExecutorErrorCode::Conflict, "executor target mismatch"));
        }
        let known = self.directory.generations.lock().unwrap().get(executor_id).copied();
        if let Some(generation) = known {
            let token = self.session_token().await.map_err(no_token)?;
            match self.stream(generation, token.clone()).await {
                Ok(stream) => return Ok((stream, token)),
                Err(e) if e.code != ExecutorErrorCode::Unavailable => return Err(e),
                Err(_) => {}
            }
        }
        let generation = self.generation().await?;
        let token = self.session_token().await.map_err(no_token)?;
        Ok((self.stream(generation, token.clone()).await?, token))
    }

    fn executor_target(&self) -> Option<ExecutorTarget> {
        Some(self.target.clone())
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExecutorListArgs {}

pub struct ExecutorListTool {
    directory: Arc<ExecutorDirectory>,
}

#[async_trait]
impl TypedTool for ExecutorListTool {
    type Args = ExecutorListArgs;
    type Output = Value;
    fn name(&self) -> &str {
        "executor_list"
    }
    fn description(&self) -> &str {
        "List authorized online executors with their profiles, ledger (store_id) and actual capabilities. A device that is offline now is not listed; what it accepted keeps running."
    }
    fn build_output(&self, output: &Self::Output) -> Option<String> {
        Some(output.to_string())
    }

    async fn execute(
        &self,
        _ctx: &ToolCtx<'_>,
        _args: Self::Args,
    ) -> Result<Value, AgentToolError> {
        Ok(json!({"executors": self.directory.list().await.map_err(AgentToolError::ExecFailed)?}))
    }
}

/// Most commands one call hands over.
const MAX_GROUP: usize = 8;

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ExecutorCommands {
    One(String),
    Group(Vec<String>),
}

impl ExecutorCommands {
    fn list(&self) -> &[String] {
        match self {
            Self::One(cmd) => std::slice::from_ref(cmd),
            Self::Group(cmds) => cmds,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExecutorAction {
    Describe {
        workdir: Option<String>,
    },
    Exec {
        /// One command, or up to 8 that run independently and at the same time.
        cmd: ExecutorCommands,
        cwd: String,
        #[serde(default)]
        env: BTreeMap<String, String>,
        timeout_ms: u64,
    },
    Read {
        path: String,
    },
    Write {
        path: String,
        content: String,
    },
    Edit {
        path: String,
        old_string: String,
        new_string: String,
    },
    Query {
        operation_call_id: String,
        /// Only this command of a group, counted from 1.
        index: Option<usize>,
        /// Also read `stdout`, `stderr` or `content`; a group needs `index`.
        channel: Option<String>,
        #[serde(default)]
        offset: u64,
        /// Wait this long (at most 30000) for the operations to end.
        #[serde(default)]
        wait_ms: u64,
    },
    Cancel {
        operation_call_id: String,
        /// Only this command of a group, counted from 1.
        index: Option<usize>,
    },
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExecutorCallArgs {
    pub target: ExecutorTarget,
    pub action: ExecutorAction,
}

pub type ExecutorConnect =
    Arc<dyn Fn(ExecutorTarget) -> Result<Arc<dyn NodeExecutorConnector>, String> + Send + Sync>;

pub struct ExecutorCallTool {
    pub connect: ExecutorConnect,
    pub run: RunBindingSlot,
    /// Where operations are recorded: the directory of an Agent Session;
    /// `None`: the run's.
    pub records: Option<PathBuf>,
}

/// The id a call's operations are found by. A `call_id` only names a call
/// within its run; this one is unique in a Session.
fn operation_call_id(run_id: &str, call_id: &str) -> String {
    format!("x-{}", &blake3::hash(format!("{run_id}\n{call_id}").as_bytes()).to_hex()[..20])
}

/// The record of the `index`th operation of a call.
fn member(id: &str, index: usize) -> String {
    if index == 1 { id.to_string() } else { format!("{id}-{index}") }
}

fn recorded(directory: &Path, id: &str) -> Result<Vec<OperationLocator>, AgentToolError> {
    let mut group = Vec::new();
    while let Some(locator) = read_locator_checked(directory, &member(id, group.len() + 1))? {
        group.push(locator);
    }
    if group.is_empty() {
        return Err(AgentToolError::InvalidArgs(format!("no operation `{id}` is recorded here")));
    }
    Ok(group)
}

fn report(id: &str, operations: Vec<Value>) -> Value {
    let running = operations.iter().filter(|op| matches!(op["status"]["state"].as_str(), Some("starting" | "running"))).count();
    let unknown = operations.iter().filter(|op| op["delivery"] == "unknown").count();
    json!({"operation_call_id": id, "all_ended": running + unknown == 0, "operations": operations})
}

#[async_trait]
impl TypedTool for ExecutorCallTool {
    type Args = ExecutorCallArgs;
    type Output = Value;
    fn name(&self) -> &str {
        "executor_call"
    }
    fn description(&self) -> &str {
        "Hand a command, a group of up to 8 independent commands, or a file operation to an explicit online executor without moving this Agent session. What was sent is recorded first: query and cancel take the returned operation_call_id in any later turn, with the same target. An accepted command keeps running, and its exit code and output are kept for 7 days, whether or not the network holds; no need to wait for it. `not_delivered`: it did not run. Delivery `unknown`: query it, never run it again blindly. Commands of a group start together in no order: chain ordered steps in one command (`a && b`). A command runs in its own shell for at most 1 hour. Longer jobs, complete output and tmux: skill `buckyos_admin`, references/executors.md. Linux UI is unsupported."
    }
    fn build_output(&self, output: &Self::Output) -> Option<String> {
        Some(output.to_string())
    }

    async fn execute(&self, _ctx: &ToolCtx<'_>, args: Self::Args) -> Result<Value, AgentToolError> {
        let binding = self.run.lock().unwrap().clone().ok_or_else(|| {
            AgentToolError::ExecFailed("Executor tools require a bound persistent run".into())
        })?;
        let run_dir = binding.run_dir.as_ref().ok_or_else(|| {
            AgentToolError::ExecFailed("Executor tools require a persistent run directory".into())
        })?;
        let records = self.records.as_ref().unwrap_or(run_dir);
        let client = NodeClient::new(
            (self.connect)(args.target.clone()).map_err(AgentToolError::InvalidArgs)?,
            &args.target.executor_id,
            &args.target.profile_id,
            "executor_tool",
            Arc::new(Mutex::new(Some(RunBinding { run_id: binding.run_id.clone(), run_dir: Some(records.clone()) }))),
            &binding.run_id,
            Some(args.target.store_id.clone()),
        );
        let group = |id: &str, index: Option<usize>| -> Result<Vec<(usize, OperationLocator)>, AgentToolError> {
            let group = recorded(records, id)?;
            if group.iter().any(|locator| locator.executor_target.as_ref() != Some(&args.target)) {
                return Err(AgentToolError::InvalidArgs(
                    "Operation belongs to another executor, profile or ledger".into(),
                ));
            }
            let size = group.len();
            let chosen: Vec<_> = (1..).zip(group).filter(|(i, _)| index.is_none_or(|index| index == *i)).collect();
            if chosen.is_empty() {
                return Err(AgentToolError::InvalidArgs(format!("`{id}` has {size} operations, counted from 1")));
            }
            Ok(chosen)
        };
        let ops: Vec<RemoteOp> = match &args.action {
            ExecutorAction::Describe { workdir } => {
                return Ok(json!(client.describe(workdir.clone()).await.map_err(tool_error)?));
            }
            ExecutorAction::Cancel { operation_call_id: id, index } => {
                let mut operations = Vec::new();
                for (index, locator) in group(id, *index)? {
                    operations.push(match client.cancel(&locator.op_id).await {
                        Ok(status) => json!({"index": index, "status": status}),
                        Err(e) => unanswered(index, e)?,
                    });
                }
                return Ok(report(id, operations));
            }
            ExecutorAction::Query { operation_call_id: id, index, channel, offset, wait_ms } => {
                let channel = match channel.as_deref() {
                    None => None,
                    Some("stdout") => Some(ExecutorChannel::Stdout),
                    Some("stderr") => Some(ExecutorChannel::Stderr),
                    Some("content") => Some(ExecutorChannel::Content),
                    _ => return Err(AgentToolError::InvalidArgs("Invalid result channel".into())),
                };
                let group = group(id, *index)?;
                if channel.is_some() && group.len() > 1 {
                    return Err(AgentToolError::InvalidArgs(format!(
                        "`{id}` has {} operations: name one with `index` to read its output", group.len()
                    )));
                }
                let deadline = Instant::now() + Duration::from_millis((*wait_ms).min(30_000));
                let mut operations = Vec::new();
                for (index, locator) in group {
                    let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
                    operations.push(match client.query(&locator.op_id, channel, *offset, left).await {
                        Ok((status, None)) => json!({"index": index, "status": status}),
                        Ok((status, Some((bytes, eof)))) => json!({"index": index, "status": status,
                            "content": {"text": String::from_utf8_lossy(&bytes), "eof": eof}}),
                        Err(e) => unanswered(index, e)?,
                    });
                }
                return Ok(report(id, operations));
            }
            ExecutorAction::Exec { cmd, cwd, env, timeout_ms } => {
                let commands = cmd.list();
                if commands.is_empty() || commands.len() > MAX_GROUP {
                    return Err(AgentToolError::InvalidArgs(format!("`cmd` takes 1 to {MAX_GROUP} commands")));
                }
                commands.iter().map(|cmd| RemoteOp::Exec { cmd: cmd.as_str().into(), cwd, env, timeout_ms: *timeout_ms }).collect()
            }
            ExecutorAction::Read { path } => vec![RemoteOp::Read { path }],
            ExecutorAction::Write { path, content } => vec![RemoteOp::Write {
                path,
                mode: ExecutorWriteMode::Replace,
                expected_size: None,
                expected_hash: None,
                content: content.as_bytes(),
            }],
            ExecutorAction::Edit { path, old_string, new_string } => {
                vec![RemoteOp::Edit { path, old: old_string, new: new_string }]
            }
        };
        let call_id = super::CURRENT_TOOL_CALL
            .try_with(Clone::clone)
            .map_err(|_| {
                AgentToolError::ExecFailed("Executor tools require a tool call id".into())
            })?;
        let id = operation_call_id(&binding.run_id, &call_id);
        let mut locators = Vec::new();
        for (index, op) in (1..).zip(&ops) {
            locators.push(client.locator(&member(&id, index), op).await?);
        }
        let deadline = Instant::now() + SUBMIT_RETRY_WINDOW;
        let mut operations = Vec::new();
        let mut undelivered = Vec::new();
        for ((index, op), locator) in (1..).zip(&ops).zip(&locators) {
            operations.push(match client.submit_until(locator, op, deadline).await {
                Ok(status) => json!({"index": index, "status": status}),
                Err(e) if e.effect_unknown => json!({"index": index, "delivery": "unknown", "error": e.message}),
                Err(e) => {
                    let operation = json!({"index": index, "delivery": "not_delivered", "error": e.message});
                    undelivered.push(e);
                    operation
                }
            });
        }
        if undelivered.len() == ops.len() {
            let mut e = undelivered.swap_remove(0);
            e.message = format!("nothing was delivered: {}", e.message);
            return Err(tool_error(e));
        }
        Ok(report(&id, operations))
    }
}

/// An operation the executor could not tell about, or the error that ends
/// the whole answer.
fn unanswered(index: usize, e: ExecutorError) -> Result<Value, AgentToolError> {
    match e.code {
        ExecutorErrorCode::NotFound => Ok(json!({"index": index, "delivery": "not_delivered",
            "error": "the executor has no record of it: it did not run, or its record was deleted after the retention period"})),
        ExecutorErrorCode::ResultExpired => Ok(json!({"index": index, "error": e.message})),
        ExecutorErrorCode::Unavailable => Err(AgentToolError::ExecFailed(format!(
            "{}. What the executor accepted keeps running and its results are kept: query again later", e.message
        ))),
        _ => Err(tool_error(e)),
    }
}

pub fn executor_tools(run: RunBindingSlot, records: Option<PathBuf>) -> Vec<Arc<dyn AgentTool>> {
    let directory = ExecutorDirectory::from_buckyos_runtime();
    vec![
        Arc::new(TypedToolHandle::new(ExecutorListTool {
            directory: directory.clone(),
        })),
        Arc::new(TypedToolHandle::new(ExecutorCallTool {
            connect: Arc::new(move |target| Ok(directory.connector(target)?)),
            run,
            records,
        })),
    ]
}

#[cfg(test)]
mod tests {
    use super::route_url;

    #[test]
    fn the_stream_route_goes_to_the_agents_own_control_panel_origin() {
        let path = "/kapi/control-panel/executor/route/abc";
        assert_eq!(
            route_url("http://host.docker.internal:4020/kapi/control-panel", path).unwrap().as_str(),
            "ws://host.docker.internal:4020/kapi/control-panel/executor/route/abc"
        );
        assert_eq!(
            route_url("https://test.buckyos.io/kapi/control-panel?x=1", path).unwrap().as_str(),
            "wss://test.buckyos.io/kapi/control-panel/executor/route/abc"
        );
        assert!(route_url("file:///kapi/control-panel", path).is_none());
    }
}
