pub mod files;
pub mod computer;
pub mod executor;
pub mod node;
pub mod ssh;

use crate::exec_tracking::unresolved_reason;
use buckyos_api::AiToolCall;
use crate::llm_bash::{
    exec_dir_for, new_run_binding_slot, read_exit_file, read_file_tail, BashRunOutput,
    BashRunRequest, BashRunner, BashTarget, LocalProcessBashRunner, RunBinding, RunBindingSlot,
    OUTPUT_TAIL_BYTES, TOOL_SHELL,
};
use crate::xllm::{EffectiveTools, LoopModel, ToolsConfig, XllmDeps, XllmError, XllmToolManager};
use crate::{AgentToolError, SessionRuntimeContext};
use async_trait::async_trait;
use files::{FileBackend, LocalFileBackend};
use llm_context::deps::{ToolCallCtx, ToolManager};
use crate::prompt_engine::{
    PromptExec, PromptExecOutput, PromptExecRequest, RenderError, ValueLoader,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

type Result<T> = std::result::Result<T, XllmError>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuntimeConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workdir: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_ssh: Option<SshConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_node: Option<RemoteNodeConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<computer::NativeComputerConfig>,
    /// Written by sessions of earlier releases into the configuration a Run
    /// keeps (read again on resume); ignored.
    #[serde(default, skip_serializing)]
    pub baseline: Option<buckyos_api::RuntimeBaseline>,
    /// How long a tool call waits for the task its work became before it
    /// returns "still running, task X" (default 25 s, at most 30 min). A
    /// budget at least the `shell` timeout makes `shell` wait for its
    /// command to finish. Policy, not identity: `runtime_id` ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_wait_ms: Option<u64>,
}

/// Target of a `remote_node` runtime: the Node Executor of `node_did`, logged
/// in under `profile_id`. Endpoint and credentials come from the host.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoteNodeConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_did: Option<String>,
    /// A standalone executor (form B) instead of a node: the connector
    /// routes by this id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
}

