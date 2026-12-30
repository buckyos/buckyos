//! Operation manager: admission, the serial control gate, execution and
//! terminal publication (doc §7.3–7.5).

use std::collections::{BTreeMap, HashMap};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use buckyos_api::{
    ComputerExecutionState, ComputerFeedbackState, ComputerResult,
    executor_content_hash, executor_request_digest, ExecutorChannel, ExecutorChunk, ExecutorCommand, ExecutorError,
    ExecutorErrorCode, ExecutorFileResult, ExecutorLimits, ExecutorOpKind, ExecutorOpResult,
    ExecutorOpSpec, ExecutorOpState, ExecutorOpStatus, ExecutorOutputSummary, ExecutorProfile,
    ExecutorRunAs, EXECUTOR_MAX_QUERY_BYTES, EXECUTOR_MAX_QUERY_WAIT_MS,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{broadcast, watch};

use crate::now_ms;
use crate::spawn::{aiws_command, run_file_job, shell_command, spawn_process, FileJobOutcome, WorkerLauncher};
use crate::store::{Dedupe, OpBudget, OpIdentity, OpRequestRecord, Store, STORE_SCHEMA_VERSION};
use crate::worker::{managed_aiws_profile, WorkerJob, WorkerRequest};

const DRAIN_GRACE: Duration = Duration::from_millis(500);
const PUSH_CHUNK: usize = 16 * 1024;
#[cfg(target_os = "macos")]
const DEFAULT_LANG: &str = "en_US.UTF-8";
#[cfg(all(unix, not(target_os = "macos")))]
const DEFAULT_LANG: &str = "C.UTF-8";
/// Tool PATH when the profile sets none; the node's `bin/agent-tools` is
/// prepended separately. macOS covers both Homebrew prefixes, since a
/// LaunchAgent never sees a login shell's PATH.
#[cfg(target_os = "macos")]
const DEFAULT_TOOL_PATH: &str = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";
#[cfg(all(unix, not(target_os = "macos")))]
const DEFAULT_TOOL_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
/// Host variables a Windows shell needs that a profile normally leaves out;
/// the profile's own values win. Identity and control-side variables are
/// never copied.
#[cfg(windows)]
const WINDOWS_HOST_ENV: [&str; 25] = [
    "PATH",
    "PATHEXT",
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "USERNAME",
    "USERDOMAIN",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "CommonProgramFiles",
    "CommonProgramFiles(x86)",
    "PUBLIC",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelReason {
    Client,
    Revoked,
    AuthExpired,
    Storage,
}

#[derive(Debug, Clone)]
pub enum OpEvent {
    Started {
        key: String,
        op_id: String,
        pid: u32,
    },
    Output {
        key: String,
        op_id: String,
        channel: ExecutorChannel,
        offset: u64,
        data: Arc<Vec<u8>>,
    },
    Finished {
        key: String,
        op_id: String,
        result: ExecutorOpResult,
    },
}

/// Everything an admitted operation needs, fixed at admission.
#[derive(Debug, Clone)]
pub struct OpContext {
    pub profile: ExecutorProfile,
    pub limits: ExecutorLimits,
    pub auth_generation: u64,
    pub admission_generation: u64,
    pub auth_deadline_ms: u64,
}

pub struct ActiveOp {
    pub key: String,
    pub identity: OpIdentity,
    pub kind: ExecutorOpKind,
    pub profile: ExecutorProfile,
    pub requires_capture: bool,
    auth_deadline_ms: u64,
    cancel: watch::Sender<Option<CancelReason>>,
    progress: watch::Sender<u64>,
    spawned: Mutex<bool>,
}

impl ActiveOp {
    fn bump(&self) {
        self.progress.send_modify(|v| *v += 1);
    }

    pub fn is_computer(&self) -> bool {
        matches!(self.kind, ExecutorOpKind::ComputerInspect | ExecutorOpKind::ComputerObserve | ExecutorOpKind::ComputerAct)
    }
}

pub struct OpsManager {
    store: Arc<Store>,
    launcher: WorkerLauncher,
    shell: PathBuf,
    server_epoch: String,
    identity: crate::spawn::HostIdentity,
    accepting: AtomicBool,
    admission_generation: AtomicU64,
    active: Mutex<HashMap<String, Arc<ActiveOp>>>,
    gate: tokio::sync::Mutex<()>,
    path_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    events: broadcast::Sender<OpEvent>,
    computer: crate::computer::SharedComputerDriver,
    executor_id: String,
    /// Host directories searched first by every command (the host's agent
    /// tool directory).
    path_prefix: Vec<PathBuf>,
    aiws_tool: Option<Arc<crate::aiws::InstalledProvider>>,
}

fn err(code: ExecutorErrorCode, msg: impl Into<String>) -> ExecutorError {
    ExecutorError::new(code, msg)
}

fn internal(e: impl std::fmt::Display) -> ExecutorError {
    err(ExecutorErrorCode::Internal, e.to_string())
}

fn validate_spec(spec: &ExecutorOpSpec, limits: &ExecutorLimits) -> Result<(), ExecutorError> {
    let abs = |p: &str| -> Result<(), ExecutorError> {
        if !crate::is_host_absolute(p) {
            return Err(err(
                ExecutorErrorCode::InvalidArgument,
                format!("path `{p}` must be absolute"),
            ));
        }
        Ok(())
    };
    match spec {
        ExecutorOpSpec::AiwsJob { execution_timeout_ms, .. } => {
            if *execution_timeout_ms == 0 {
                return Err(err(ExecutorErrorCode::InvalidArgument, "AIWS job timeout must be positive"));
            }
        }
        ExecutorOpSpec::Computer { request } => request.validate().map_err(|msg| err(ExecutorErrorCode::InvalidArgument, msg))?,
        ExecutorOpSpec::Exec {
            cmd,
            cwd,
            env_overrides,
            execution_timeout_ms,
        } => {
            match cmd {
                ExecutorCommand::Shell(script) => {
                    if script.trim().is_empty() || script.contains('\0') {
                        return Err(err(ExecutorErrorCode::InvalidArgument, "cmd is empty or contains NUL"));
                    }
                }
                ExecutorCommand::Program { program, args, max_output_bytes } => {
                    if program.trim().is_empty() || program.contains('\0') || args.iter().any(|arg| arg.contains('\0')) {
                        return Err(err(ExecutorErrorCode::InvalidArgument, "invalid program or argument"));
                    }
                    if *max_output_bytes == 0 {
                        return Err(err(ExecutorErrorCode::InvalidArgument, "max_output_bytes is 0"));
                    }
                    #[cfg(windows)]
                    if Path::new(program).extension().and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
                    {
                        return Err(err(ExecutorErrorCode::InvalidArgument, "batch files require a command interpreter"));
                    }
                }
            }
            abs(cwd)?;
            for (k, v) in env_overrides {
                if k.is_empty()
                    || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || buckyos_api::is_forbidden_env_name(k)
                    || v.contains('\0')
                {
                    return Err(err(
                        ExecutorErrorCode::InvalidArgument,
                        format!("env override `{k}` is not allowed"),
                    ));
                }
            }
            if execution_timeout_ms == &Some(0) {
                return Err(err(ExecutorErrorCode::InvalidArgument, "execution_timeout_ms is 0"));
            }
        }
        ExecutorOpSpec::Read { path, length, .. } => {
            abs(path)?;
            if length.unwrap_or(0) > limits.max_file_bytes {
                return Err(err(ExecutorErrorCode::InvalidArgument, "length exceeds max_file_bytes"));
            }
        }
        ExecutorOpSpec::Write {
            path,
            content_length,
            ..
        } => {
            abs(path)?;
            if *content_length > limits.max_file_bytes {
                return Err(err(
                    ExecutorErrorCode::InvalidArgument,
                    "content_length exceeds max_file_bytes",
                ));
            }
        }
        ExecutorOpSpec::Edit { path, edits, .. } => {
            abs(path)?;
            if edits.is_empty() {
                return Err(err(ExecutorErrorCode::InvalidArgument, "edits is empty"));
            }
        }
        ExecutorOpSpec::Mkdir { path } | ExecutorOpSpec::Stat { path, .. } | ExecutorOpSpec::Remove { path } => abs(path)?,
        ExecutorOpSpec::Rename { from, to, .. } => {
            abs(from)?;
            abs(to)?;
            if from == to {
                return Err(err(ExecutorErrorCode::InvalidArgument, "rename source and destination are the same"));
            }
        }
    }
    Ok(())
}

pub struct SubmitOutcome {
    pub status: ExecutorOpStatus,
    pub duplicate: bool,
}

impl OpsManager {
    pub fn new(store: Arc<Store>, launcher: WorkerLauncher, shell: PathBuf, server_epoch: String, identity: crate::spawn::HostIdentity, computer: crate::computer::SharedComputerDriver, executor_id: String) -> Self {
        let (events, _) = broadcast::channel(1024);
        Self {
            store,
            launcher,
            shell,
            server_epoch,
            identity,
            accepting: AtomicBool::new(true),
            admission_generation: AtomicU64::new(1),
            active: Mutex::new(HashMap::new()),
            gate: tokio::sync::Mutex::new(()),
            path_locks: Mutex::new(HashMap::new()),
            events,
            computer,
            executor_id,
            path_prefix: Vec::new(),
            aiws_tool: None,
        }
    }

    pub fn with_tools(mut self, dirs: Vec<PathBuf>, aiws_tool: Option<crate::aiws::InstalledProvider>) -> Self {
        self.aiws_tool = aiws_tool.map(Arc::new);
        self.path_prefix = dirs;
        self
    }

    pub fn is_accepting(&self) -> bool {
        self.accepting.load(Ordering::SeqCst)
    }

    pub fn pause(&self) {
        self.accepting.store(false, Ordering::SeqCst);
        self.admission_generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn admission_generation(&self) -> u64 {
        self.admission_generation.load(Ordering::SeqCst)
    }

    pub fn fence_admission(&self) {
        let _active = self.active.lock().unwrap();
        self.admission_generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.accepting.store(true, Ordering::SeqCst);
    }

    pub fn active_count(&self) -> usize {
        self.active.lock().unwrap().len()
    }

    pub async fn wait_idle(&self, timeout: Duration) {
        let deadline = tokio::time::Instant::now() + timeout;
        while self.active_count() > 0 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<OpEvent> {
        self.events.subscribe()
    }

    /// Validate, dedupe, reserve a slot and space, persist `starting`, and
    /// only then start the work.
    pub async fn submit(
        self: &Arc<Self>,
        ctx: OpContext,
        identity: OpIdentity,
        spec: ExecutorOpSpec,
        upload: Option<(PathBuf, u64)>,
    ) -> Result<SubmitOutcome, ExecutorError> {
        validate_spec(&spec, &ctx.limits)?;
        let store_id = self.store.store_id().to_string();
        let key = identity.key_hash(&store_id);
        let call = identity.call_hash(&store_id);
        let digest = executor_request_digest(
            &identity.runtime_id,
            &identity.run_id,
            &identity.call_id,
            &identity.op_id,
            &spec,
        );
        if let Dedupe::Existing(k) = self.store.dedupe(&key, &call, &digest)? {
            if let Some((path, bytes)) = &upload {
                let _ = std::fs::remove_file(path);
                self.store.release(*bytes);
            }
            return Ok(SubmitOutcome {
                status: self.status(&k)?,
                duplicate: true,
            });
        }
        let budget = OpBudget::for_spec(&spec, &ctx.limits);
        let record = OpRequestRecord {
            schema_version: STORE_SCHEMA_VERSION,
            store_id,
            key_hash: key.clone(),
            call_hash: call,
            identity: identity.clone(),
            digest,
            reservation_bytes: Store::reservation_for(&spec, &budget),
            spec,
            accepted_at_ms: now_ms(),
            server_epoch: self.server_epoch.clone(),
            auth_generation: ctx.auth_generation,
            budget,
        };
        let (cancel, _) = watch::channel(None);
        let (progress, _) = watch::channel(0u64);
        let op = Arc::new(ActiveOp {
            key: key.clone(),
            identity,
            kind: record.spec.kind(),
            profile: ctx.profile.clone(),
            requires_capture: matches!(&record.spec, ExecutorOpSpec::Computer { request } if request.feedback().0 == buckyos_api::ComputerFeedback::After),
            auth_deadline_ms: ctx.auth_deadline_ms,
            cancel,
            progress,
            spawned: Mutex::new(false),
        });
        {
            let mut active = self.active.lock().unwrap();
            if !self.is_accepting() || ctx.admission_generation != self.admission_generation() {
                return Err(err(ExecutorErrorCode::Unavailable, "executor admission changed"));
            }
            if active.len() >= ctx.limits.max_concurrency as usize {
                return Err(err(ExecutorErrorCode::Busy, "no free execution slot"));
            }
            if active.contains_key(&key) {
                return Err(err(ExecutorErrorCode::Busy, "operation is being admitted"));
            }
            active.insert(key.clone(), op.clone());
        }
        let store = self.store.clone();
        let limits = ctx.limits.clone();
        let rec = record.clone();
        let admitted = tokio::task::spawn_blocking(move || {
            store.admit(&rec, &limits, upload.as_ref().map(|(p, n)| (p.as_path(), *n)))
        })
        .await
        .map_err(internal)
        .and_then(|r| r);
        match admitted {
            Ok(Dedupe::New) => {}
            Ok(Dedupe::Existing(k)) => {
                self.active.lock().unwrap().remove(&key);
                return Ok(SubmitOutcome {
                    status: self.status(&k)?,
                    duplicate: true,
                });
            }
            Err(e) => {
                self.active.lock().unwrap().remove(&key);
                return Err(e);
            }
        }
        let status = self.status(&key)?;
        let me = self.clone();
        tokio::spawn(async move {
            me.run(op, record).await;
        });
        Ok(SubmitOutcome {
            status,
            duplicate: false,
        })
    }

    /// Record the request, then let the running work observe it. The final
    /// state is whatever the confirmed exit says.
    pub async fn cancel(&self, key: &str, reason: CancelReason) -> Result<ExecutorOpStatus, ExecutorError> {
        let status = self.status(key)?;
        if status.state.is_terminal() {
            return Ok(status);
        }
        let _gate = self.gate.lock().await;
        let op = self.active.lock().unwrap().get(key).cloned();
        if let Some(op) = op {
            let store = self.store.clone();
            let k = key.to_string();
            let _ = tokio::task::spawn_blocking(move || {
                store.update_state(&k, |s| s.cancel_requested = true)
            })
            .await;
            op.cancel.send_if_modified(|v| {
                if v.is_none() {
                    *v = Some(reason);
                    true
                } else {
                    false
                }
            });
            op.bump();
        }
        self.status(key)
    }

    /// Cancel every active operation the predicate selects.
    pub async fn cancel_where(&self, reason: CancelReason, pred: impl Fn(&ActiveOp) -> bool) -> usize {
        let gate = self.gate.lock().await;
        let keys: Vec<String> = self
            .active
            .lock()
            .unwrap()
            .values()
            .filter(|op| pred(op))
            .map(|op| {
                op.cancel.send_if_modified(|value| {
                    if value.is_none() { *value = Some(reason); true } else { false }
                });
                op.key.clone()
            })
            .collect();
        drop(gate);
        for key in &keys {
            let _ = self.cancel(key, reason).await;
        }
        keys.len()
    }

    fn status(&self, key: &str) -> Result<ExecutorOpStatus, ExecutorError> {
        let status = self.store.status(key);
        let orphan = status.as_ref().is_ok_and(|status| {
            !status.state.is_terminal()
                && matches!(status.kind, ExecutorOpKind::ComputerInspect | ExecutorOpKind::ComputerObserve | ExecutorOpKind::ComputerAct)
                && !self.active.lock().unwrap().contains_key(key)
        });
        if orphan || status.is_err() {
            if let Ok(record) = self.store.read_request(key) {
                if let ExecutorOpSpec::Computer { request } = &record.spec {
                    if let Some(driver) = &self.computer {
                        driver.set_paused(true);
                        driver.invalidate();
                    }
                    if let Some(op) = self.active.lock().unwrap().get(key) {
                        op.cancel.send_replace(Some(CancelReason::Storage));
                    }
                    let state = self.store.read_state(key).ok();
                    return Ok(ExecutorOpStatus {
                        op_id: record.identity.op_id.clone(), kind: record.spec.kind(), state: ExecutorOpState::Unknown,
                        accepted_at_ms: record.accepted_at_ms, started_at_ms: state.as_ref().and_then(|s| s.started_at_ms),
                        cancel_requested: state.as_ref().is_some_and(|s| s.cancel_requested), pid: None, expired: false,
                        result: Some(Self::computer_result(ComputerResult::failed(
                            &record.identity.op_id, request.binding_id(), ComputerExecutionState::Unknown,
                            "execution_unknown", "no durable completion and no live operation; resource paused; never replay this operation",
                        ), None)),
                    });
                }
            }
        }
        status
    }

    pub async fn query(
        &self,
        key: &str,
        channel: Option<ExecutorChannel>,
        offset: u64,
        max_bytes: Option<u64>,
        wait_ms: Option<u64>,
    ) -> Result<(ExecutorOpStatus, Option<ExecutorChunk>), ExecutorError> {
        let mut status = self.status(key)?;
        let wait = wait_ms.unwrap_or(0).min(EXECUTOR_MAX_QUERY_WAIT_MS);
        if wait > 0 && !status.state.is_terminal() {
            let progress = self
                .active
                .lock()
                .unwrap()
                .get(key)
                .map(|op| op.progress.subscribe());
            if let Some(mut rx) = progress {
                let deadline = tokio::time::Instant::now() + Duration::from_millis(wait);
                loop {
                    let has_more = match channel {
                        Some(ch) => self.store.read_chunk(key, ch, offset, 1).map(|(d, _)| !d.is_empty()).unwrap_or(false),
                        None => false,
                    };
                    if has_more {
                        break;
                    }
                    tokio::select! {
                        changed = rx.changed() => if changed.is_err() { break; },
                        _ = tokio::time::sleep_until(deadline) => break,
                    }
                    status = self.status(key)?;
                    if status.state.is_terminal() {
                        break;
                    }
                }
                status = self.status(key)?;
            }
        }
        let Some(channel) = channel else {
            return Ok((status, None));
        };
        if status.expired {
            return Err(err(
                ExecutorErrorCode::ResultExpired,
                "the operation result was garbage collected",
            ));
        }
        let max = max_bytes
            .unwrap_or(EXECUTOR_MAX_QUERY_BYTES)
            .min(EXECUTOR_MAX_QUERY_BYTES);
        let (data, retained) = self.store.read_chunk(key, channel, offset, max)?;
        let summary = status.result.as_ref().and_then(|r| match channel {
            ExecutorChannel::Stdout => r.stdout.clone(),
            ExecutorChannel::Stderr => r.stderr.clone(),
            ExecutorChannel::Content => r.content.clone(),
            ExecutorChannel::Upload => None,
        });
        let next_offset = offset.max(0) + data.len() as u64;
        let truncated = summary.as_ref().map(|s| s.truncated).unwrap_or(false);
        let eof = status.state.is_terminal() && next_offset >= retained;
        use base64::Engine;
        Ok((
            status,
            Some(ExecutorChunk {
                channel,
                offset,
                next_offset,
                retained_from: 0,
                truncated,
                eof,
                data_b64: base64::engine::general_purpose::STANDARD.encode(&data),
            }),
        ))
    }

    async fn finish(&self, op: &ActiveOp, result: ExecutorOpResult) {
        let store = self.store.clone();
        let key = op.key.clone();
        let published = tokio::task::spawn_blocking(move || store.publish_result(&key, result)).await;
        let result = match published {
            Ok(Ok(r)) => Some(r),
            Ok(Err(e)) => {
                log::error!("executor: cannot publish result of {}: {e}", op.key);
                None
            }
            Err(e) => {
                log::error!("executor: publish task failed for {}: {e}", op.key);
                None
            }
        };
        if result.is_none() && op.is_computer() {
            if let Some(driver) = &self.computer {
                driver.set_paused(true);
                driver.invalidate();
            }
        }
        self.active.lock().unwrap().remove(&op.key);
        op.bump();
        if let Some(result) = result {
            let _ = self.events.send(OpEvent::Finished {
                key: op.key.clone(),
                op_id: op.identity.op_id.clone(),
                result,
            });
        }
    }

    fn failed(error: ExecutorError, state: ExecutorOpState) -> ExecutorOpResult {
        ExecutorOpResult {
            state,
            exit_code: None,
            signal: None,
            error: Some(error),
            stdout: None,
            stderr: None,
            content: None,
            file: None,
            computer: None,
            finished_at_ms: now_ms(),
        }
    }

    /// Under the gate: a cancel that arrived before the start makes the
    /// operation provably not executed.
    async fn cancelled_before_start(&self, op: &ActiveOp) -> bool {
        op.cancel.borrow().is_some()
    }

    async fn mark_running(&self, op: &ActiveOp, pid: Option<u32>) -> bool {
        let store = self.store.clone();
        let key = op.key.clone();
        let persisted = tokio::task::spawn_blocking(move || {
            store.update_state(&key, |s| {
                s.state = ExecutorOpState::Running;
                s.pid = pid;
                s.started_at_ms = Some(now_ms());
            })
        })
        .await;
        if !matches!(persisted, Ok(Ok(_))) { return false; }
        *op.spawned.lock().unwrap() = true;
        op.bump();
        if let Some(pid) = pid {
            let _ = self.events.send(OpEvent::Started {
                key: op.key.clone(),
                op_id: op.identity.op_id.clone(),
                pid,
            });
        }
        true
    }

    async fn run(self: Arc<Self>, op: Arc<ActiveOp>, record: OpRequestRecord) {
        let result = match &record.spec {
            ExecutorOpSpec::Exec { .. } | ExecutorOpSpec::AiwsJob { .. } => self.run_process(&op, &record).await,
            ExecutorOpSpec::Computer { .. } => self.run_computer(&op, &record).await,
            _ => self.run_file(&op, &record).await,
        };
        self.finish(&op, result).await;
    }

    async fn run_computer(&self, op: &Arc<ActiveOp>, record: &OpRequestRecord) -> ExecutorOpResult {
        let ExecutorOpSpec::Computer { request } = &record.spec else { unreachable!() };
        let unavailable = |code: &str, message: &str| ComputerResult::failed(
            &op.identity.op_id, request.binding_id(), ComputerExecutionState::NotStarted, code, message,
        );
        let Some(driver) = self.computer.as_ref().cloned() else {
            return Self::computer_result(unavailable("unsupported", "no computer driver is installed"), None);
        };
        let gate = self.gate.lock().await;
        if self.cancelled_before_start(op).await || !self.is_accepting() {
            return Self::computer_result(unavailable("cancelled", "cancelled before dispatch"), None);
        }
        if !self.mark_running(op, None).await {
            driver.set_paused(true);
            return Self::computer_result(unavailable("storage_failed", "could not persist dispatch intent"), None);
        }
        let remaining_auth = op.auth_deadline_ms.saturating_sub(crate::auth::suspend_clock_ms());
        let timeout = record.budget.execution_timeout_ms.min(remaining_auth);
        let cancellation = crate::ComputerCancellation {
            receiver: op.cancel.subscribe(),
            deadline: std::time::Instant::now() + Duration::from_millis(timeout),
            suspend_deadline_ms: crate::auth::suspend_clock_ms().saturating_add(timeout).min(op.auth_deadline_ms),
        };
        let context = crate::ComputerContext {
            actor: op.identity.actor.clone(),
            executor_id: self.executor_id.clone(),
            profile_id: op.identity.profile_id.clone(),
            store_id: record.store_id.clone(),
            server_epoch: self.server_epoch.clone(),
            auth_generation: record.auth_generation,
            auth_valid_until_ms: now_ms().saturating_add(remaining_auth),
            op_id: op.identity.op_id.clone(),
            execution_timeout_ms: timeout,
            max_image_bytes: record.budget.max_file_bytes as usize,
            cancellation,
        };
        let request = request.clone();
        let driver_task = driver.clone();
        let mut task = tokio::spawn(async move { driver_task.execute(context, request).await });
        drop(gate);
        let output = tokio::time::timeout(Duration::from_millis(timeout.saturating_add(1_000)), &mut task).await;
        let mut output = match output {
            Ok(Ok(output)) => output,
            _ => {
                driver.set_paused(true);
                driver.invalidate();
                task.abort();
                let request = match &record.spec { ExecutorOpSpec::Computer { request } => request, _ => unreachable!() };
                return Self::computer_result(ComputerResult::failed(
                    &op.identity.op_id, request.binding_id(), ComputerExecutionState::Unknown,
                    "execution_unknown", "computer driver did not confirm termination; resource paused; query the original operation",
                ), None);
            }
        };
        output.result.operation_id = op.identity.op_id.clone();
        if output.result.execution.state == ComputerExecutionState::Unknown {
            driver.set_paused(true);
            driver.invalidate();
        }
        let mut content = None;
        let mut png = output.png.take();
        if output.result.feedback.state == ComputerFeedbackState::Included {
            let invalid = match output.result.observation.as_ref() {
                None => Some("driver returned no observation"),
                Some(obs) if obs.screenshot.is_none() && obs.semantic.is_none() => Some("observation has neither a screenshot nor a semantic tree"),
                Some(obs) if obs.semantic.as_ref().is_some_and(|semantic| !semantic.within_limit()) => Some("semantic payload exceeds its size limit"),
                Some(obs) if obs.screenshot.is_some() != png.is_some() => Some("driver returned no screenshot"),
                Some(_) => None,
            };
            if let Some(message) = invalid {
                png = None;
                output.result.feedback.state = ComputerFeedbackState::Failed;
                output.result.observation = None;
                output.result.error = Some(buckyos_api::ComputerError { code: "feedback_failed".into(), message: message.into() });
            }
        }
        if let Some(png) = png {
            let valid = png.len() as u64 <= record.budget.max_file_bytes && png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() >= 24;
            let image_matches = output.result.observation.as_ref().and_then(|obs| obs.screenshot.as_ref()).is_some_and(|shot| {
                valid && shot.width == u32::from_be_bytes(png[16..20].try_into().unwrap())
                    && shot.height == u32::from_be_bytes(png[20..24].try_into().unwrap())
            });
            let path = self.store.op_dir(&op.key).join(ExecutorChannel::Content.as_str());
            let saved = if image_matches {
                let write = async {
                    let mut file = tokio::fs::File::create(&path).await?;
                    file.write_all(&png).await?;
                    file.sync_all().await
                };
                write.await.is_ok()
            } else { false };
            if saved {
                if let Some(shot) = output.result.observation.as_mut().and_then(|obs| obs.screenshot.as_mut()) {
                    shot.artifact_ref = format!("executor-content:{}:{}", record.store_id, op.identity.op_id);
                }
                content = Some(ExecutorOutputSummary {
                    total_bytes: png.len() as u64, retained_bytes: png.len() as u64,
                    truncated: false, hash: Some(executor_content_hash(&png)),
                });
            } else {
                let _ = tokio::fs::remove_file(&path).await;
                output.result.feedback.state = ComputerFeedbackState::Failed;
                output.result.observation = None;
                output.result.error = Some(buckyos_api::ComputerError {
                    code: "feedback_failed".into(), message: "screenshot is invalid, exceeds the image budget, or could not be persisted".into(),
                });
            }
        }
        Self::computer_result(output.result, content)
    }

    fn computer_result(mut result: ComputerResult, content: Option<ExecutorOutputSummary>) -> ExecutorOpResult {
        let state = match result.execution.state {
            ComputerExecutionState::Unknown => ExecutorOpState::Unknown,
            _ if result.error.as_ref().is_some_and(|e| e.code == "cancelled") => ExecutorOpState::Cancelled,
            _ if result.error.as_ref().is_some_and(|e| e.code == "timeout" || e.code.ends_with("_timeout")) => ExecutorOpState::TimedOut,
            ComputerExecutionState::Completed if result.error.is_none()
                && !matches!(result.feedback.state, ComputerFeedbackState::Pending | ComputerFeedbackState::Failed) => ExecutorOpState::Succeeded,
            _ => ExecutorOpState::Failed,
        };
        result.operation_state = match state {
            ExecutorOpState::Succeeded => buckyos_api::ComputerOperationState::Completed,
            ExecutorOpState::Cancelled => buckyos_api::ComputerOperationState::Cancelled,
            ExecutorOpState::Unknown => buckyos_api::ComputerOperationState::Unknown,
            _ => buckyos_api::ComputerOperationState::Failed,
        };
        let error = result.error.as_ref().map(|error| {
            let mut value = err(ExecutorErrorCode::Unavailable, format!("{}: {}", error.code, error.message));
            value.effect_unknown = result.execution.state == ComputerExecutionState::Unknown;
            value
        });
        ExecutorOpResult {
            state, exit_code: None, signal: None, error, stdout: None, stderr: None,
            content, file: None, computer: Some(result), finished_at_ms: now_ms(),
        }
    }

    fn base_env(&self, profile: &ExecutorProfile, overrides: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut env = profile.env.clone();
        for (k, v) in overrides {
            env.insert(k.clone(), v.clone());
        }
        #[cfg(unix)]
        {
            env.entry("PATH".into())
                .or_insert_with(|| DEFAULT_TOOL_PATH.into());
            env.entry("LANG".into()).or_insert_with(|| DEFAULT_LANG.into());
            if let Some((home, name)) = passwd_entry(profile.run_as.as_ref().map(|r| r.uid).unwrap_or(self.identity.uid)) {
                env.entry("HOME".into()).or_insert(home);
                env.entry("USER".into()).or_insert(name.clone());
                env.entry("LOGNAME".into()).or_insert(name);
            }
        }
        #[cfg(windows)]
        for name in WINDOWS_HOST_ENV {
            if env.keys().any(|k| k.eq_ignore_ascii_case(name)) {
                continue;
            }
            if let Ok(value) = std::env::var(name) {
                env.insert(name.to_string(), value);
            }
        }
        if !self.path_prefix.is_empty() {
            let key = env
                .keys()
                .find(|k| k.eq_ignore_ascii_case("PATH"))
                .cloned()
                .unwrap_or_else(|| "PATH".into());
            let rest = env.get(&key).map(std::env::split_paths).into_iter().flatten();
            if let Ok(joined) = std::env::join_paths(self.path_prefix.iter().cloned().chain(rest)) {
                env.insert(key, joined.to_string_lossy().to_string());
            }
        }
        env
    }

    async fn run_process(&self, op: &Arc<ActiveOp>, record: &OpRequestRecord) -> ExecutorOpResult {
        let (command, input, mut env, workdir) = match &record.spec {
            ExecutorOpSpec::Exec { cmd, cwd, env_overrides, .. } => {
                let (command, input) = match cmd {
                    ExecutorCommand::Shell(script) => (shell_command(&self.shell), script.as_bytes().to_vec()),
                    ExecutorCommand::Program { program, args, .. } => {
                        #[cfg(windows)]
                        let program = if program.contains(['/', '\\']) {
                            Path::new(cwd).join(program)
                        } else {
                            PathBuf::from(program)
                        };
                        let mut command = tokio::process::Command::new(program);
                        command.args(args);
                        (command, Vec::new())
                    }
                };
                (
                    command,
                    input,
                    self.base_env(&op.profile, env_overrides),
                    WorkerJob::ResolveDir { path: cwd.clone(), roots: op.profile.workdir_roots.clone() },
                )
            }
            ExecutorOpSpec::AiwsJob { job, .. } => {
                let Some(root) = op.profile.workdir_roots.first() else {
                    return Self::failed(internal("no workspace root"), ExecutorOpState::Failed)
                };
                let Some(tool) = self.aiws_tool.clone() else {
                    return Self::failed(internal("no installed AIWS provider"), ExecutorOpState::Failed)
                };
                let command = aiws_command(&tool.root);
                if !tokio::task::spawn_blocking(move || tool.unchanged()).await.unwrap_or(false) {
                    return Self::failed(err(ExecutorErrorCode::Capability, "installed AIWS provider changed"), ExecutorOpState::Failed);
                }
                let mut profile = op.profile.clone();
                profile.env.retain(|k, _| matches!(k.as_str(), "PATH" | "AIWS_ISOLATED" | "AIWS_JOB_KIND" | "AIWS_REPOS" | "AIWS_WORKSPACES"));
                let mut env = self.base_env(&profile, &BTreeMap::new());
                env.insert("DENO_NO_UPDATE_CHECK".into(), "1".into());
                (
                    command,
                    job.to_string().into_bytes(),
                    env,
                    WorkerJob::AiwsDir { root: root.clone(), artifacts: false },
                )
            }
            _ => unreachable!(),
        };
        let run_as = op.profile.run_as.clone();
        let cwd = match self.worker_job(op, run_as.as_ref(), &workdir, &[], 0).await {
            FileJobOutcome::Reply(reply, _) => match (reply.error, reply.path) {
                (None, Some(path)) => PathBuf::from(path),
                (Some(e), _) => return Self::failed(e, ExecutorOpState::Failed),
                _ => return Self::failed(internal("worker returned no cwd"), ExecutorOpState::Failed),
            },
            FileJobOutcome::SpawnFailed(e) | FileJobOutcome::Unknown(e) => {
                let state = if op.cancel.borrow().is_some() { ExecutorOpState::Cancelled } else { ExecutorOpState::Failed };
                return Self::failed(e, state)
            }
        };
        // The operation's own identity: a command that answers for its
        // call (an Agent's ask-user) finds it here.
        env.insert(buckyos_api::ENV_EXECUTOR_CALL_ID.into(), record.identity.call_id.clone());
        env.insert(buckyos_api::ENV_EXECUTOR_RUN_ID.into(), record.identity.run_id.clone());
        let gate = self.gate.lock().await;
        if self.cancelled_before_start(op).await {
            drop(gate);
            return Self::failed(
                err(ExecutorErrorCode::Unavailable, "cancelled before the command started"),
                ExecutorOpState::Cancelled,
            );
        }
        let direct = matches!(&record.spec, ExecutorOpSpec::Exec { cmd: ExecutorCommand::Program { .. }, .. });
        let mut process = match spawn_process(command, &self.identity, run_as.as_ref(), &cwd, &env, direct) {
            Ok(c) => c,
            Err(e) => {
                drop(gate);
                return Self::failed(
                    err(ExecutorErrorCode::Internal, format!("cannot start operation: {e}")),
                    ExecutorOpState::Failed,
                );
            }
        };
        let pid = process.pid();
        drop(gate);
        if !self.mark_running(op, Some(pid)).await {
            process.terminate().await;
            let _ = process.child.wait().await;
            return Self::failed(internal("failed to record process startup"), ExecutorOpState::Failed);
        }

        if let Some(mut stdin) = process.child.stdin.take() {
            tokio::spawn(async move {
                let _ = stdin.write_all(&input).await;
                let _ = stdin.shutdown().await;
            });
        }
        let dir = self.store.op_dir(&op.key);
        let (stop_tx, stop_rx) = watch::channel(false);
        let limit = record.budget.max_output_bytes;
        let storage_failed = Arc::new(Mutex::new(false));
        let mut collectors = Vec::new();
        for (channel, pipe) in [
            (ExecutorChannel::Stdout, process.child.stdout.take().map(Pipe::Out)),
            (ExecutorChannel::Stderr, process.child.stderr.take().map(Pipe::Err)),
        ] {
            let Some(pipe) = pipe else { continue };
            collectors.push(tokio::spawn(collect(
                pipe,
                dir.join(channel.as_str()),
                self.store.tmp_dir(),
                limit,
                !direct,
                channel,
                op.clone(),
                self.events.clone(),
                stop_rx.clone(),
                storage_failed.clone(),
            )));
        }

        let timeout = Duration::from_millis(record.budget.execution_timeout_ms.max(1));
        let mut cancel_rx = op.cancel.subscribe();
        let mut timed_out = false;
        let mut cancelled = *cancel_rx.borrow();
        if cancelled.is_some() {
            process.terminate().await;
        }
        let sleep = tokio::time::sleep(timeout);
        tokio::pin!(sleep);
        let status = loop {
            tokio::select! {
                status = process.child.wait() => break status,
                _ = &mut sleep, if !timed_out && cancelled.is_none() => {
                    timed_out = true;
                    process.terminate().await;
                }
                changed = cancel_rx.changed(), if cancelled.is_none() && !timed_out => {
                    if changed.is_err() { continue; }
                    let reason = *cancel_rx.borrow();
                    if let Some(reason) = reason {
                        cancelled = Some(reason);
                        process.terminate().await;
                    }
                }
            }
        };
        let drain_deadline = tokio::time::Instant::now() + DRAIN_GRACE;
        let mut summaries = Vec::new();
        for mut c in collectors {
            let joined = match tokio::time::timeout_at(drain_deadline, &mut c).await {
                Ok(r) => r,
                Err(_) => {
                    let _ = stop_tx.send(true);
                    c.await
                }
            };
            if let Ok(s) = joined {
                summaries.push(s);
            }
        }
        let stdout = summaries.iter().find(|s| s.0 == ExecutorChannel::Stdout).map(|s| s.1.clone());
        let stderr = summaries.iter().find(|s| s.0 == ExecutorChannel::Stderr).map(|s| s.1.clone());

        let (exit_code, signal) = match &status {
            Ok(s) => {
                #[cfg(unix)]
                let signal = {
                    use std::os::unix::process::ExitStatusExt;
                    s.signal()
                };
                #[cfg(not(unix))]
                let signal = None;
                (s.code(), signal)
            }
            Err(_) => (None, None),
        };
        let storage_failed = *storage_failed.lock().unwrap();
        let (state, error) = if storage_failed {
            (
                ExecutorOpState::Unknown,
                Some(err(ExecutorErrorCode::Internal, "output could not be persisted").unknown_effect()),
            )
        } else if let Err(e) = &status {
            (
                ExecutorOpState::Unknown,
                Some(err(ExecutorErrorCode::Internal, format!("wait failed: {e}")).unknown_effect()),
            )
        } else if timed_out {
            (
                ExecutorOpState::TimedOut,
                Some(err(ExecutorErrorCode::Unavailable, "execution timeout reached")),
            )
        } else if let Some(reason) = cancelled {
            (
                ExecutorOpState::Cancelled,
                Some(err(
                    ExecutorErrorCode::Unavailable,
                    format!("cancelled ({reason:?}); side effects already made are not rolled back"),
                )),
            )
        } else if exit_code == Some(0) {
            (ExecutorOpState::Succeeded, None)
        } else {
            (ExecutorOpState::Failed, None)
        };
        ExecutorOpResult {
            state,
            exit_code,
            signal,
            error,
            stdout,
            stderr,
            content: None,
            file: None,
            computer: None,
            finished_at_ms: now_ms(),
        }
    }

    async fn worker_job(&self, op: &ActiveOp, run_as: Option<&ExecutorRunAs>, job: &WorkerJob, payload: &[u8], max_reply: u64) -> FileJobOutcome {
        let request = WorkerRequest {
            managed_profile: managed_aiws_profile(&op.identity.profile_id, &op.profile),
            job,
        };
        run_file_job(&self.launcher, &self.identity, run_as, request, payload, max_reply, Some(op.cancel.subscribe())).await
    }

    fn path_lock(&self, path: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.path_locks.lock().unwrap();
        locks.retain(|_, l| Arc::strong_count(l) > 1);
        locks
            .entry(path.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    async fn run_file(&self, op: &Arc<ActiveOp>, record: &OpRequestRecord) -> ExecutorOpResult {
        let run_as = op.profile.run_as.clone();
        let roots = op.profile.workdir_roots.clone();
        let max_file = record.budget.max_file_bytes;
        let dir = self.store.op_dir(&op.key);
        let mutating = !matches!(record.spec, ExecutorOpSpec::Read { .. } | ExecutorOpSpec::Stat { .. });
        let has_content = matches!(record.spec, ExecutorOpSpec::Read { .. } | ExecutorOpSpec::Edit { .. });
        let managed = managed_aiws_profile(&op.identity.profile_id, &op.profile).is_some();
        let aiws_artifacts = match (&record.spec, roots.first()) {
            (ExecutorOpSpec::Mkdir { path }, Some(root)) if op.profile.ops.contains(&buckyos_api::ExecutorOp::AiwsJob) => {
                let artifacts = Path::new(root).join(".buckyos-aiws").join("artifacts");
                if managed { artifacts.as_os_str() == std::ffi::OsStr::new(path) } else { artifacts == Path::new(path) }
            }
            _ => false,
        };

        let locked: Vec<&String> = match &record.spec {
            ExecutorOpSpec::Write { path, .. }
            | ExecutorOpSpec::Edit { path, .. }
            | ExecutorOpSpec::Mkdir { path }
            | ExecutorOpSpec::Remove { path } => vec![path],
            ExecutorOpSpec::Rename { from, to, .. } => vec![from, to],
            _ => Vec::new(),
        };
        let mut targets = Vec::new();
        for path in locked {
            if aiws_artifacts && managed {
                targets.push(path.clone());
                continue;
            }
            let target = match self
                .worker_job(
                    op,
                    run_as.as_ref(),
                    &WorkerJob::ResolveTarget {
                        path: path.clone(),
                        roots: roots.clone(),
                    },
                    &[],
                    0,
                )
                .await
            {
                FileJobOutcome::Reply(reply, _) => match (reply.error, reply.path) {
                    (None, Some(p)) => p,
                    // A directory below missing parents has no target yet;
                    // mkdir creates them under the roots check itself.
                    (Some(e), _) if matches!(record.spec, ExecutorOpSpec::Mkdir { .. })
                        && e.code == ExecutorErrorCode::InvalidArgument =>
                    {
                        path.clone()
                    }
                    (Some(e), _) => return Self::failed(e, ExecutorOpState::Failed),
                    _ => return Self::failed(internal("worker returned no path"), ExecutorOpState::Failed),
                },
                FileJobOutcome::SpawnFailed(e) | FileJobOutcome::Unknown(e) => {
                    let state = if op.cancel.borrow().is_some() { ExecutorOpState::Cancelled } else { ExecutorOpState::Failed };
                    return Self::failed(e, state)
                }
            };
            targets.push(target);
        }
        targets.sort();
        targets.dedup();
        let mut _path_guards = Vec::new();
        for target in &targets {
            _path_guards.push(self.path_lock(target).lock_owned().await);
        }

        let (job, payload) = match &record.spec {
            ExecutorOpSpec::Read { path, offset, length } => (
                WorkerJob::Read {
                    path: path.clone(),
                    roots,
                    offset: *offset,
                    length: *length,
                    max_bytes: max_file,
                },
                Vec::new(),
            ),
            ExecutorOpSpec::Write {
                path,
                mode,
                expected_hash,
                expected_size,
                content_length,
                ..
            } => {
                let content = match tokio::fs::read(dir.join("upload")).await {
                    Ok(c) => c,
                    Err(e) => return Self::failed(internal(format!("upload missing: {e}")), ExecutorOpState::Failed),
                };
                (
                    WorkerJob::Write {
                        path: path.clone(),
                        roots,
                        mode: *mode,
                        expected_hash: expected_hash.clone(),
                        expected_size: *expected_size,
                        content_length: *content_length,
                        max_bytes: max_file,
                    },
                    content,
                )
            }
            ExecutorOpSpec::Edit {
                path,
                edits,
                expected_hash,
            } => (
                WorkerJob::Edit {
                    path: path.clone(),
                    roots,
                    edits: edits.clone(),
                    expected_hash: expected_hash.clone(),
                    max_bytes: max_file,
                },
                Vec::new(),
            ),
            ExecutorOpSpec::Mkdir { .. } if aiws_artifacts => (
                WorkerJob::AiwsDir { root: roots[0].clone(), artifacts: true },
                Vec::new(),
            ),
            ExecutorOpSpec::Mkdir { path } => (
                WorkerJob::Mkdir {
                    path: path.clone(),
                    roots,
                },
                Vec::new(),
            ),
            ExecutorOpSpec::Stat { path, hash } => (
                WorkerJob::Stat {
                    path: path.clone(),
                    roots,
                    hash: *hash,
                },
                Vec::new(),
            ),
            ExecutorOpSpec::Rename { from, to, replace } => (
                WorkerJob::Rename {
                    from: from.clone(),
                    to: to.clone(),
                    replace: *replace,
                    roots,
                },
                Vec::new(),
            ),
            ExecutorOpSpec::Remove { path } => (
                WorkerJob::Remove {
                    path: path.clone(),
                    roots,
                },
                Vec::new(),
            ),
            ExecutorOpSpec::Exec { .. } | ExecutorOpSpec::AiwsJob { .. } | ExecutorOpSpec::Computer { .. } => unreachable!(),
        };

        let gate = self.gate.lock().await;
        if self.cancelled_before_start(op).await {
            drop(gate);
            return Self::failed(
                err(ExecutorErrorCode::Unavailable, "cancelled before the operation started"),
                ExecutorOpState::Cancelled,
            );
        }
        drop(gate);
        self.mark_running(op, None).await;
        let reply_payload = if has_content { max_file } else { 0 };
        match self.worker_job(op, run_as.as_ref(), &job, &payload, reply_payload).await {
            FileJobOutcome::SpawnFailed(e) => Self::failed(e, ExecutorOpState::Failed),
            FileJobOutcome::Unknown(e) => {
                if mutating {
                    Self::failed(e.unknown_effect(), ExecutorOpState::Unknown)
                } else {
                    let state = if op.cancel.borrow().is_some() { ExecutorOpState::Cancelled } else { ExecutorOpState::Failed };
                    Self::failed(e, state)
                }
            }
            FileJobOutcome::Reply(reply, data) => {
                if let Some(e) = reply.error {
                    return Self::failed(e, ExecutorOpState::Failed);
                }
                let mut content = None;
                if has_content {
                    let path = dir.join(ExecutorChannel::Content.as_str());
                    let write = async {
                        let mut f = tokio::fs::File::create(&path).await?;
                        f.write_all(&data).await?;
                        f.sync_all().await
                    };
                    if let Err(e) = write.await {
                        let state = if mutating { ExecutorOpState::Unknown } else { ExecutorOpState::Failed };
                        return Self::failed(
                            err(ExecutorErrorCode::Internal, format!("cannot persist content: {e}")).unknown_effect(),
                            state,
                        );
                    }
                    content = Some(ExecutorOutputSummary {
                        total_bytes: data.len() as u64,
                        retained_bytes: data.len() as u64,
                        truncated: false,
                        hash: Some(executor_content_hash(&data)),
                    });
                }
                let file: Option<ExecutorFileResult> = reply.file;
                ExecutorOpResult {
                    state: ExecutorOpState::Succeeded,
                    exit_code: None,
                    signal: None,
                    error: None,
                    stdout: None,
                    stderr: None,
                    content,
                    file,
                    computer: None,
                    finished_at_ms: now_ms(),
                }
            }
        }
    }
}

enum Pipe {
    Out(tokio::process::ChildStdout),
    Err(tokio::process::ChildStderr),
}

impl Pipe {
    async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Pipe::Out(p) => p.read(buf).await,
            Pipe::Err(p) => p.read(buf).await,
        }
    }
}

/// The latest `size` bytes past the limit, on disk as a ring.
struct TailRing {
    file: tokio::fs::File,
    path: PathBuf,
    size: u64,
    written: u64,
}

impl TailRing {
    async fn create(dir: &Path, size: u64) -> std::io::Result<Self> {
        let path = dir.join(format!("tail-{}", uuid::Uuid::new_v4().simple()));
        Ok(Self {
            file: tokio::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).await?,
            path,
            size,
            written: 0,
        })
    }

    async fn push(&mut self, mut data: &[u8]) -> std::io::Result<()> {
        if data.len() as u64 > self.size {
            let skip = data.len() - self.size as usize;
            data = &data[skip..];
            self.written += skip as u64;
            self.file.seek(SeekFrom::Start(self.written % self.size)).await?;
        }
        while !data.is_empty() {
            let at = self.written % self.size;
            if at == 0 {
                self.file.seek(SeekFrom::Start(0)).await?;
            }
            let n = ((self.size - at) as usize).min(data.len());
            self.file.write_all(&data[..n]).await?;
            self.written += n as u64;
            data = &data[n..];
        }
        Ok(())
    }

    /// Replace `path`, which holds the first `limit` bytes, with the start,
    /// a line saying how much is left out, and the end. A crash before the
    /// rename leaves the first `limit` bytes.
    async fn finish(mut self, path: &Path, limit: u64, inline_omission: bool) -> std::io::Result<()> {
        self.file.flush().await?;
        let mut ring = self.file.into_std().await;
        let path = path.to_path_buf();
        let staged = self.path.with_extension("out");
        let (size, written) = (self.size, self.written);
        let replaced = tokio::task::spawn_blocking(move || {
            let mut build = || -> std::io::Result<()> {
                use std::io::{copy, Read, Seek, Write};
                let head = limit - size;
                let mut first = std::fs::File::open(&path)?;
                let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&staged)?;
                copy(&mut (&mut first).take(head), &mut out)?;
                if inline_omission {
                    write!(out, "\n[... {written} bytes omitted ...]\n")?;
                }
                let from_first = size.saturating_sub(written);
                first.seek(SeekFrom::Start(limit - from_first))?;
                copy(&mut first.take(from_first), &mut out)?;
                if written > size {
                    ring.seek(SeekFrom::Start(written % size))?;
                    copy(&mut (&mut ring).take(size - written % size), &mut out)?;
                }
                ring.seek(SeekFrom::Start(0))?;
                let rest = if written > size { written % size } else { written };
                copy(&mut (&mut ring).take(rest), &mut out)?;
                out.sync_all()?;
                drop(out);
                std::fs::rename(&staged, &path)?;
                crate::fsutil::fsync_dir(path.parent().unwrap_or_else(|| Path::new(".")))
            };
            let result = build();
            if result.is_err() {
                let _ = std::fs::remove_file(&staged);
            }
            result
        })
        .await
        .map_err(std::io::Error::other)
        .and_then(|r| r);
        let _ = tokio::fs::remove_file(&self.path).await;
        replaced
    }
}

/// Keep the first `limit` bytes; of a longer output keep the start (1/8 of
/// `limit`) and the end (7/8) instead.
#[allow(clippy::too_many_arguments)]
async fn collect(
    mut pipe: Pipe,
    path: PathBuf,
    tmp_dir: PathBuf,
    limit: u64,
    inline_omission: bool,
    channel: ExecutorChannel,
    op: Arc<ActiveOp>,
    events: broadcast::Sender<OpEvent>,
    mut stop: watch::Receiver<bool>,
    storage_failed: Arc<Mutex<bool>>,
) -> (ExecutorChannel, ExecutorOutputSummary) {
    let mut file = match tokio::fs::File::create(&path).await {
        Ok(f) => Some(f),
        Err(_) => {
            *storage_failed.lock().unwrap() = true;
            None
        }
    };
    let mut total = 0u64;
    let mut first = 0u64;
    let mut tail: Option<std::io::Result<TailRing>> = None;
    let mut buf = vec![0u8; PUSH_CHUNK];
    loop {
        let n = tokio::select! {
            r = pipe.read(&mut buf) => match r { Ok(0) | Err(_) => break, Ok(n) => n },
            _ = stop.changed() => break,
        };
        total += n as u64;
        let keep = ((limit - first) as usize).min(n);
        if keep > 0 {
            let chunk = &buf[..keep];
            if let Some(f) = file.as_mut() {
                if f.write_all(chunk).await.is_err() {
                    *storage_failed.lock().unwrap() = true;
                    file = None;
                    let _ = op.cancel.send_if_modified(|v| {
                        if v.is_none() {
                            *v = Some(CancelReason::Storage);
                            true
                        } else {
                            false
                        }
                    });
                }
            }
            let _ = events.send(OpEvent::Output {
                key: op.key.clone(),
                op_id: op.identity.op_id.clone(),
                channel,
                offset: first,
                data: Arc::new(chunk.to_vec()),
            });
            first += keep as u64;
            op.bump();
        }
        if keep < n && file.is_some() {
            if tail.is_none() {
                tail = Some(TailRing::create(&tmp_dir, limit - limit / 8).await);
            }
            if let Some(Ok(ring)) = tail.as_mut() {
                if let Err(e) = ring.push(&buf[keep..n]).await {
                    let _ = tokio::fs::remove_file(&ring.path).await;
                    tail = Some(Err(e));
                }
            }
        }
    }
    let mut hash = None;
    let mut retained = first;
    if let Some(mut f) = file {
        if f.flush().await.is_err() || f.sync_all().await.is_err() {
            *storage_failed.lock().unwrap() = true;
            if let Some(Ok(ring)) = tail {
                let _ = tokio::fs::remove_file(&ring.path).await;
            }
        } else {
            drop(f);
            let kept = match tail {
                Some(Ok(ring)) => ring.finish(&path, limit, inline_omission).await,
                Some(Err(e)) => Err(e),
                None => Ok(()),
            };
            if let Err(e) = kept {
                log::warn!("executor: {} keeps only the first {limit} bytes of {}: {e}", op.key, channel.as_str());
            }
            if let Ok(data) = tokio::fs::read(&path).await {
                retained = data.len() as u64;
                hash = Some(executor_content_hash(&data));
            }
        }
    }
    (
        channel,
        ExecutorOutputSummary {
            total_bytes: total,
            retained_bytes: retained,
            truncated: total > first,
            hash,
        },
    )
}

#[cfg(unix)]
pub(crate) fn passwd_entry(uid: u32) -> Option<(String, String)> {
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe { libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr(), buf.len(), &mut out) };
    if rc != 0 || out.is_null() {
        return None;
    }
    let home = unsafe { std::ffi::CStr::from_ptr(pwd.pw_dir) }.to_string_lossy().to_string();
    let name = unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) }.to_string_lossy().to_string();
    Some((home, name))
}