impl RemoteNodeConfig {
    /// What the connector is asked to connect to: the node's DID, or the
    /// executor's id.
    pub fn connect_target(&self) -> Option<&str> {
        self.node_did.as_deref().or(self.executor_id.as_deref()).filter(|t| !t.is_empty())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SshConfig {
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
}

impl RuntimeConfig {
    pub fn kind(&self) -> &str {
        self.kind.as_deref().unwrap_or("native")
    }

    /// The in-call wait budget for tasks (see `task_wait_ms`).
    pub fn task_wait_ms(&self) -> u64 {
        self.task_wait_ms
            .unwrap_or(crate::task_model::DEFAULT_TASK_WAIT_MS)
            .clamp(1, crate::task_model::MAX_IN_TOOL_WAIT_MS)
    }
    pub fn validate(&self, complete: bool) -> Result<()> {
        let bad = |reason: String| XllmError::Config {
            file: ".llm_context".into(),
            field: "runtime".into(),
            reason,
        };
        match self.kind() {
            "native" | "remote_ssh" | "remote_node" => {}
            "container" | "container_host" | "http_proxy_runtime" => {
                return Err(XllmError::Capability(format!(
                    "runtime `{}` is planned but not implemented",
                    self.kind()
                )))
            }
            "site" => {
                return Err(XllmError::Capability(
                    "runtime `site` is built by a website with the TypeScript xllm runtime; this executor does not provide it".into(),
                ))
            }
            kind => return Err(bad(format!("unknown runtime kind `{kind}`"))),
        }
        if self.remote_ssh.is_some() && self.kind() != "remote_ssh" && self.kind.is_some() {
            return Err(bad(
                "remote_ssh connection block requires kind: remote_ssh".into()
            ));
        }
        if self.remote_node.is_some() && self.kind() != "remote_node" && self.kind.is_some() {
            return Err(bad(
                "remote_node connection block requires kind: remote_node".into()
            ));
        }
        if let Some(computer) = &self.computer {
            if self.kind() != "native" || computer.node_did.is_empty() || computer.profile_id.is_empty()
                || !Path::new(&computer.endpoint).is_absolute() {
                return Err(bad("computer requires a native runtime, absolute local IPC endpoint, node DID and profile".into()));
            }
        }
        for (k, v) in &self.env {
            if !valid_env_key(k) || v.contains('\0') {
                return Err(bad(format!("invalid env key or value `{k}`")));
            }
        }
        if self.id.as_ref().is_some_and(|id| id.trim().is_empty()) {
            return Err(bad("id cannot be empty".into()));
        }
        if self.task_wait_ms == Some(0) {
            return Err(bad("task_wait_ms must be positive".into()));
        }
        if complete {
            if self.remote_ssh.is_some() && self.kind() != "remote_ssh"
                || self.remote_node.is_some() && self.kind() != "remote_node"
            {
                return Err(bad("connection block does not match runtime kind".into()));
            }
            match self.kind() {
                "remote_ssh" => {
                    let s = self
                        .remote_ssh
                        .as_ref()
                        .ok_or_else(|| bad("remote_ssh.host is required".into()))?;
                    for val in [s.host.as_deref(), s.user.as_deref()].into_iter().flatten() {
                        if val.is_empty()
                            || val.starts_with('-')
                            || val.chars().any(|c| c.is_whitespace() || c.is_control())
                        {
                            return Err(bad("invalid SSH host/user".into()));
                        }
                    }
                    if s.host.is_none() || s.port == Some(0) {
                        return Err(bad(
                            "remote_ssh.host is required; port must be nonzero".into()
                        ));
                    }
                    let cwd = self.workdir.as_deref().unwrap_or("");
                    if !cwd.starts_with('/') || cwd.contains('\0') {
                        return Err(bad(
                            "remote_ssh requires an explicit absolute remote workdir".into(),
                        ));
                    }
                }
                "remote_node" => {
                    let n = self
                        .remote_node
                        .as_ref()
                        .ok_or_else(|| bad("remote_node.node_did is required".into()))?;
                    let profile = n.profile_id.as_deref().unwrap_or("");
                    match (
                        n.node_did.as_deref().filter(|d| !d.is_empty()),
                        n.executor_id.as_deref().filter(|e| !e.is_empty()),
                    ) {
                        (Some(did), None) => {
                            if !did.starts_with("did:") || did.chars().any(|c| c.is_whitespace()) {
                                return Err(bad("remote_node.node_did must be a device DID".into()));
                            }
                        }
                        (None, Some(executor_id)) => {
                            if executor_id.chars().any(|c| c.is_whitespace() || c.is_control()) {
                                return Err(bad("remote_node.executor_id is invalid".into()));
                            }
                        }
                        _ => {
                            return Err(bad(
                                "remote_node takes either node_did (a node) or executor_id (a device)".into(),
                            ))
                        }
                    }
                    if !buckyos_api::is_valid_profile_id(profile) {
                        return Err(bad("remote_node.profile_id is required".into()));
                    }
                    let cwd = self.workdir.as_deref().unwrap_or("");
                    if !buckyos_api::is_absolute_node_path(cwd) {
                        return Err(bad(
                            "remote_node requires an explicit absolute workdir on the node".into(),
                        ));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    /// Whether the workdir names a path on another machine.
    pub fn is_remote(&self) -> bool {
        matches!(self.kind(), "remote_ssh" | "remote_node")
    }
    pub fn resolve_paths(&mut self, source: &Path) {
        if self.kind.is_some() && !self.is_remote() {
            if let Some(p) = &mut self.workdir {
                *p = crate::xllm::resolve_config_path(p, source)
                    .display()
                    .to_string();
            }
        }
        if let Some(s) = &mut self.remote_ssh {
            if let Some(p) = &mut s.identity_file {
                *p = crate::xllm::resolve_config_path(p, source)
                    .display()
                    .to_string();
            }
        }
    }
    pub fn merge_over(&mut self, other: &Self) {
        if other.kind.is_some() && other.kind() != self.kind() {
            *self = Self::default();
        }
        if other.kind.is_some() {
            self.kind = other.kind.clone();
        }
        if other.id.is_some() {
            self.id = other.id.clone();
        }
        if other.workdir.is_some() {
            self.workdir = other.workdir.clone();
        }
        if other.computer.is_some() {
            self.computer = other.computer.clone();
        }
        if other.task_wait_ms.is_some() {
            self.task_wait_ms = other.task_wait_ms;
        }
        self.env.extend(other.env.clone());
        if let Some(n) = &other.remote_node {
            let b = self.remote_node.get_or_insert_with(Default::default);
            if n.node_did.is_some() {
                b.node_did = n.node_did.clone();
                b.executor_id = None;
            }
            if n.executor_id.is_some() {
                b.executor_id = n.executor_id.clone();
                b.node_did = None;
            }
            if n.profile_id.is_some() {
                b.profile_id = n.profile_id.clone();
            }
        }
        if let Some(s) = &other.remote_ssh {
            let b = self.remote_ssh.get_or_insert_with(Default::default);
            if s.host.is_some() {
                b.host = s.host.clone();
            }
            if s.user.is_some() {
                b.user = s.user.clone();
            }
            if s.port.is_some() {
                b.port = s.port;
            }
            if s.identity_file.is_some() {
                b.identity_file = s.identity_file.clone();
            }
        }
    }
}

pub fn valid_env_key(k: &str) -> bool {
    let mut c = k.chars();
    c.next()
        .is_some_and(|x| x.is_ascii_alphabetic() || x == '_')
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
}

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Capabilities {
    pub tools: BTreeMap<String, String>,
    pub network: bool,
    pub os: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuntimeDescriptor {
    pub runtime_id: String,
    pub kind: String,
    pub host: Option<String>,
    pub target: Value,
    pub workdir: String,
    pub capabilities: Capabilities,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeInfo {
    pub id: String,
    pub kind: String,
    pub os: String,
    pub arch: String,
    pub hostname: String,
    pub shell: String,
    pub cwd: String,
    pub tools: Vec<String>,
    pub current_time: String,
    pub timezone: String,
    pub target: Value,
    /// `linux`, `macos` or `windows` (whatever `os` the probe reported).
    #[serde(default)]
    pub platform: String,
    /// The shell's program name (`bash`, `sh`, `pwsh`, `powershell`, …): the
    /// syntax commands are written in.
    #[serde(default)]
    pub shell_kind: String,
}

impl RuntimeInfo {
    /// Fill the fields derived from the probe.
    pub fn with_derived(mut self) -> Self {
        self.platform = match self.os.to_ascii_lowercase().as_str() {
            "darwin" | "macos" => "macos".into(),
            os => os.into(),
        };
        self.shell_kind = self
            .shell
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE")
            .to_ascii_lowercase();
        self
    }

    pub fn template_values(&self) -> BTreeMap<String, String> {
        let v = serde_json::to_value(self).expect("runtime info");
        v.as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    v.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string()),
                )
            })
            .collect()
    }
}

#[derive(Clone)]
pub struct RuntimeOpenCtx {
    pub workdir: PathBuf,
    pub run_id: String,
    pub loop_model: LoopModel,
    pub sources: BTreeMap<String, String>,
    pub env: BTreeMap<String, String>,
    pub path_prefix: Vec<PathBuf>,
    /// The run the opened tools belong to; bound once the run id and its
    /// directory are known (`XllmToolManager::bind_run`). Execution
    /// directories of `shell` commands derive from it.
    pub run: RunBindingSlot,
}

impl RuntimeOpenCtx {
    pub fn new(workdir: &Path, run_id: &str, loop_model: LoopModel) -> Self {
        Self {
            workdir: workdir.into(),
            run_id: run_id.into(),
            loop_model,
            sources: BTreeMap::new(),
            env: BTreeMap::new(),
            path_prefix: Vec::new(),
            run: new_run_binding_slot(),
        }
    }
}

#[async_trait]
pub trait AgentRuntime: Send + Sync {
    fn descriptor(&self) -> &RuntimeDescriptor;
    fn config(&self) -> RuntimeConfig;
    async fn info(&self) -> Result<RuntimeInfo>;
    async fn open(
        &self,
        ctx: &RuntimeOpenCtx,
        tools: &ToolsConfig,
        deps: &XllmDeps,
    ) -> Result<(EffectiveTools, XllmToolManager)>;

    /// The account of a call a previous executor may have started, given
    /// to the model when the call's result cannot be found and the tool is
    /// not idempotent (freeze TODO F12): no process is verified or stopped.
    /// For `shell` the runtime reads the execution directory of
    /// `(run, call_id)` — exit code and output tail when the command ended,
    /// "may still be running" and where to look otherwise.
    async fn describe_interrupted(&self, run: &RunBinding, call: &AiToolCall) -> String;
}

#[async_trait]
pub trait Sandbox: ToolManager {
    fn workdir(&self) -> &str;
    fn env_check(&self) -> Value;
    async fn exec(
        &self,
        request: BashRunRequest,
        ctx: &SessionRuntimeContext,
    ) -> std::result::Result<BashRunOutput, AgentToolError>;
}

struct OpenedRuntime {
    config: RuntimeConfig,
    descriptor: RuntimeDescriptor,
    info: RuntimeInfo,
    files: Arc<dyn FileBackend>,
    ssh: Option<Arc<ssh::SshTransport>>,
    base_path: String,
}

pub struct Runtime {
    config: RuntimeConfig,
    provisional: RuntimeDescriptor,
    opened: tokio::sync::OnceCell<OpenedRuntime>,
}
pub type NativeRuntime = Runtime;

/// What a finished `shell` command's execution directory says.
pub(crate) struct ExecDirFacts {
    pub exit_code: Option<i32>,
    pub stdout_tail: String,
    pub stderr_tail: String,
    pub exists: bool,
    /// When the command was written there (local directories only).
    pub started_at_ms: Option<u64>,
}

pub(crate) fn read_exec_dir(dir: &Path) -> ExecDirFacts {
    ExecDirFacts {
        exit_code: read_exit_file(dir),
        stdout_tail: read_file_tail(&dir.join("stdout"), OUTPUT_TAIL_BYTES),
        stderr_tail: read_file_tail(&dir.join("stderr"), OUTPUT_TAIL_BYTES),
        exists: dir.is_dir(),
        started_at_ms: std::fs::metadata(dir.join("command"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64),
    }
}

fn shell_command_of(call: &AiToolCall) -> String {
    call.args
        .get("command")
        .and_then(Value::as_str)
        .map(|c| {
            let one = c.split_whitespace().collect::<Vec<_>>().join(" ");
            if one.chars().count() > 160 {
                format!("{}…", one.chars().take(160).collect::<String>())
            } else {
                one
            }
        })
        .unwrap_or_default()
}

fn tails(facts: &ExecDirFacts) -> String {
    let mut s = String::new();
    if !facts.stdout_tail.trim().is_empty() {
        s.push_str("\n--- stdout (tail) ---\n");
        s.push_str(facts.stdout_tail.trim_end());
    }
    if !facts.stderr_tail.trim().is_empty() {
        s.push_str("\n--- stderr (tail) ---\n");
        s.push_str(facts.stderr_tail.trim_end());
    }
    s
}

fn started_text(facts: Option<&ExecDirFacts>) -> String {
    match facts.and_then(|f| f.started_at_ms) {
        Some(at) => {
            let elapsed = crate::now_ms().saturating_sub(at);
            format!(
                "started {} ago (at {} ms since epoch)",
                crate::llm_bash::fmt_elapsed(elapsed),
                at
            )
        }
        None => "start time unknown".to_string(),
    }
}

/// Text for an interrupted `shell` call, by runtime kind (§3.2).
pub(crate) fn interrupted_shell_text(
    kind: &str,
    target: &str,
    call: &AiToolCall,
    facts: Option<&ExecDirFacts>,
    location: &str,
) -> String {
    let command = shell_command_of(call);
    let started = started_text(facts);
    if let Some(f) = facts {
        if let Some(code) = f.exit_code {
            return format!(
                "shell ({kind}): the previous executor exited while `{command}` was running ({started}). The command has since ended with exit code {code} (read from {location}); its result was never returned, so review it before deciding whether to repeat anything.{}",
                tails(f)
            );
        }
    }
    match kind {
        "remote_ssh" => match facts {
            Some(f) if f.exists => format!(
                "shell ({kind}): the previous executor exited while `{command}` was running on `{target}` ({started}). No exit was recorded, so the command may still be running there; its output and `exit` file are in {location}. Check before repeating it.{}",
                tails(f)
            ),
            _ => format!(
                "shell ({kind}): the previous executor exited while `{command}` was running on `{target}` ({started}). The remote execution directory {location} could not be read (host unreachable or directory missing); the command may have completed or may still be running. Check the host before repeating it."
            ),
        },
        _ => format!(
            "shell ({kind}): the previous executor exited while `{command}` was running ({started}). The command may have partly executed; it usually ended together with the executor, but not necessarily (e.g. after kill -9 it may still be running). Background processes it started are unaffected. Check the actual state before repeating it.{}",
            facts.map(tails).unwrap_or_default()
        ),
    }
}

/// Names the local execution environment where the hostname is not a stable
/// identity (an app container gets a new one every time it is recreated).
pub const HOST_ID_ENV: &str = "AGENT_TOOL_HOST_ID";

pub fn native_host_id() -> String {
    let host_id = std::env::var(HOST_ID_ENV).ok();
    if host_id.as_deref().is_some_and(|v| !v.trim().is_empty()) {
        return native_host_id_from(host_id.as_deref(), None, None, None);
    }
    let etc_hostname = std::fs::read_to_string("/etc/hostname").ok();
    let hostname_env = match etc_hostname {
        Some(_) => None,
        None => std::env::var("HOSTNAME").ok(),
    };
    let machine_id = std::fs::read_to_string("/etc/machine-id").ok();
    native_host_id_from(
        None,
        etc_hostname.as_deref(),
        hostname_env.as_deref(),
        machine_id.as_deref(),
    )
}

/// [`native_host_id`] from what it reads: `AGENT_TOOL_HOST_ID`,
/// `/etc/hostname`, `HOSTNAME` (when the file is unreadable) and
/// `/etc/machine-id` (`None`: unset / unreadable).
pub fn native_host_id_from(
    host_id_env: Option<&str>,
    etc_hostname: Option<&str>,
    hostname_env: Option<&str>,
    machine_id: Option<&str>,
) -> String {
    if let Some(id) = host_id_env.filter(|v| !v.trim().is_empty()) {
        return format!("host:{}:", id.trim());
    }
    let host = etc_hostname.or(hostname_env).unwrap_or("unknown");
    format!(
        "host:{}:{}",
        host.trim(),
        machine_id.unwrap_or_default().trim()
    )
}

/// The target of a native runtime: the host and the probed user id.
pub fn native_target(host_id: &str, uid: &str) -> Value {
    json!({ "host": host_id, "uid": uid })
}

/// The configured `runtime.id`, else `<kind>:` + the first 24 hex of the
/// blake3 of the target's JSON text.
pub fn derive_runtime_id(configured: Option<&str>, kind: &str, target: &Value) -> String {
    configured.map(str::to_string).unwrap_or_else(|| {
        format!(
            "{kind}:{}",
            &blake3::hash(target.to_string().as_bytes()).to_hex()[..24]
        )
    })
}

/// The descriptor of an opened runtime (`info` is the probed environment).
pub fn runtime_descriptor(
    runtime_id: String,
    kind: String,
    target: Value,
    info: &RuntimeInfo,
) -> RuntimeDescriptor {
    RuntimeDescriptor {
        runtime_id,
        kind,
        host: target
            .get("host")
            .and_then(Value::as_str)
            .map(str::to_string),
        target,
        workdir: info.cwd.clone(),
        capabilities: Capabilities {
            os: info.os.clone(),
            network: true,
            tools: info
                .tools
                .iter()
                .map(|s| (s.clone(), "available".into()))
                .collect(),
        },
    }
}

impl Runtime {
    pub fn local(id: &str, _provider: &str) -> Self {
        Self::from_config(RuntimeConfig {
            id: Some(id.into()),
            ..Default::default()
        })
    }
    pub fn from_config(config: RuntimeConfig) -> Self {
        let provisional = RuntimeDescriptor {
            runtime_id: config.id.clone().unwrap_or_default(),
            kind: config.kind().into(),
            host: Some(native_host_id()),
            target: Value::Null,
            workdir: config.workdir.clone().unwrap_or_default(),
            capabilities: Capabilities::default(),
        };
        Self {
            config,
            provisional,
            opened: tokio::sync::OnceCell::new(),
        }
    }
    async fn initialize(&self, fallback: &Path) -> Result<&OpenedRuntime> {
        self.opened
            .get_or_try_init(|| async {
                self.config.validate(true)?;
                let mut config = self.config.clone();
                let kind = config.kind().to_string();
                config.kind = Some(kind.clone());
                let cwd = config
                    .workdir
                    .clone()
                    .unwrap_or_else(|| fallback.display().to_string());
                let (info, target, files, ssh, base_path) = if kind == "remote_ssh" {
                    let transport = Arc::new(
                        ssh::SshTransport::connect(config.remote_ssh.as_ref().unwrap()).await?,
                    );
                    let probe = transport.probe(&cwd, &config.env).await?;
                    let target = transport.target(&probe);
                    let info = probe.info.clone();
                    let base_path = probe.path.clone();
                    let transport = Arc::new(transport.with_identity(probe.identity.clone()));
                    transport.verify_sftp().await?;
                    (
                        info,
                        target,
                        transport.clone() as Arc<dyn FileBackend>,
                        Some(transport),
                        base_path,
                    )
                } else {
                    let cwd = PathBuf::from(&cwd)
                        .canonicalize()
                        .map_err(|e| XllmError::Capability(format!("runtime cwd {cwd}: {e}")))?;
                    if !cwd.is_dir() {
                        return Err(XllmError::Capability(
                            "runtime workdir must be a directory".into(),
                        ));
                    }
                    let probe = ssh::local_probe(&cwd, &config.env).await?;
                    let target = native_target(&native_host_id(), &probe.identity.uid);
                    (
                        probe.info,
                        target,
                        Arc::new(LocalFileBackend) as Arc<dyn FileBackend>,
                        None,
                        probe.path,
                    )
                };
                let id = derive_runtime_id(config.id.as_deref(), &kind, &target);
                let mut info = info.with_derived();
                info.id = id.clone();
                info.kind = kind.clone();
                info.target = target.clone();
                config.id = Some(id.clone());
                config.workdir = Some(info.cwd.clone());
                let descriptor = runtime_descriptor(id, kind, target, &info);
                Ok(OpenedRuntime {
                    config,
                    descriptor,
                    info,
                    files,
                    ssh,
                    base_path,
                })
            })
            .await
    }
}

#[async_trait]
impl AgentRuntime for Runtime {
    fn descriptor(&self) -> &RuntimeDescriptor {
        self.opened
            .get()
            .map(|s| &s.descriptor)
            .unwrap_or(&self.provisional)
    }
    fn config(&self) -> RuntimeConfig {
        self.opened
            .get()
            .map(|s| s.config.clone())
            .unwrap_or_else(|| self.config.clone())
    }
    async fn info(&self) -> Result<RuntimeInfo> {
        let state = self.initialize(&std::env::current_dir()?).await?;
        let probe = if let Some(ssh) = &state.ssh {
            ssh.probe(&state.info.cwd, &state.config.env).await?
        } else {
            ssh::local_probe(Path::new(&state.info.cwd), &state.config.env).await?
        };
        if let Some(ssh) = &state.ssh {
            ssh.verify_identity(&probe.identity)
                .map_err(|e| XllmError::RuntimeMismatch(e.to_string()))?;
        }
        let mut info = state.info.clone();
        info.current_time = probe.info.current_time;
        info.timezone = probe.info.timezone;
        Ok(info)
    }
    async fn open(
        &self,
        ctx: &RuntimeOpenCtx,
        tools: &ToolsConfig,
        deps: &XllmDeps,
    ) -> Result<(EffectiveTools, XllmToolManager)> {
        RuntimeConfig {
            env: ctx.env.clone(),
            ..Default::default()
        }
        .validate(false)?;
        let s = self.initialize(&ctx.workdir).await?;
        let mut env = s.config.env.clone();
        env.extend(ctx.env.clone());
        let mut path = ctx
            .path_prefix
            .iter()
            .map(|p| {
                if s.config.kind() == "native" {
                    crate::llm_bash::native_shell_path(p)
                } else {
                    p.display().to_string()
                }
            })
            .collect::<Vec<_>>();
        path.push(
            env.get("PATH")
                .cloned()
                .unwrap_or_else(|| s.base_path.clone()),
        );
        let separator = if cfg!(windows) && s.config.kind() == "native" {
            ";"
        } else {
            ":"
        };
        env.insert("PATH".into(), path.join(separator));
        let runner: Arc<dyn BashRunner> = if let Some(ssh) = &s.ssh {
            if !ctx.path_prefix.is_empty() {
                return Err(XllmError::Capability(
                    "remote Session helper deployment is not available".into(),
                ));
            }
            Arc::new(ssh::SshBashRunner::new(ssh.clone(), env, ctx.run.clone()))
        } else {
            Arc::new(
                LocalProcessBashRunner::new()
                    .with_path_layers(ctx.path_prefix.clone())
                    .with_env(env.into_iter().collect())
                    .with_run_binding(ctx.run.clone()),
            )
        };
        let (mut effective, mut manager) = crate::xllm::build_runtime_toolset(
            tools,
            ctx.sources.clone(),
            ctx.loop_model,
            Path::new(&s.info.cwd),
            &ctx.run_id,
            deps,
            runner.clone(),
            s.files.clone(),
            &s.descriptor,
            ctx.run.clone(),
            self.config.task_wait_ms(),
        )
        .await?;
        if effective.exec_enabled && s.config.kind() == "native" {
            if let Some(config) = self.config.computer.as_ref().filter(|c| c.access != buckyos_api::ComputerAccess::None) {
                let tool = manager.register(computer::tool(config.clone(), ctx.run.clone(), deps.node_executor.clone()), "runtime:computer")?;
                if effective.tools2actions { effective.actions.push(tool); } else { effective.native.push(tool); }
            }
        }
        let mut info = self.info().await?;
        info.tools.extend(effective.all_names());
        info.tools.sort();
        info.tools.dedup();
        info.tools.truncate(32);
        manager.set_runtime(runner, s.descriptor.clone(), info);
        Ok((effective, manager))
    }
    async fn describe_interrupted(&self, run: &RunBinding, call: &AiToolCall) -> String {
        if call.name != TOOL_SHELL {
            return unresolved_reason(&call.name);
        }
        let kind = self.descriptor().kind.clone();
        let opened = self.opened.get();
        if kind == "remote_ssh" {
            let target = self
                .config()
                .remote_ssh
                .as_ref()
                .and_then(|s| s.host.clone())
                .unwrap_or_default();
            let Some(ssh) = opened.and_then(|o| o.ssh.clone()) else {
                return interrupted_shell_text(&kind, &target, call, None, "(remote, not opened)");
            };
            let dir = ssh.remote_exec_dir(&run.run_id, &call.call_id);
            let facts = ssh.read_exec_dir(&dir).await;
            return interrupted_shell_text(&kind, &target, call, facts.as_ref(), &dir);
        }
        match exec_dir_for(run.run_dir.as_deref(), Some(&call.call_id)) {
            Some(dir) => {
                let facts = read_exec_dir(&dir);
                interrupted_shell_text(&kind, "", call, Some(&facts), &dir.display().to_string())
            }
            None => interrupted_shell_text(&kind, "", call, None, "(no execution directory)"),
        }
    }
}

pub struct RuntimeRegistry;
impl RuntimeRegistry {
    pub fn from_config(config: &RuntimeConfig) -> Result<Arc<dyn AgentRuntime>> {
        config.validate(true)?;
        if config.kind() == node::REMOTE_NODE_KIND {
            return Err(XllmError::Capability(
                "runtime `remote_node` needs a host that provides a Node Executor connector".into(),
            ));
        }
        Ok(Arc::new(Runtime::from_config(config.clone())))
    }

    /// Like `from_config`, with the host-provided Node Executor connector.
    pub fn from_config_with(config: &RuntimeConfig, deps: &XllmDeps) -> Result<Arc<dyn AgentRuntime>> {
        if config.kind() == node::REMOTE_NODE_KIND {
            config.validate(true)?;
            let connector = deps.node_executor.clone().ok_or_else(|| {
                XllmError::Capability(
                    "runtime `remote_node` needs a host that provides a Node Executor connector".into(),
                )
            })?;
            return Ok(Arc::new(node::RemoteNodeRuntime::new(config.clone(), connector)));
        }
        Self::from_config(config)
    }
}

pub async fn open_runtime(
    config: &RuntimeConfig,
    ctx: &RuntimeOpenCtx,
    tools: &ToolsConfig,
    deps: &XllmDeps,
) -> Result<(Arc<dyn AgentRuntime>, EffectiveTools, XllmToolManager)> {
    config.validate(true)?;
    let runtime = match &deps.runtime {
        Some(r) => r.clone(),
        None => RuntimeRegistry::from_config_with(config, deps)?,
    };
    if deps.runtime.is_some() {
        let provided = runtime.config();
        let mut expected = provided.clone();
        expected.merge_over(config);
        if expected != provided {
            return Err(XllmError::RuntimeMismatch(
                "injected runtime does not match effective configuration".into(),
            ));
        }
    }
    let (tools, manager) = runtime.open(ctx, tools, deps).await?;
    Ok((runtime, tools, manager))
}

pub struct SandboxPromptExec {
    pub sandbox: Arc<dyn Sandbox>,
    pub context: SessionRuntimeContext,
}
impl std::fmt::Debug for SandboxPromptExec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxPromptExec")
            .field("workdir", &self.sandbox.workdir())
            .finish()
    }
}
#[async_trait]
impl PromptExec for SandboxPromptExec {
    async fn exec(&self, req: PromptExecRequest) -> std::result::Result<PromptExecOutput, String> {
        let command = req.command.clone();
        let out = self
            .sandbox
            .exec(
                BashRunRequest {
                    command: req.command,
                    cwd: self.sandbox.workdir().into(),
                    timeout_ms: req.timeout.as_millis().max(1) as u64,
                    max_output_bytes: req.max_output_bytes,
                    env: Vec::new(),
                    target: BashTarget::Local,
                    call_id: None,
                },
                &self.context,
            )
            .await
            .map_err(|e| e.to_string())?;
        log::info!(
            "template exec command={command:?} duration_ms={} exit_code={}",
            out.duration_ms,
            out.exit_code
        );
        Ok(PromptExecOutput {
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            timed_out: out.timed_out,
        })
    }
}

pub struct RuntimeValueLoader(pub RuntimeInfo);
#[async_trait]
impl ValueLoader for RuntimeValueLoader {
    async fn load(&self, expr: &str) -> std::result::Result<Option<Value>, RenderError> {
        Ok(expr
            .trim_start_matches('$')
            .strip_prefix("runtime.")
            .and_then(|k| serde_json::to_value(&self.0).ok()?.get(k).cloned()))
    }
}

/// What was fetched of a remote stream of `total` bytes: its start and its
/// end, or all of it in `head`.
#[derive(Default)]
pub(crate) struct Excerpt {
    pub head: Vec<u8>,
    pub tail: Vec<u8>,
    pub total: usize,
}

impl Excerpt {
    /// How many bytes to fetch from the start and from the end of a stream
    /// of `size` bytes to show `max` of it.
    pub(crate) fn parts(size: usize, max: usize) -> (usize, usize) {
        if size <= max {
            (size, 0)
        } else {
            (max / 4, max - max / 4)
        }
    }

    pub(crate) fn append(&mut self, text: &str) {
        let end = if self.tail.is_empty() { &mut self.head } else { &mut self.tail };
        end.extend_from_slice(text.as_bytes());
        self.total += text.len();
    }

    fn shown(&self, max: usize, source: Option<&str>) -> (String, bool) {
        let mut c = crate::llm_bash::OutputCollector::new(max.max(16));
        c.push(&self.head);
        c.skip(self.total.saturating_sub(self.head.len() + self.tail.len()));
        c.push(&self.tail);
        (c.render(source), c.is_truncated())
    }
}

/// A remote command's result: `max` bytes of both streams together are
/// shown, a cut stream says how much was left out and, with `sources`,
/// which remote files hold it all.
pub(crate) fn output(
    exit_code: i32,
    stdout: Excerpt,
    stderr: Excerpt,
    max: usize,
    timed_out: bool,
    elapsed: std::time::Duration,
    engine: &str,
    cwd: PathBuf,
    sources: Option<(&str, &str)>,
) -> BashRunOutput {
    let (out_max, err_max) = crate::llm_bash::stream_shares(stdout.total, stderr.total, max);
    let (out, out_cut) = stdout.shown(out_max, sources.map(|s| s.0));
    let (err, err_cut) = stderr.shown(err_max, sources.map(|s| s.1));
    let mut combined = out.clone();
    if !err.is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&err);
    }
    BashRunOutput {
        exit_code,
        stdout: out,
        stderr: err,
        output: combined,
        output_truncated: out_cut || err_cut,
        timed_out,
        duration_ms: elapsed.as_millis() as u64,
        engine: engine.into(),
        cwd,
    }
}

tokio::task_local! {
    /// Call id of the tool call running in this task (names the `shell`
    /// execution directory, keys task ids).
    pub static CURRENT_TOOL_CALL: String;
    /// Interrupt / finish / deadline context of the tool call running in
    /// this task (`llm_context::ToolCallCtx`), set by the dispatcher.
    pub static CURRENT_TOOL_CTX: ToolCallCtx;
}

#[cfg(test)]
mod tests;
