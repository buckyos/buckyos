//! The `xllm` SDK core (see `product/xllm/PRD.md`).
//!
//! 这个模块把 PRD 定义的“一次独立任务（Run）”落成可编程接口：
//!
//! ```text
//!   .llm_context 查找/合并 (F10)  ─┐
//!   提示词组 / section / 模板 (F11) ├─> XllmTask::prepare(...)  ─> PreparedTask
//!   工具 / actions / MCP (F04)      │        │
//!   Provider / 模型 (F03)          ─┘        ▼
//!                                   XllmRun::start(prepared, deps) ─> execute() ─> RunOutcome
//!                                   XllmRun::resume(runs_dir, run_id, ...)      ─> execute()
//!                                   list_runs / load_run / export_result (F06 / F07)
//! ```
//!
//! ## 分层
//!
//! 1. **配置层**：`.llm_context`（YAML）从工作目录向上逐级查找，按“最远父目录 →
//!    工作目录”合并成 [`MergedConfig`]，再叠加显式的 [`TaskOverrides`]。
//! 2. **组装层**：选组、计算有效工具、按行号拼接 system section、渲染模板、
//!    追加运行时协议，得到 [`PromptPlan`]；本次 user 提交由 [`TaskInput`] 组织。
//! 3. **执行层**：[`XllmRun`] 围绕 waist `LLMContext::run` 做 outcome 分发，
//!    每个 outcome 边界落盘，把 Provider 可恢复错误、中断、限制、完成映射到
//!    [`RunStatus`]。它不解释业务输出、不维护跨 Run 的记忆。
//! 4. **记录层**：Runs 目录中每个 Run 一个子目录（`run.json` + `snapshots/`），
//!    查询接口只读记录，不触发执行。
//!
//! ## Run 目录布局（新格式，不兼容旧 `runs/<id>/state.json`）
//!
//! ```text
//!   <runs_dir>/
//!   ├── <run_id>/
//!   │   ├── run.json              ← RunRecord：状态、输入、有效配置及来源、提示词、结果、错误
//!   │   ├── snapshots/0001.json   ← waist LLMContextSnapshot（推理前 checkpoint + outcome 边界）
//!   │   └── .lock                 ← 该 Run 的执行互斥（flock）
//!   └── ...
//!   <lock_dir>/<hash(workdir)>.lock  ← 启用工具的任务在同一工作目录内互斥
//! ```
//!
//! `runs_dir: none` 时不落盘：Run 只存在于内存，不能 resume，也不出现在列表里。
//!
//! ## 状态机
//!
//! | 状态 | 终态 | 说明 |
//! | --- | --- | --- |
//! | `Running` | 否 | 进程持锁执行中；进程消失后由锁判定为“已中断” |
//! | `Interrupted` | 否 | 用户中断 / 进程退出，保存了推理前快照 |
//! | `Paused` | 否 | Provider 超时、限流、临时故障或凭据问题；resume 重试未完成的请求 |
//! | `Completed` | 是 | 最终响应已保存并按 result_format 提取 |
//! | `Failed` | 是 | 不可恢复错误 |
//! | `LimitReached` | 是 | 工具迭代额度 / 总时长 / token 预算耗尽 |
//!
//! 终态 Run 不会再次执行：`resume` 只返回已保存的结果。

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ::kRPC::RPCErrors;
use async_trait::async_trait;
use base64::{engine::general_purpose, Engine as _};
use buckyos_api::{
    ai_methods, get_buckyos_api_runtime, init_buckyos_api_runtime, set_buckyos_api_runtime,
    AiContent, AiMessage, AiMethodStatus, AiResponse, AiRole, AiToolCall, AiToolSpec, AiUsage,
    AiccClient, AiccError, AiccErrorCode, AiccExecutionMode, AiccOnBehalfOf, ApiType,
    BuckyOSRuntimeType, HelperModelRequirement, LlmChatHelperRequest, LlmChatInvokeRequest,
    LlmResponseFormat, ModelDisable, ResourceRef, RouteResolveRequest, features,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use llm_context::behavior_loop::{LLMBehaviorResult, LLMResultParser};
use llm_context::deps::{
    CheckpointHook, Injection, LLMContextDeps, LlmClient, LlmInference, LlmInferenceRequest,
    ToolCallCtx, ToolDispatchError, ToolManager, ToolSpecLite, WorkEvent, WorklogSink,
};
use llm_context::error::{ErrorSource, LLMComputeError, ProviderFailure};
use llm_context::observation::Observation;
use llm_context::outcome::{BudgetKind, ContextOutput, LLMContextOutcome, ResumeFill};
use llm_context::request::{
    BudgetSpec, ContextThreshold, ErrorPolicy, LLMContextRequest, ModelPolicy,
    OutputSpec, ToolMode, ToolPolicy, DEFAULT_WRAP_UP_ROUNDS,
};
use llm_context::state::LLMContextSnapshot;
use crate::result_view::ToolResultView;
use crate::task_model::{
    task_state_observation_via, RunningTaskResolver, TaskState, DEFAULT_TASK_WAIT_MS,
    MAX_IN_TOOL_WAIT_MS,
};
use llm_context::{LLMContext, LLMContextInterruptHandle};

use crate::step_record::XmlStepRenderer;

use crate::exec_tracking::HostRunInfo;
use crate::llm_bash::{
    new_run_binding_slot, BashRunner, RunBinding, RunBindingSlot, ShellRuntimeNote,
    DEFAULT_AUTO_WAIT_MS, MAX_AUTO_WAIT_MS,
};
use crate::llm_compress::LlmSummarizeCompressor;
use crate::runtime::files::FileBackend;
#[cfg(test)]
use crate::runtime::files::LocalFileBackend;
use crate::runtime::{
    AgentRuntime, RuntimeConfig, RuntimeDescriptor, RuntimeInfo, RuntimeOpenCtx, Sandbox,
};
use crate::tasks::{task_tools, CompositeTaskResolver, InProcessTaskManager};
use crate::hints::{apply_hints, render_with_hints, HintLedger, MemoryHintLedger, HINT_NS_DEDUP};
use crate::intent::{take_intent, with_intent, IntentPolicy};
use crate::tool::TypedToolHandle;
use crate::{
    AgentTool, AgentToolError, AgentToolResult, AgentToolStatus, BinOverlayConfig, EditFileTool,
    FileToolConfig, LlmBashConfig, NoopFileWriteAudit, ReadFileTool, SessionRuntimeContext,
    ShellTool, ToolSpec, WriteFileTool, TOOL_EDIT_FILE, TOOL_SHELL, TOOL_WRITE_FILE,
};

// =========================================================================
// 常量与产品默认值
// =========================================================================

/// 目录配置文件名。
pub const LLM_CONTEXT_FILE_NAME: &str = ".llm_context";
/// 工具迭代（原生工具批次 / 带动作的 behavior step）默认上限（F08），不是推理次数。
pub const DEFAULT_MAX_TOOL_ITERATIONS: u32 = 8;
/// 本次命令总执行时长默认上限，秒（F08）。
pub const DEFAULT_TIMEOUT_SECS: u64 = 3600;
/// 单次 LLM 请求默认超时，秒（F08）。
pub const DEFAULT_LLM_TIMEOUT_SECS: u64 = 600;
/// 默认 Runs 目录（F10）。
pub const DEFAULT_RUNS_DIR: &str = "~/.xllm/runs";
/// 默认锁目录：启用工具的任务按工作目录互斥，与 Runs 目录无关（F05）。
pub const DEFAULT_LOCK_DIR: &str = "~/.xllm/locks";
pub const BUILTIN_TOOL_GROUP_BASH: &str = "bash";
/// 内置工具组 `bash_core`：`read`（`read_file` 的超集）/ `write_file` /
/// `edit_file` / `shell`，不含 task 工具——长命令由 `XllmDeps.task_cli`
/// 经 task CLI 桥跟进；宿主没有 task 命令时仍带上三个 task 工具。
pub const BUILTIN_TOOL_GROUP_BASH_CORE: &str = "bash_core";
/// 运行时协议版本；resume 时校验当前执行器是否能处理保存的协议。
pub const RUNTIME_PROTOCOL_VERSION: &str = "xllm/2";
/// 7：删除 `inflight[]`——派发了什么只看工具调用前的快照；`runtime.task_wait_ms`。
pub const RUN_RECORD_VERSION: u32 = 7;
/// 默认 context 压缩阈值（token window 的 80%，`.llm_context` 的
/// `context_yield_ratio` 可调）。
pub const DEFAULT_CONTEXT_YIELD_RATIO: f32 = 0.80;

/// The early compaction threshold needs the window; without it only the
/// provider's structured refusal triggers compaction.
fn context_yield_threshold(limits: &RunLimits) -> Option<ContextThreshold> {
    limits
        .context_window_tokens
        .map(|_| ContextThreshold::Ratio {
            value: limits
                .context_yield_ratio
                .unwrap_or(DEFAULT_CONTEXT_YIELD_RATIO),
        })
}

/// A `context_yield_ratio` without a `context_window` has no effect; the
/// warning names the file that set it.
fn unused_context_yield_ratio(cfg: &EffectiveConfig) -> Option<String> {
    if cfg.limits.context_yield_ratio.is_none() || cfg.limits.context_window_tokens.is_some() {
        return None;
    }
    let origin = cfg
        .sources
        .get("context_yield_ratio")
        .map(String::as_str)
        .unwrap_or("config");
    Some(format!(
        "context_yield_ratio (from {origin}) has no effect without context_window; only the provider's refusal triggers compaction"
    ))
}
/// 默认连续可纠正错误上限。
pub const DEFAULT_MAX_CONSECUTIVE_ERRORS: u32 = 3;
/// 自动压缩目标 token 数兜底。
pub const DEFAULT_AUTO_COMPRESS_TARGET_TOKENS: u32 = 32_768;
/// 已知窗口时压回窗口的 30%（与 OpenDAN 架构设计 §4.2 的 80% → 30% 一致）。
pub const DEFAULT_CONTEXT_TARGET_RATIO: f32 = 0.30;

/// Compaction target of a run: 30% of the window, at most
/// `DEFAULT_AUTO_COMPRESS_TARGET_TOKENS` and at most half the yield
/// threshold, so a compaction always lands well below the line that
/// triggered it (a target above the history makes compaction a no-op).
fn compaction_target_tokens(limits: &RunLimits) -> u32 {
    let Some(window) = limits.context_window_tokens else {
        return DEFAULT_AUTO_COMPRESS_TARGET_TOKENS;
    };
    let ratio = limits
        .context_yield_ratio
        .unwrap_or(DEFAULT_CONTEXT_YIELD_RATIO);
    let share = DEFAULT_CONTEXT_TARGET_RATIO.min(ratio / 2.0);
    ((window as f64 * f64::from(share)).floor() as u32)
        .clamp(1, DEFAULT_AUTO_COMPRESS_TARGET_TOKENS)
}
/// 单个 `--file` 文本材料上限（字节）。
pub const MAX_TEXT_ATTACHMENT_BYTES: usize = 8 * 1024 * 1024;
/// 单张图片上限（字节）。
pub const MAX_IMAGE_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
/// 固定别名 → 行号（F11.1）。
pub const SECTION_ALIASES: &[(&str, u32)] = &[
    ("role", 10),
    ("contexts", 20),
    ("env", 20),
    ("rules", 30),
    ("cmd_manual", 40),
    ("output_format", 100),
];

const EXEC_DEFAULT_TIMEOUT_MS: u64 = 1_800_000;
const EXEC_MAX_TIMEOUT_MS: u64 = 3_600_000;
const EXEC_MAX_OUTPUT_BYTES: usize = crate::llm_bash::SHELL_OUTPUT_BYTES;
const MCP_DISCOVERY_TIMEOUT_MS: u64 = 30_000;
const MCP_CALL_TIMEOUT_MS: u64 = 120_000;

// =========================================================================
// 错误类型
// =========================================================================

/// SDK 面向调用方的错误。凡是“尚未建立 Run”的预检错误（配置、输入、能力、
/// 工具来源）都在这里表达；Run 建立之后的执行结果通过 [`RunOutcome`] 表达，
/// 不走 `Err`。
#[derive(Debug, thiserror::Error)]
pub enum XllmError {
    /// `.llm_context`（或外部组文件）无效：指出文件、字段和原因。
    #[error("config error: {file}: {field}: {reason}")]
    Config {
        file: String,
        field: String,
        reason: String,
    },
    /// 本次输入无效（附件不存在、空任务、参数互斥等）。
    #[error("input error: {0}")]
    Input(String),
    /// Provider / 模型 / loop / 输出约束组合无效。
    #[error("capability error: {0}")]
    Capability(String),
    /// 工具来源、名称冲突、MCP 发现失败等。
    #[error("runtime mismatch: {0}")]
    RuntimeMismatch(String),
    #[error("RecoveryBlocked: {0}")]
    RecoveryBlocked(String),
    #[error("tools error: {0}")]
    Tools(String),
    /// 模板变量缺失或语法错误。
    #[error("template error in {origin}: {reason}")]
    Template { origin: String, reason: String },
    #[error("run `{run_id}` not found under {runs_dir}")]
    RunNotFound { run_id: String, runs_dir: String },
    #[error("run `{run_id}` is being executed by another process")]
    RunBusy { run_id: String },
    #[error(
        "working directory {workdir} already has a tool-enabled run `{run_id}` executing; wait for it or use another directory"
    )]
    WorkdirBusy { workdir: String, run_id: String },
    #[error("run `{run_id}` is terminal ({status}); {hint}")]
    RunTerminal {
        run_id: String,
        status: RunStatus,
        hint: String,
    },
    #[error("run `{run_id}` cannot be resumed: {reason}")]
    NotResumable { run_id: String, reason: String },
    #[error("run `{run_id}` record is corrupted: {reason}")]
    CorruptedRun { run_id: String, reason: String },
    #[error("storage error: {0}")]
    Storage(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("result extraction failed: {0}")]
    Extract(String),
    #[error("context compaction failed: {0}")]
    Compressor(String),
    #[error("{0}")]
    Other(String),
}

/// 上下文压缩策略抽象（`llm_compress::LlmSummarizeCompressor` 实现它）。
#[async_trait]
pub trait Compressor: Send + Sync {
    async fn compress(
        &self,
        accumulated: Vec<AiMessage>,
        dir: &Path,
    ) -> Result<Vec<AiMessage>, XllmError>;
}

impl XllmError {
    fn config(file: &Path, field: impl Into<String>, reason: impl Into<String>) -> Self {
        XllmError::Config {
            file: file.display().to_string(),
            field: field.into(),
            reason: reason.into(),
        }
    }
}

// =========================================================================
// 基础枚举
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Buckyos,
    Openai,
}

impl ProviderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProviderKind::Buckyos => "buckyos",
            ProviderKind::Openai => "openai",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "buckyos" => Some(ProviderKind::Buckyos),
            "openai" => Some(ProviderKind::Openai),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopModel {
    FunctionCall,
    Behavior,
}

impl LoopModel {
    pub fn as_str(&self) -> &'static str {
        match self {
            LoopModel::FunctionCall => "function_call",
            LoopModel::Behavior => "behavior",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "function_call" => Some(LoopModel::FunctionCall),
            "behavior" => Some(LoopModel::Behavior),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunLogLevel {
    Debug,
    Info,
    Warn,
    Result,
}

impl RunLogLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunLogLevel::Debug => "debug",
            RunLogLevel::Info => "info",
            RunLogLevel::Warn => "warn",
            RunLogLevel::Result => "result",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "debug" => Some(RunLogLevel::Debug),
            "info" => Some(RunLogLevel::Info),
            "warn" => Some(RunLogLevel::Warn),
            "result" => Some(RunLogLevel::Result),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptMode {
    Standard,
    Custom,
}

/// `result_format`：`raw` 或 `result.<path>`（F07）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResultFormat {
    Raw,
    Path { segments: Vec<String> },
}

impl ResultFormat {
    pub fn parse(s: &str) -> Result<Self, XllmError> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("raw") {
            return Ok(ResultFormat::Raw);
        }
        let Some(rest) = s.strip_prefix("result.") else {
            return Err(XllmError::Input(format!(
                "invalid result_format `{s}`: expected `raw` or `result.<path>`"
            )));
        };
        let segments: Vec<String> = rest.split('.').map(|p| p.trim().to_string()).collect();
        if segments.iter().any(|p| p.is_empty()) {
            return Err(XllmError::Input(format!(
                "invalid result_format `{s}`: empty path segment"
            )));
        }
        Ok(ResultFormat::Path { segments })
    }

    pub fn as_string(&self) -> String {
        match self {
            ResultFormat::Raw => "raw".to_string(),
            ResultFormat::Path { segments } => format!("result.{}", segments.join(".")),
        }
    }
}

/// Run 的用户可见状态（F06）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Interrupted,
    Paused,
    Completed,
    Failed,
    LimitReached,
}

impl RunStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            RunStatus::Completed | RunStatus::Failed | RunStatus::LimitReached
        )
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            RunStatus::Running => "running",
            RunStatus::Interrupted => "interrupted",
            RunStatus::Paused => "paused",
            RunStatus::Completed => "completed",
            RunStatus::Failed => "failed",
            RunStatus::LimitReached => "limit_reached",
        }
    }

    /// User-facing status label.
    pub fn label(&self) -> &'static str {
        match self {
            RunStatus::Running => "running",
            RunStatus::Interrupted => "interrupted",
            RunStatus::Paused => "paused (recoverable error)",
            RunStatus::Completed => "completed",
            RunStatus::Failed => "failed (unrecoverable)",
            RunStatus::LimitReached => "limit reached",
        }
    }
}

impl std::fmt::Display for RunStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// =========================================================================
// 配置文件模型（.llm_context）
// =========================================================================

/// 凭据引用：只保存来源，不保存值（F05）。`resolve()` 在需要时重新读取。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SecretRef {
    /// 手工写在配置文件里：记录文件路径与字段位置。
    ConfigFile { path: String, field: String },
    /// 来自环境变量。
    Env { name: String },
}

impl SecretRef {
    pub fn describe(&self) -> String {
        match self {
            SecretRef::ConfigFile { path, field } => format!("{path}:{field}"),
            SecretRef::Env { name } => format!("env:{name}"),
        }
    }

    /// 重新解析凭据值。配置文件来源会重新读取该文件的对应字段，这样修复
    /// 同一凭据引用后 resume 能生效。
    pub fn resolve(&self) -> Result<String, XllmError> {
        match self {
            SecretRef::Env { name } => std::env::var(name).map_err(|_| {
                XllmError::Capability(format!("environment variable `{name}` is not set"))
            }),
            SecretRef::ConfigFile { path, field } => {
                let raw = std::fs::read_to_string(path).map_err(|e| {
                    XllmError::Capability(format!(
                        "cannot re-read credential source {path}:{field}: {e}"
                    ))
                })?;
                let doc: serde_yaml::Value = serde_yaml::from_str(&raw).map_err(|e| {
                    XllmError::Capability(format!("cannot parse credential source {path}: {e}"))
                })?;
                let mut cur = &doc;
                for seg in field.split('.') {
                    cur = cur.get(seg).ok_or_else(|| {
                        XllmError::Capability(format!(
                            "credential field `{field}` no longer exists in {path}"
                        ))
                    })?;
                }
                cur.as_str()
                    .map(|s| s.to_string())
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        XllmError::Capability(format!(
                            "credential field `{field}` in {path} is empty or not a string"
                        ))
                    })
            }
        }
    }
}

/// Provider 接入配置（F03）。凭据只保留引用。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ProviderKind>,
    /// buckyos：手工指定的 session_token 来源；`None` 表示沿用当前身份。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_token: Option<SecretRef>,
    /// openai：API 基地址（默认 `https://api.openai.com/v1`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// openai：API key 来源（文件中的 `api_key` 或 `api_key_env` 指定的环境变量）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<SecretRef>,
    /// openai：附加 HTTP 头。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// buckyos：系统服务代用户调用 AICC 时的额度归属（AICC 只接受获授权的系统服务）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<AiccOnBehalfOf>,
}

impl ProviderConfig {
    pub fn effective_kind(&self) -> ProviderKind {
        self.kind.unwrap_or(ProviderKind::Buckyos)
    }
}

/// 工具来源（F04）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolSource {
    /// 内置工具组，如 `bash`。
    Group { groupname: String },
    /// MCP 服务地址；展开为该服务提供的全部工具。
    Mcp { endpoint: String },
    /// 单个已注册工具（由运行环境提供）。
    Named { name: String },
}

impl ToolSource {
    pub fn describe(&self) -> String {
        match self {
            ToolSource::Group { groupname } => format!("groupname:{groupname}"),
            ToolSource::Mcp { endpoint } => format!("mcp:{endpoint}"),
            ToolSource::Named { name } => format!("name:{name}"),
        }
    }
}

/// `shell` 工具的时限配置（long-tool TODO §5）。调用内等多久不属于工具，
/// 是 runtime 的 `task_wait_ms`（freeze TODO F13/F15）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellToolConfig {
    /// 默认 `timeout_ms`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// `timeout_ms` 上限；0 = 不限。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_timeout_ms: Option<u64>,
}

impl ShellToolConfig {
    pub fn merge_over(&mut self, over: &ShellToolConfig) {
        if over.timeout_ms.is_some() {
            self.timeout_ms = over.timeout_ms;
        }
        if over.max_timeout_ms.is_some() {
            self.max_timeout_ms = over.max_timeout_ms;
        }
    }
}

/// `shell` 的生效设置（写入 run.json）。`wait_ms` 取自 runtime 的
/// `task_wait_ms`：命令在调用内等这么久，还没结束就转成任务返回；
/// `wait_ms >= timeout_ms` 时 shell 等到命令结束或超时。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellSettings {
    pub wait_ms: u64,
    pub timeout_ms: u64,
    pub max_timeout_ms: u64,
}

impl Default for ShellSettings {
    fn default() -> Self {
        Self {
            wait_ms: DEFAULT_AUTO_WAIT_MS,
            timeout_ms: EXEC_DEFAULT_TIMEOUT_MS,
            max_timeout_ms: EXEC_MAX_TIMEOUT_MS,
        }
    }
}

impl ShellSettings {
    pub fn from_config(cfg: Option<&ShellToolConfig>, task_wait_ms: u64) -> Self {
        let mut s = Self {
            wait_ms: task_wait_ms.clamp(1, MAX_AUTO_WAIT_MS),
            ..Self::default()
        };
        if let Some(c) = cfg {
            if let Some(t) = c.timeout_ms {
                s.timeout_ms = t;
            }
            if let Some(m) = c.max_timeout_ms {
                s.max_timeout_ms = m;
            }
        }
        s
    }
}

/// shell 命令手册条目（F04 `bash_tools`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BashToolManual {
    pub name: String,
    pub description: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilesystemPolicy {
    #[default]
    Workspace,
    Unrestricted,
}

/// 工具配置对象；顶层、组内、`prompt.tools` 三处共用同一形状。
/// `None` 表示未声明（继承），`Some(vec![])` 表示显式清空。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolsConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filesystem_policy: Option<FilesystemPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools2actions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolSource>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<ToolSource>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bash_tools: Option<Vec<BashToolManual>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<ShellToolConfig>,
}

impl ToolsConfig {
    /// 对象按字段合并：后层声明的字段覆盖前层；列表整体替换。
    pub fn merge_over(&mut self, over: &ToolsConfig) {
        if over.enabled.is_some() {
            self.enabled = over.enabled;
        }
        if over.filesystem_policy.is_some() {
            self.filesystem_policy = over.filesystem_policy;
        }
        if over.tools2actions.is_some() {
            self.tools2actions = over.tools2actions;
        }
        if over.tools.is_some() {
            self.tools = over.tools.clone();
        }
        if over.actions.is_some() {
            self.actions = over.actions.clone();
        }
        if over.bash_tools.is_some() {
            self.bash_tools = over.bash_tools.clone();
        }
        if let Some(sh) = &over.shell {
            self.shell
                .get_or_insert_with(Default::default)
                .merge_over(sh);
        }
    }
}

/// 一个 system section 的声明（已归一到行号）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionDef {
    /// 用户书写的键（别名或数字），用于诊断。
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `None` = 未声明文本（继承）；`Some("")` = 显式清空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// 声明该 section 的文件。
    pub source: String,
}

/// 提示词组（内联或外部文件展开后）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GroupDef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_user: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sections: BTreeMap<u32, SectionDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolsConfig>,
    /// 组内容来源：内联时是 `.llm_context` 路径，外部文件时是该文件路径。
    #[serde(default)]
    pub sources: Vec<String>,
}

impl GroupDef {
    fn merge_over(&mut self, over: &GroupDef) {
        if over.default_user.is_some() {
            self.default_user = over.default_user.clone();
        }
        for (line, def) in &over.sections {
            self.sections.insert(*line, def.clone());
        }
        match (&mut self.tools, &over.tools) {
            (Some(base), Some(o)) => base.merge_over(o),
            (None, Some(o)) => self.tools = Some(o.clone()),
            _ => {}
        }
        for s in &over.sources {
            if !self.sources.contains(s) {
                self.sources.push(s.clone());
            }
        }
    }
}

/// `prompt` 块。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PromptConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<PromptMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub select: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, GroupDef>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sections: BTreeMap<u32, SectionDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolsConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
}

/// Runs 目录设置：显式 `none` 表示不落盘。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunsDirSetting {
    Disabled,
    Path { path: PathBuf },
}

/// 一份 `.llm_context` 解析后的内容（路径已按声明目录解析为绝对路径，
/// 外部组已展开，section 键已归一到行号）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LlmContextFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RuntimeConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tool_iterations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_timeout: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    /// Share of `context_window` at which the run yields for compaction,
    /// in `(0, 1]` (default `DEFAULT_CONTEXT_YIELD_RATIO`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_yield_ratio: Option<f32>,
    /// Tool rounds in a row that may fail before the run fails (default
    /// `DEFAULT_MAX_CONSECUTIVE_ERRORS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_consecutive_errors: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_dir: Option<RunsDirSetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_model: Option<LoopModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_logs: Option<RunLogLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_format: Option<ResultFormat>,
    /// The final reply is one JSON value (implied by `json_schema`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<bool>,
    /// JSON Schema of the final reply: handed to the provider as structured
    /// output and checked on the reply (hosted runs: a reply contract with
    /// one repair).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_schema: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolsConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<PromptConfig>,
}

/// 一层配置：文件路径 + 解析结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigLayer {
    pub path: PathBuf,
    pub file: LlmContextFile,
}

// -------------------------------------------------------------------------
// YAML → 类型：手工转换，以便给出“文件 / 字段 / 原因”级别的诊断。
// -------------------------------------------------------------------------

type Yaml = serde_yaml::Value;

fn yaml_kind(v: &Yaml) -> &'static str {
    match v {
        Yaml::Null => "null",
        Yaml::Bool(_) => "bool",
        Yaml::Number(_) => "number",
        Yaml::String(_) => "string",
        Yaml::Sequence(_) => "list",
        Yaml::Mapping(_) => "object",
        Yaml::Tagged(_) => "tagged value",
    }
}

struct YamlCtx<'a> {
    file: &'a Path,
}

impl<'a> YamlCtx<'a> {
    fn err(&self, field: &str, reason: impl Into<String>) -> XllmError {
        XllmError::config(self.file, field, reason)
    }

    fn expect_map<'v>(
        &self,
        field: &str,
        v: &'v Yaml,
    ) -> Result<&'v serde_yaml::Mapping, XllmError> {
        match v {
            Yaml::Mapping(m) => Ok(m),
            other => Err(self.err(
                field,
                format!("expected an object, got {}", yaml_kind(other)),
            )),
        }
    }

    fn check_keys(
        &self,
        field: &str,
        m: &serde_yaml::Mapping,
        allowed: &[&str],
    ) -> Result<(), XllmError> {
        for k in m.keys() {
            let key = match k {
                Yaml::String(s) => s.clone(),
                Yaml::Number(n) => n.to_string(),
                other => {
                    return Err(self.err(
                        field,
                        format!("object keys must be strings, got {}", yaml_kind(other)),
                    ))
                }
            };
            if !allowed.contains(&key.as_str()) {
                return Err(self.err(
                    &join_field(field, &key),
                    format!("unknown field; allowed: {}", allowed.join(", ")),
                ));
            }
        }
        Ok(())
    }

    fn get_str(
        &self,
        field: &str,
        m: &serde_yaml::Mapping,
        key: &str,
    ) -> Result<Option<String>, XllmError> {
        match m.get(key) {
            None | Some(Yaml::Null) => Ok(None),
            Some(Yaml::String(s)) => Ok(Some(s.clone())),
            Some(Yaml::Number(n)) => Ok(Some(n.to_string())),
            Some(Yaml::Bool(b)) => Ok(Some(b.to_string())),
            Some(other) => Err(self.err(
                &join_field(field, key),
                format!("expected a string, got {}", yaml_kind(other)),
            )),
        }
    }

    fn get_bool(
        &self,
        field: &str,
        m: &serde_yaml::Mapping,
        key: &str,
    ) -> Result<Option<bool>, XllmError> {
        match m.get(key) {
            None | Some(Yaml::Null) => Ok(None),
            Some(Yaml::Bool(b)) => Ok(Some(*b)),
            Some(other) => Err(self.err(
                &join_field(field, key),
                format!("expected true/false, got {}", yaml_kind(other)),
            )),
        }
    }

    fn get_u64(
        &self,
        field: &str,
        m: &serde_yaml::Mapping,
        key: &str,
    ) -> Result<Option<u64>, XllmError> {
        match m.get(key) {
            None | Some(Yaml::Null) => Ok(None),
            Some(Yaml::Number(n)) => n
                .as_u64()
                .ok_or_else(|| {
                    self.err(
                        &join_field(field, key),
                        "expected a non-negative integer".to_string(),
                    )
                })
                .map(Some),
            Some(other) => Err(self.err(
                &join_field(field, key),
                format!("expected an integer, got {}", yaml_kind(other)),
            )),
        }
    }

    fn get_u32(
        &self,
        field: &str,
        m: &serde_yaml::Mapping,
        key: &str,
    ) -> Result<Option<u32>, XllmError> {
        match self.get_u64(field, m, key)? {
            None => Ok(None),
            Some(v) => u32::try_from(v)
                .map(Some)
                .map_err(|_| self.err(&join_field(field, key), "value too large")),
        }
    }

    fn get_f32(
        &self,
        field: &str,
        m: &serde_yaml::Mapping,
        key: &str,
    ) -> Result<Option<f32>, XllmError> {
        match m.get(key) {
            None | Some(Yaml::Null) => Ok(None),
            Some(Yaml::Number(n)) => n
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| Some(v as f32))
                .ok_or_else(|| self.err(&join_field(field, key), "expected a finite number")),
            Some(other) => Err(self.err(
                &join_field(field, key),
                format!("expected a number, got {}", yaml_kind(other)),
            )),
        }
    }
}

fn join_field(base: &str, key: &str) -> String {
    if base.is_empty() {
        key.to_string()
    } else {
        format!("{base}.{key}")
    }
}

/// 解析一个 section 键：数字行号或固定别名。
pub fn resolve_section_key(key: &str) -> Result<u32, String> {
    let k = key.trim();
    if k.is_empty() {
        return Err("empty section key".to_string());
    }
    if k.chars().all(|c| c.is_ascii_digit()) {
        return match k.parse::<u32>() {
            Ok(0) => Err("line number must be a positive integer".to_string()),
            Ok(n) => Ok(n),
            Err(_) => Err(format!("invalid line number `{k}`")),
        };
    }
    for (alias, line) in SECTION_ALIASES {
        if *alias == k {
            return Ok(*line);
        }
    }
    Err(format!(
        "unknown section alias `{k}` (fixed aliases: {}; or use a numeric line number)",
        SECTION_ALIASES
            .iter()
            .map(|(a, l)| format!("{a}={l}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

fn alias_line(name: &str) -> Option<u32> {
    SECTION_ALIASES
        .iter()
        .find(|(a, _)| *a == name)
        .map(|(_, l)| *l)
}

/// 行号的标题名：固定别名优先，否则 `section_<line>`。
pub fn section_default_name(line: u32) -> String {
    match line {
        10 => "role".to_string(),
        20 => "contexts".to_string(),
        30 => "rules".to_string(),
        40 => "cmd_manual".to_string(),
        100 => "output_format".to_string(),
        n => format!("section_{n}"),
    }
}

fn parse_sections(
    ctx: &YamlCtx<'_>,
    field: &str,
    v: &Yaml,
    source: &Path,
) -> Result<BTreeMap<u32, SectionDef>, XllmError> {
    let m = ctx.expect_map(field, v)?;
    let mut out: BTreeMap<u32, SectionDef> = BTreeMap::new();
    for (k, entry) in m {
        let key = match k {
            Yaml::String(s) => s.clone(),
            Yaml::Number(n) => n.to_string(),
            other => {
                return Err(ctx.err(
                    field,
                    format!("section keys must be strings, got {}", yaml_kind(other)),
                ))
            }
        };
        let entry_field = join_field(field, &key);
        let line = resolve_section_key(&key).map_err(|reason| ctx.err(&entry_field, reason))?;
        let (name, text) = match entry {
            Yaml::String(s) => (None, Some(s.clone())),
            Yaml::Null => (None, Some(String::new())),
            Yaml::Mapping(obj) => {
                ctx.check_keys(&entry_field, obj, &["name", "text"])?;
                let name = ctx.get_str(&entry_field, obj, "name")?;
                let text = match obj.get("text") {
                    None => None,
                    Some(Yaml::Null) => Some(String::new()),
                    Some(Yaml::String(s)) => Some(s.clone()),
                    Some(other) => {
                        return Err(ctx.err(
                            &join_field(&entry_field, "text"),
                            format!("expected a string, got {}", yaml_kind(other)),
                        ))
                    }
                };
                (name, text)
            }
            other => {
                return Err(ctx.err(
                    &entry_field,
                    format!(
                        "expected a string or an object with `name`/`text`, got {}",
                        yaml_kind(other)
                    ),
                ))
            }
        };
        if let Some(n) = name.as_deref() {
            if let Some(alias_l) = alias_line(n) {
                if alias_l != line {
                    return Err(ctx.err(
                        &entry_field,
                        format!(
                            "name `{n}` is a fixed alias bound to line {alias_l}, but this section is at line {line}"
                        ),
                    ));
                }
            }
        }
        if let Some(prev) = out.get(&line) {
            return Err(ctx.err(
                field,
                format!(
                    "sections `{}` and `{}` both resolve to line {line}",
                    prev.key, key
                ),
            ));
        }
        out.insert(
            line,
            SectionDef {
                key,
                name,
                text,
                source: source.display().to_string(),
            },
        );
    }
    Ok(out)
}

fn parse_tool_sources(
    ctx: &YamlCtx<'_>,
    field: &str,
    v: &Yaml,
) -> Result<Vec<ToolSource>, XllmError> {
    let items = match v {
        Yaml::Null => return Ok(Vec::new()),
        Yaml::Sequence(items) => items,
        other => return Err(ctx.err(field, format!("expected a list, got {}", yaml_kind(other)))),
    };
    let mut out = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let f = format!("{field}[{idx}]");
        let m = ctx.expect_map(&f, item)?;
        ctx.check_keys(&f, m, &["groupname", "mcp", "name"])?;
        let groupname = ctx.get_str(&f, m, "groupname")?;
        let mcp = ctx.get_str(&f, m, "mcp")?;
        let name = ctx.get_str(&f, m, "name")?;
        let count = [groupname.is_some(), mcp.is_some(), name.is_some()]
            .iter()
            .filter(|b| **b)
            .count();
        if count != 1 {
            return Err(ctx.err(&f, "exactly one of `groupname`, `mcp`, `name` must be set"));
        }
        if let Some(g) = groupname {
            out.push(ToolSource::Group {
                groupname: g.trim().to_string(),
            });
        } else if let Some(e) = mcp {
            out.push(ToolSource::Mcp {
                endpoint: e.trim().to_string(),
            });
        } else if let Some(n) = name {
            out.push(ToolSource::Named {
                name: n.trim().to_string(),
            });
        }
    }
    Ok(out)
}

fn parse_tools_config(ctx: &YamlCtx<'_>, field: &str, v: &Yaml) -> Result<ToolsConfig, XllmError> {
    // `tools: false` 是关闭工具的简写。
    if let Yaml::Bool(b) = v {
        return Ok(ToolsConfig {
            enabled: Some(*b),
            ..Default::default()
        });
    }
    let m = ctx.expect_map(field, v)?;
    ctx.check_keys(
        field,
        m,
        &[
            "enabled",
            "filesystem_policy",
            "tools2actions",
            "tools",
            "actions",
            "bash_tools",
            "shell",
        ],
    )?;
    let enabled = ctx.get_bool(field, m, "enabled")?;
    let filesystem_policy = match ctx.get_str(field, m, "filesystem_policy")? {
        None => None,
        Some(s) => Some(match s.trim().to_ascii_lowercase().as_str() {
            "workspace" => FilesystemPolicy::Workspace,
            "unrestricted" => FilesystemPolicy::Unrestricted,
            _ => {
                return Err(ctx.err(
                    &join_field(field, "filesystem_policy"),
                    format!(
                        "unsupported filesystem_policy `{s}` (supported: workspace, unrestricted)"
                    ),
                ))
            }
        }),
    };
    let tools2actions = ctx.get_bool(field, m, "tools2actions")?;
    let tools = match m.get("tools") {
        None => None,
        Some(v) => Some(parse_tool_sources(ctx, &join_field(field, "tools"), v)?),
    };
    let actions = match m.get("actions") {
        None => None,
        Some(v) => Some(parse_tool_sources(ctx, &join_field(field, "actions"), v)?),
    };
    let bash_tools = match m.get("bash_tools") {
        None => None,
        Some(Yaml::Null) => Some(Vec::new()),
        Some(Yaml::Sequence(items)) => {
            let f = join_field(field, "bash_tools");
            let mut out = Vec::new();
            for (idx, item) in items.iter().enumerate() {
                let ef = format!("{f}[{idx}]");
                let obj = ctx.expect_map(&ef, item)?;
                ctx.check_keys(&ef, obj, &["name", "description", "command", "usage"])?;
                let name = ctx
                    .get_str(&ef, obj, "name")?
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| ctx.err(&ef, "`name` is required"))?;
                let description = ctx
                    .get_str(&ef, obj, "description")?
                    .ok_or_else(|| ctx.err(&ef, "`description` is required"))?;
                let command = ctx
                    .get_str(&ef, obj, "command")?
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| ctx.err(&ef, "`command` is required"))?;
                let usage = ctx.get_str(&ef, obj, "usage")?;
                out.push(BashToolManual {
                    name,
                    description,
                    command,
                    usage,
                });
            }
            Some(out)
        }
        Some(other) => {
            return Err(ctx.err(
                &join_field(field, "bash_tools"),
                format!("expected a list, got {}", yaml_kind(other)),
            ))
        }
    };
    let shell = match m.get("shell") {
        None | Some(Yaml::Null) => None,
        Some(v) => {
            let f = join_field(field, "shell");
            let obj = ctx.expect_map(&f, v)?;
            ctx.check_keys(
                &f,
                obj,
                &["timeout_ms", "max_timeout_ms"],
            )?;
            Some(ShellToolConfig {
                timeout_ms: ctx.get_u64(&f, obj, "timeout_ms")?,
                max_timeout_ms: ctx.get_u64(&f, obj, "max_timeout_ms")?,
            })
        }
    };
    Ok(ToolsConfig {
        enabled,
        filesystem_policy,
        tools2actions,
        tools,
        actions,
        bash_tools,
        shell,
    })
}

fn parse_group(
    ctx: &YamlCtx<'_>,
    field: &str,
    v: &Yaml,
    source: &Path,
) -> Result<GroupDef, XllmError> {
    let m = ctx.expect_map(field, v)?;
    ctx.check_keys(field, m, &["default_user", "sections", "tools"])?;
    let default_user = ctx.get_str(field, m, "default_user")?;
    let sections = match m.get("sections") {
        None | Some(Yaml::Null) => BTreeMap::new(),
        Some(v) => parse_sections(ctx, &join_field(field, "sections"), v, source)?,
    };
    let tools = match m.get("tools") {
        None | Some(Yaml::Null) => None,
        Some(v) => Some(parse_tools_config(ctx, &join_field(field, "tools"), v)?),
    };
    Ok(GroupDef {
        default_user,
        sections,
        tools,
        sources: vec![source.display().to_string()],
    })
}

/// 展开外部组文件：根节点必须是一个组对象。`depth` 防止递归引用。
fn load_external_group(
    path: &Path,
    group_name: &str,
    referencing_file: &Path,
) -> Result<GroupDef, XllmError> {
    let raw = std::fs::read_to_string(path).map_err(|e| {
        XllmError::config(
            referencing_file,
            format!("prompt.groups.{group_name}"),
            format!("cannot read external group file {}: {e}", path.display()),
        )
    })?;
    let doc: Yaml = serde_yaml::from_str(&raw).map_err(|e| {
        XllmError::config(
            path,
            format!("(group `{group_name}`)"),
            format!("invalid YAML: {e}"),
        )
    })?;
    let ctx = YamlCtx { file: path };
    if let Yaml::String(_) = doc {
        return Err(ctx.err(
            &format!("(group `{group_name}`)"),
            "external group file must be a group object, not another file reference",
        ));
    }
    parse_group(&ctx, &format!("(group `{group_name}`)"), &doc, path)
}

fn parse_provider(ctx: &YamlCtx<'_>, field: &str, v: &Yaml) -> Result<ProviderConfig, XllmError> {
    let m = ctx.expect_map(field, v)?;
    ctx.check_keys(
        field,
        m,
        &[
            "type",
            "session_token",
            "base_url",
            "api_key",
            "api_key_env",
            "headers",
            "on_behalf_of",
        ],
    )?;
    let kind = match ctx.get_str(field, m, "type")? {
        None => None,
        Some(s) => Some(ProviderKind::parse(&s).ok_or_else(|| {
            ctx.err(
                &join_field(field, "type"),
                format!("unsupported provider type `{s}` (supported: buckyos, openai)"),
            )
        })?),
    };
    let session_token = ctx
        .get_str(field, m, "session_token")?
        .filter(|s| !s.trim().is_empty())
        .map(|_| SecretRef::ConfigFile {
            path: ctx.file.display().to_string(),
            field: join_field(field, "session_token"),
        });
    let base_url = ctx.get_str(field, m, "base_url")?;
    let mut api_key = ctx
        .get_str(field, m, "api_key")?
        .filter(|s| !s.trim().is_empty())
        .map(|_| SecretRef::ConfigFile {
            path: ctx.file.display().to_string(),
            field: join_field(field, "api_key"),
        });
    if let Some(env_name) = ctx
        .get_str(field, m, "api_key_env")?
        .filter(|s| !s.trim().is_empty())
    {
        if api_key.is_some() {
            return Err(ctx.err(field, "`api_key` and `api_key_env` are mutually exclusive"));
        }
        api_key = Some(SecretRef::Env { name: env_name });
    }
    let mut headers = BTreeMap::new();
    if let Some(h) = m.get("headers") {
        let hf = join_field(field, "headers");
        let hm = ctx.expect_map(&hf, h)?;
        for k in hm.keys() {
            let key = k
                .as_str()
                .ok_or_else(|| ctx.err(&hf, "header names must be strings"))?;
            let val = ctx
                .get_str(&hf, hm, key)?
                .ok_or_else(|| ctx.err(&join_field(&hf, key), "header value must be a string"))?;
            headers.insert(key.to_string(), val);
        }
    }
    let on_behalf_of = match m.get("on_behalf_of") {
        Some(v) => Some(serde_yaml::from_value::<AiccOnBehalfOf>(v.clone()).map_err(|e| {
            ctx.err(&join_field(field, "on_behalf_of"), format!("invalid on_behalf_of: {e}"))
        })?),
        None => None,
    };
    Ok(ProviderConfig {
        kind,
        session_token,
        base_url,
        api_key,
        headers,
        on_behalf_of,
    })
}

/// 展开 `~` 并把相对路径解析到 `base_dir`。
pub fn resolve_config_path(raw: &str, base_dir: &Path) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" || trimmed.starts_with("~/") {
        if let Some(home) = home_dir() {
            return home.join(trimmed.trim_start_matches('~').trim_start_matches('/'));
        }
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        normalize_path(&base_dir.join(p))
    }
}

/// 当前用户主目录。
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// 词法归一化（去掉 `.` / `..`），不访问文件系统。
pub fn normalize_path(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 解析一份 `.llm_context` 文本。`path` 用于诊断与相对路径解析。
pub fn parse_llm_context_file(path: &Path, raw: &str) -> Result<LlmContextFile, XllmError> {
    let base_dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let doc: Yaml = serde_yaml::from_str(raw)
        .map_err(|e| XllmError::config(path, "(root)", format!("invalid YAML: {e}")))?;
    let ctx = YamlCtx { file: path };
    if matches!(doc, Yaml::Null) {
        return Ok(LlmContextFile::default());
    }
    let m = ctx.expect_map("(root)", &doc)?;
    ctx.check_keys(
        "",
        m,
        &[
            "provider",
            "runtime",
            "model",
            "file_model",
            "max_tokens",
            "max_tool_iterations",
            "llm_timeout",
            "context_window",
            "context_yield_ratio",
            "max_consecutive_errors",
            "timeout",
            "runs_dir",
            "loop_model",
            "run_logs",
            "result_format",
            "json",
            "json_schema",
            "tools",
            "prompt",
        ],
    )?;

    let runtime = match m.get("runtime") {
        None | Some(Yaml::Null) => None,
        Some(v) => {
            if v.get("kind").and_then(Yaml::as_str).is_some_and(|k| {
                matches!(
                    k,
                    "container" | "container_host" | "http_proxy_runtime"
                )
            }) {
                return Err(XllmError::Capability(format!(
                    "runtime `{}` is planned but not implemented",
                    v.get("kind").and_then(Yaml::as_str).unwrap()
                )));
            }
            let mut r: RuntimeConfig =
                serde_yaml::from_value(v.clone()).map_err(|e| ctx.err("runtime", e.to_string()))?;
            r.validate(false).map_err(|e| match e {
                XllmError::Config { reason, .. } => ctx.err("runtime", reason),
                e => e,
            })?;
            r.resolve_paths(&base_dir);
            Some(r)
        }
    };
    let provider = match m.get("provider") {
        None | Some(Yaml::Null) => None,
        Some(v) => Some(parse_provider(&ctx, "provider", v)?),
    };
    let model = ctx
        .get_str("", m, "model")?
        .filter(|s| !s.trim().is_empty());
    let file_model = ctx
        .get_str("", m, "file_model")?
        .filter(|s| !s.trim().is_empty());
    let max_tokens = ctx.get_u32("", m, "max_tokens")?;
    let max_tool_iterations = ctx.get_u32("", m, "max_tool_iterations")?;
    let llm_timeout = ctx.get_u64("", m, "llm_timeout")?;
    let context_window = ctx.get_u32("", m, "context_window")?;
    let context_yield_ratio = ctx.get_f32("", m, "context_yield_ratio")?;
    if context_yield_ratio.is_some_and(|r| !(r > 0.0 && r <= 1.0)) {
        return Err(ctx.err("context_yield_ratio", "must be in (0, 1]"));
    }
    let max_consecutive_errors = ctx.get_u32("", m, "max_consecutive_errors")?;
    if max_consecutive_errors == Some(0) {
        return Err(ctx.err("max_consecutive_errors", "must be at least 1"));
    }
    let timeout = ctx.get_u64("", m, "timeout")?;
    let runs_dir = match m.get("runs_dir") {
        None => None,
        Some(Yaml::Null) => Some(RunsDirSetting::Disabled),
        Some(Yaml::String(s)) => {
            if s.trim().eq_ignore_ascii_case("none") {
                Some(RunsDirSetting::Disabled)
            } else if s.trim().is_empty() {
                return Err(ctx.err("runs_dir", "must be a path or `none`"));
            } else {
                Some(RunsDirSetting::Path {
                    path: resolve_config_path(s, &base_dir),
                })
            }
        }
        Some(other) => {
            return Err(ctx.err(
                "runs_dir",
                format!("expected a path string or `none`, got {}", yaml_kind(other)),
            ))
        }
    };
    let loop_model = match ctx.get_str("", m, "loop_model")? {
        None => None,
        Some(s) => Some(LoopModel::parse(&s).ok_or_else(|| {
            ctx.err(
                "loop_model",
                format!("unsupported loop_model `{s}` (supported: function_call, behavior)"),
            )
        })?),
    };
    let run_logs = match ctx.get_str("", m, "run_logs")? {
        None => None,
        Some(s) => Some(RunLogLevel::parse(&s).ok_or_else(|| {
            ctx.err(
                "run_logs",
                format!("unsupported run_logs `{s}` (supported: debug, info, warn, result)"),
            )
        })?),
    };
    let result_format = match ctx.get_str("", m, "result_format")? {
        None => None,
        Some(s) => {
            Some(ResultFormat::parse(&s).map_err(|e| ctx.err("result_format", e.to_string()))?)
        }
    };
    let json = ctx.get_bool("", m, "json")?;
    let json_schema = match m.get("json_schema") {
        None | Some(Yaml::Null) => None,
        Some(v @ Yaml::Mapping(_)) => Some(
            serde_json::to_value(v).map_err(|e| ctx.err("json_schema", e.to_string()))?,
        ),
        Some(other) => {
            return Err(ctx.err(
                "json_schema",
                format!("expected a JSON Schema object, got {}", yaml_kind(other)),
            ))
        }
    };
    let tools = match m.get("tools") {
        None | Some(Yaml::Null) => None,
        Some(v) => Some(parse_tools_config(&ctx, "tools", v)?),
    };
    let prompt = match m.get("prompt") {
        None | Some(Yaml::Null) => None,
        Some(v) => {
            let pm = ctx.expect_map("prompt", v)?;
            ctx.check_keys(
                "prompt",
                pm,
                &["mode", "select", "groups", "sections", "tools", "system"],
            )?;
            let mode = match ctx.get_str("prompt", pm, "mode")? {
                None => None,
                Some(s) => Some(match s.trim().to_ascii_lowercase().as_str() {
                    "standard" => PromptMode::Standard,
                    "custom" => PromptMode::Custom,
                    other => {
                        return Err(ctx.err(
                            "prompt.mode",
                            format!("unsupported mode `{other}` (supported: standard, custom)"),
                        ))
                    }
                }),
            };
            let select = ctx
                .get_str("prompt", pm, "select")?
                .filter(|s| !s.trim().is_empty());
            let system = ctx.get_str("prompt", pm, "system")?;
            let mut groups = BTreeMap::new();
            if let Some(gv) = pm.get("groups") {
                if !matches!(gv, Yaml::Null) {
                    let gm = ctx.expect_map("prompt.groups", gv)?;
                    for (k, v) in gm {
                        let name = k
                            .as_str()
                            .ok_or_else(|| ctx.err("prompt.groups", "group names must be strings"))?
                            .to_string();
                        let gf = format!("prompt.groups.{name}");
                        let def = match v {
                            Yaml::String(path_str) => {
                                let ext = resolve_config_path(path_str, &base_dir);
                                load_external_group(&ext, &name, path)?
                            }
                            other => parse_group(&ctx, &gf, other, path)?,
                        };
                        groups.insert(name, def);
                    }
                }
            }
            let sections = match pm.get("sections") {
                None | Some(Yaml::Null) => BTreeMap::new(),
                Some(sv) => parse_sections(&ctx, "prompt.sections", sv, path)?,
            };
            let tools = match pm.get("tools") {
                None | Some(Yaml::Null) => None,
                Some(tv) => Some(parse_tools_config(&ctx, "prompt.tools", tv)?),
            };
            if mode == Some(PromptMode::Custom) && (select.is_some() || !sections.is_empty()) {
                return Err(ctx.err(
                    "prompt.mode",
                    "mode `custom` cannot be combined with `select` or `sections` in the same file",
                ));
            }
            if mode == Some(PromptMode::Custom) && system.is_none() {
                return Err(ctx.err("prompt.system", "mode `custom` requires `prompt.system`"));
            }
            Some(PromptConfig {
                mode,
                select,
                groups,
                sections,
                tools,
                system,
            })
        }
    };

    Ok(LlmContextFile {
        runtime,
        provider,
        model,
        file_model,
        max_tokens,
        max_tool_iterations,
        llm_timeout,
        context_window,
        context_yield_ratio,
        max_consecutive_errors,
        timeout,
        runs_dir,
        loop_model,
        run_logs,
        result_format,
        json,
        json_schema,
        tools,
        prompt,
    })
}

// =========================================================================
// 配置查找与合并（F10）
// =========================================================================

/// 从 `workdir` 向上逐级查找 `.llm_context`，返回“最远父目录 → 工作目录”顺序。
pub fn discover_config_files(workdir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut cur: Option<&Path> = Some(workdir);
    while let Some(dir) = cur {
        let candidate = dir.join(LLM_CONTEXT_FILE_NAME);
        if candidate.is_file() {
            found.push(candidate);
        }
        cur = dir.parent();
    }
    found.reverse();
    found
}

/// 加载并解析所有层。
pub fn load_config_layers(workdir: &Path) -> Result<Vec<ConfigLayer>, XllmError> {
    let mut layers = Vec::new();
    for path in discover_config_files(workdir) {
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| XllmError::config(&path, "(file)", format!("cannot read: {e}")))?;
        let file = parse_llm_context_file(&path, &raw)?;
        layers.push(ConfigLayer { path, file });
    }
    Ok(layers)
}

/// 合并后的目录配置。每个可覆盖字段记录来源文件，供 status 展示。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MergedConfig {
    #[serde(default)]
    pub runtime: RuntimeConfig,
    #[serde(default)]
    pub provider: ProviderConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tool_iterations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_timeout: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    /// Share of `context_window` at which the run yields for compaction,
    /// in `(0, 1]` (default `DEFAULT_CONTEXT_YIELD_RATIO`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_yield_ratio: Option<f32>,
    /// Tool rounds in a row that may fail before the run fails (default
    /// `DEFAULT_MAX_CONSECUTIVE_ERRORS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_consecutive_errors: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_dir: Option<RunsDirSetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_model: Option<LoopModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_logs: Option<RunLogLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_format: Option<ResultFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_schema: Option<Value>,
    #[serde(default)]
    pub tools: ToolsConfig,
    #[serde(default)]
    pub prompt: PromptConfig,
    /// 字段 → 最后声明它的文件。
    #[serde(default)]
    pub sources: BTreeMap<String, String>,
    /// 参与合并的文件（祖先 → 工作目录）。
    #[serde(default)]
    pub files: Vec<String>,
}

/// 按“祖先 → 子目录”顺序合并各层。标量覆盖、对象按字段合并、列表整体替换、
/// section 按行号合并、组按名合并。
pub fn merge_config_layers(layers: &[ConfigLayer]) -> Result<MergedConfig, XllmError> {
    let mut merged = MergedConfig::default();
    for layer in layers {
        let src = layer.path.display().to_string();
        merged.files.push(src.clone());
        let f = &layer.file;
        if let Some(runtime) = &f.runtime {
            merged.runtime.merge_over(runtime);
            if runtime.workdir.is_some() && !merged.runtime.is_remote() {
                let base = layer.path.parent().unwrap_or(Path::new("."));
                merged.runtime.workdir = runtime
                    .workdir
                    .as_ref()
                    .map(|p| resolve_config_path(p, base).display().to_string());
            }
            merged.sources.insert("runtime".into(), src.clone());
        }
        if let Some(p) = &f.provider {
            // Provider 类型切换时不继承另一类型的专属字段。
            if p.kind.is_some() && p.kind != merged.provider.kind && merged.provider.kind.is_some()
            {
                merged.provider = ProviderConfig::default();
            }
            if p.kind.is_some() {
                merged.provider.kind = p.kind;
                merged.sources.insert("provider.type".into(), src.clone());
            }
            if p.session_token.is_some() {
                merged.provider.session_token = p.session_token.clone();
                merged
                    .sources
                    .insert("provider.session_token".into(), src.clone());
            }
            if p.base_url.is_some() {
                merged.provider.base_url = p.base_url.clone();
                merged
                    .sources
                    .insert("provider.base_url".into(), src.clone());
            }
            if p.api_key.is_some() {
                merged.provider.api_key = p.api_key.clone();
                merged
                    .sources
                    .insert("provider.api_key".into(), src.clone());
            }
            for (k, v) in &p.headers {
                merged.provider.headers.insert(k.clone(), v.clone());
            }
            if p.on_behalf_of.is_some() {
                merged.provider.on_behalf_of = p.on_behalf_of.clone();
                merged
                    .sources
                    .insert("provider.on_behalf_of".into(), src.clone());
            }
        }
        macro_rules! scalar {
            ($field:ident, $name:expr) => {
                if f.$field.is_some() {
                    merged.$field = f.$field.clone();
                    merged.sources.insert($name.into(), src.clone());
                }
            };
        }
        scalar!(model, "model");
        scalar!(file_model, "file_model");
        scalar!(max_tokens, "max_tokens");
        scalar!(max_tool_iterations, "max_tool_iterations");
        scalar!(llm_timeout, "llm_timeout");
        scalar!(context_window, "context_window");
        scalar!(context_yield_ratio, "context_yield_ratio");
        scalar!(max_consecutive_errors, "max_consecutive_errors");
        scalar!(timeout, "timeout");
        scalar!(runs_dir, "runs_dir");
        scalar!(loop_model, "loop_model");
        scalar!(run_logs, "run_logs");
        scalar!(result_format, "result_format");
        scalar!(json, "json");
        scalar!(json_schema, "json_schema");
        if let Some(t) = &f.tools {
            merged.tools.merge_over(t);
            merged.sources.insert("tools".into(), src.clone());
            if t.filesystem_policy.is_some() {
                merged
                    .sources
                    .insert("tools.filesystem_policy".into(), src.clone());
            }
        }
        if let Some(p) = &f.prompt {
            if p.mode.is_some() {
                merged.prompt.mode = p.mode;
                merged.sources.insert("prompt.mode".into(), src.clone());
                if p.mode == Some(PromptMode::Custom) {
                    // 切换为完整自定义：不再沿用父目录的组选择与 section 覆盖。
                    merged.prompt.select = None;
                    merged.prompt.sections.clear();
                }
                if p.mode == Some(PromptMode::Standard) {
                    merged.prompt.system = None;
                }
            }
            if p.select.is_some() {
                merged.prompt.select = p.select.clone();
                merged.sources.insert("prompt.select".into(), src.clone());
                if merged.prompt.mode == Some(PromptMode::Custom) && p.mode.is_none() {
                    // 子目录只写 select：视为回到标准模式。
                    merged.prompt.mode = Some(PromptMode::Standard);
                    merged.prompt.system = None;
                }
            }
            if p.system.is_some() {
                merged.prompt.system = p.system.clone();
                merged.sources.insert("prompt.system".into(), src.clone());
            }
            for (name, def) in &p.groups {
                match merged.prompt.groups.get_mut(name) {
                    Some(existing) => existing.merge_over(def),
                    None => {
                        merged.prompt.groups.insert(name.clone(), def.clone());
                    }
                }
                merged
                    .sources
                    .insert(format!("prompt.groups.{name}"), src.clone());
            }
            for (line, def) in &p.sections {
                merged.prompt.sections.insert(*line, def.clone());
                merged
                    .sources
                    .insert(format!("prompt.sections.{line}"), src.clone());
                if merged.prompt.mode == Some(PromptMode::Custom) && p.mode.is_none() {
                    merged.prompt.mode = Some(PromptMode::Standard);
                    merged.prompt.system = None;
                }
            }
            if let Some(t) = &p.tools {
                match &mut merged.prompt.tools {
                    Some(base) => base.merge_over(t),
                    None => merged.prompt.tools = Some(t.clone()),
                }
                merged.sources.insert("prompt.tools".into(), src.clone());
                if t.filesystem_policy.is_some() {
                    merged
                        .sources
                        .insert("prompt.tools.filesystem_policy".into(), src.clone());
                }
            }
        }
    }
    Ok(merged)
}

// =========================================================================
// 显式参数与本次输入（F02 / 命令面）
// =========================================================================

/// 显式 CLI / SDK 参数。`None` 表示未传入，不覆盖文件配置（F10）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RuntimeConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_model: Option<LoopModel>,
    /// `--tools` / `--no-tools`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    /// `--select <name>`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub select: Option<String>,
    /// `--system <text>`：完整自定义业务指令。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tool_iterations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_timeout_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_logs: Option<RunLogLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_format: Option<ResultFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_dir: Option<PathBuf>,
    /// `--json`：要求按 result_format 选出的结果是合法 JSON。
    #[serde(default)]
    pub json: bool,
    /// SDK 调用方可附带 JSON schema（转发给 Provider，不做校验）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_schema: Option<Value>,
    /// 要求 Provider 关闭的能力（如 `web_search`），透传给模型策略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disable_capabilities: Vec<String>,
    /// `--web-search`：要求模型用自带的网页搜索；当前模型不支持时报错，不换模型。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub web_search: bool,
}

/// 一个显式附件（保持命令行顺序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Attachment {
    /// `--file <path>`：文本材料。
    File { path: PathBuf },
    /// `--image <path-or-url>`。
    Image { source: String },
}

/// 本次任务的输入（F02）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskInput {
    /// 位置问题或 `--user`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// 显式附件，按命令顺序。
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// 已读取的管道文本。调用方负责“检测到管道但为空”的报错；这里也会校验。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    /// `--input-file`：结构化单次任务输入（已编译好的消息序列）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<Vec<AiMessage>>,
    /// 相对路径的基准（启动命令时的 cwd）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_dir: Option<PathBuf>,
}

impl TaskInput {
    pub fn question(text: impl Into<String>) -> Self {
        Self {
            user: Some(text.into()),
            ..Default::default()
        }
    }

    pub fn structured(messages: Vec<AiMessage>) -> Self {
        Self {
            structured: Some(messages),
            ..Default::default()
        }
    }

    pub fn with_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.attachments
            .push(Attachment::File { path: path.into() });
        self
    }

    pub fn with_image(mut self, source: impl Into<String>) -> Self {
        self.attachments.push(Attachment::Image {
            source: source.into(),
        });
        self
    }
}

/// 已读取并校验的附件记录（随 Run 保存；图片正文进入消息快照，这里只留摘要）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentRecord {
    pub index: usize,
    pub kind: String,
    /// 材料标签（文件名或 URL）。
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// 已加载的附件内容（内存）。
#[derive(Debug, Clone)]
pub enum LoadedAttachment {
    Text { label: String, text: String },
    Image { label: String, source: ResourceRef },
}

/// 图片 MIME 由扩展名判定（首版 PNG / JPEG / WebP）。
pub fn image_mime_from_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn is_url(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

/// What a Session Bin manifest records of a program entry: its length and
/// modification time, which a hard link shares with the program and a copy
/// keeps.
pub fn session_program_stamp(path: &Path) -> std::io::Result<String> {
    let meta = std::fs::metadata(path)?;
    let modified = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Ok(format!("{}:{modified}", meta.len()))
}

/// 读取所有显式附件，保留顺序；任一附件不可用即报错，不会丢弃附件继续。
pub fn load_attachments(
    attachments: &[Attachment],
    base_dir: &Path,
) -> Result<(Vec<LoadedAttachment>, Vec<AttachmentRecord>), XllmError> {
    let mut loaded = Vec::new();
    let mut records = Vec::new();
    for (index, att) in attachments.iter().enumerate() {
        match att {
            Attachment::File { path } => {
                let abs = if path.is_absolute() {
                    path.clone()
                } else {
                    normalize_path(&base_dir.join(path))
                };
                let meta = std::fs::metadata(&abs).map_err(|e| {
                    XllmError::Input(format!(
                        "--file {}: cannot read (resolved to {}): {e}",
                        path.display(),
                        abs.display()
                    ))
                })?;
                if !meta.is_file() {
                    return Err(XllmError::Input(format!(
                        "--file {}: not a regular file (resolved to {})",
                        path.display(),
                        abs.display()
                    )));
                }
                if meta.len() as usize > MAX_TEXT_ATTACHMENT_BYTES {
                    return Err(XllmError::Input(format!(
                        "--file {}: {} bytes exceeds the {} byte limit; split the material or trim it",
                        path.display(),
                        meta.len(),
                        MAX_TEXT_ATTACHMENT_BYTES
                    )));
                }
                let bytes = std::fs::read(&abs)?;
                let text = String::from_utf8(bytes.clone()).map_err(|_| {
                    XllmError::Input(format!(
                        "--file {}: not valid UTF-8 text; first version only accepts text files (use --image for pictures)",
                        path.display()
                    ))
                })?;
                let label = abs
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                records.push(AttachmentRecord {
                    index,
                    kind: "file".into(),
                    label: label.clone(),
                    path: Some(abs.display().to_string()),
                    mime: Some("text/plain".into()),
                    bytes: Some(meta.len()),
                    sha256: Some(sha256_hex(&bytes)),
                });
                loaded.push(LoadedAttachment::Text { label, text });
            }
            Attachment::Image { source } => {
                if is_url(source) {
                    records.push(AttachmentRecord {
                        index,
                        kind: "image".into(),
                        label: source.clone(),
                        path: None,
                        mime: None,
                        bytes: None,
                        sha256: None,
                    });
                    loaded.push(LoadedAttachment::Image {
                        label: source.clone(),
                        source: ResourceRef::url(source.clone(), None),
                    });
                    continue;
                }
                let p = Path::new(source);
                let abs = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    normalize_path(&base_dir.join(p))
                };
                let mime = image_mime_from_path(&abs).ok_or_else(|| {
                    XllmError::Input(format!(
                        "--image {source}: unsupported image format (first version supports PNG, JPEG, WebP)"
                    ))
                })?;
                let meta = std::fs::metadata(&abs).map_err(|e| {
                    XllmError::Input(format!(
                        "--image {source}: cannot read (resolved to {}): {e}",
                        abs.display()
                    ))
                })?;
                if meta.len() as usize > MAX_IMAGE_ATTACHMENT_BYTES {
                    return Err(XllmError::Input(format!(
                        "--image {source}: {} bytes exceeds the {} byte limit; shrink the image",
                        meta.len(),
                        MAX_IMAGE_ATTACHMENT_BYTES
                    )));
                }
                let bytes = std::fs::read(&abs)?;
                let label = abs
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| source.clone());
                records.push(AttachmentRecord {
                    index,
                    kind: "image".into(),
                    label: label.clone(),
                    path: Some(abs.display().to_string()),
                    mime: Some(mime.to_string()),
                    bytes: Some(meta.len()),
                    sha256: Some(sha256_hex(&bytes)),
                });
                loaded.push(LoadedAttachment::Image {
                    label,
                    source: ResourceRef::base64(
                        mime.to_string(),
                        general_purpose::STANDARD.encode(&bytes),
                    ),
                });
            }
        }
    }
    Ok((loaded, records))
}

// =========================================================================
// 有效配置（合并 + 选组 + CLI）
// =========================================================================

/// 执行限制（F08）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunLimits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    pub max_tool_iterations: u32,
    pub timeout_secs: u64,
    pub llm_timeout_secs: u64,
    /// Model context window in tokens (`context_window`). When set, the run
    /// yields for compaction at `context_yield_ratio` of it and never sends
    /// a request that cannot fit; unknown windows only rely on the
    /// provider's structured refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window_tokens: Option<u32>,
    /// `context_yield_ratio`; absent means `DEFAULT_CONTEXT_YIELD_RATIO`
    /// (records written before the key existed included).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_yield_ratio: Option<f32>,
    /// `max_consecutive_errors`; absent means `DEFAULT_MAX_CONSECUTIVE_ERRORS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_consecutive_errors: Option<u32>,
}

/// 展开后的单个工具。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedTool {
    pub name: String,
    pub description: String,
    pub args_schema: Value,
    /// 来源描述（`groupname:bash` / `mcp:<url>` / `name:<x>`）。
    pub source: String,
}

/// 最终工具配置（F04），随 Run 保存。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EffectiveTools {
    pub enabled: bool,
    #[serde(default)]
    pub filesystem_policy: FilesystemPolicy,
    pub tools2actions: bool,
    /// 声明的来源（展开前）。
    #[serde(default)]
    pub tool_sources: Vec<ToolSource>,
    #[serde(default)]
    pub action_sources: Vec<ToolSource>,
    /// 展开后的原生 tools。
    #[serde(default)]
    pub native: Vec<ResolvedTool>,
    /// 展开后的 behavior actions。
    #[serde(default)]
    pub actions: Vec<ResolvedTool>,
    #[serde(default)]
    pub bash_tools: Vec<BashToolManual>,
    /// `shell` 的执行模式与时限。
    #[serde(default)]
    pub shell: ShellSettings,
    /// shell 是否属于本次实际可用能力（tools 或 actions 中任一）。
    pub exec_enabled: bool,
    /// 各字段的决定来源。
    #[serde(default)]
    pub sources: BTreeMap<String, String>,
}

impl EffectiveTools {
    pub fn all_names(&self) -> Vec<String> {
        self.native
            .iter()
            .chain(self.actions.iter())
            .map(|t| t.name.clone())
            .collect()
    }
}

/// 本次 Run 的有效执行配置（随 Run 保存，resume 时不重新计算）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectiveConfig {
    pub runtime: RuntimeConfig,
    pub runtime_descriptor: RuntimeDescriptor,
    pub provider: ProviderConfig,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_model: Option<String>,
    pub loop_model: LoopModel,
    pub limits: RunLimits,
    pub run_logs: RunLogLevel,
    pub result_format: ResultFormat,
    pub json: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_schema: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disable_capabilities: Vec<String>,
    /// 模型自带的网页搜索（`--web-search`）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub web_search: bool,
    pub tools: EffectiveTools,
    /// 参与合并的配置文件。
    #[serde(default)]
    pub config_files: Vec<String>,
    /// 字段 → 来源（文件路径 / `cli` / `default`）。
    #[serde(default)]
    pub sources: BTreeMap<String, String>,
}

impl EffectiveConfig {
    /// 上下文压缩的摘要模型：经 AICC 时用 `llm.summarize` 别名，直连
    /// OpenAI 兼容端点时只能用本次 Run 的模型。
    pub fn summary_model(&self) -> String {
        match self.provider.effective_kind() {
            ProviderKind::Buckyos => crate::llm_compress::SUMMARIZE_MODEL_ALIAS.to_string(),
            ProviderKind::Openai => self.model.clone(),
        }
    }
}

/// 计算工具配置（不展开来源）：产品默认 → 顶层 tools → 选中组 tools →
/// prompt.tools → CLI 开关。
pub fn compute_tools_config(
    merged: &MergedConfig,
    group: Option<&GroupDef>,
    cli_tools: Option<bool>,
    include_group: bool,
) -> (ToolsConfig, BTreeMap<String, String>) {
    let mut cfg = ToolsConfig::default();
    let mut sources = BTreeMap::new();
    let top_src = merged
        .sources
        .get("tools")
        .cloned()
        .unwrap_or_else(|| "default".into());
    cfg.merge_over(&merged.tools);
    for key in [
        "enabled",
        "tools2actions",
        "tools",
        "actions",
        "bash_tools",
        "shell",
    ] {
        sources.insert(key.to_string(), top_src.clone());
    }
    sources.insert(
        "filesystem_policy".into(),
        merged
            .sources
            .get("tools.filesystem_policy")
            .cloned()
            .unwrap_or_else(|| "default".into()),
    );
    if include_group {
        if let Some(gt) = group.and_then(|g| g.tools.as_ref()) {
            cfg.merge_over(gt);
            let gsrc = "selected group".to_string();
            if gt.enabled.is_some() {
                sources.insert("enabled".into(), gsrc.clone());
            }
            if gt.filesystem_policy.is_some() {
                sources.insert("filesystem_policy".into(), gsrc.clone());
            }
            if gt.tools2actions.is_some() {
                sources.insert("tools2actions".into(), gsrc.clone());
            }
            if gt.tools.is_some() {
                sources.insert("tools".into(), gsrc.clone());
            }
            if gt.actions.is_some() {
                sources.insert("actions".into(), gsrc.clone());
            }
            if gt.bash_tools.is_some() {
                sources.insert("bash_tools".into(), gsrc);
            }
        }
    }
    if let Some(pt) = &merged.prompt.tools {
        cfg.merge_over(pt);
        let psrc = merged
            .sources
            .get("prompt.tools")
            .cloned()
            .unwrap_or_else(|| "prompt.tools".into());
        if pt.enabled.is_some() {
            sources.insert("enabled".into(), psrc.clone());
        }
        if pt.filesystem_policy.is_some() {
            sources.insert(
                "filesystem_policy".into(),
                merged
                    .sources
                    .get("prompt.tools.filesystem_policy")
                    .cloned()
                    .unwrap_or_else(|| psrc.clone()),
            );
        }
        if pt.tools2actions.is_some() {
            sources.insert("tools2actions".into(), psrc.clone());
        }
        if pt.tools.is_some() {
            sources.insert("tools".into(), psrc.clone());
        }
        if pt.actions.is_some() {
            sources.insert("actions".into(), psrc.clone());
        }
        if pt.bash_tools.is_some() {
            sources.insert("bash_tools".into(), psrc);
        }
    }
    if let Some(b) = cli_tools {
        cfg.enabled = Some(b);
        sources.insert("enabled".into(), "cli".into());
    }
    (cfg, sources)
}

// =========================================================================
// 模板变量（F11.4）
// =========================================================================

/// 模板变量来源：内置 `runtime.*` 由系统提供；`env.*` 只按显式引用读取。
#[derive(Debug, Clone, Default)]
pub struct TemplateEnv {
    pub runtime: BTreeMap<String, String>,
    used: Arc<Mutex<BTreeMap<String, String>>>,
}

impl TemplateEnv {
    pub fn for_new_run(info: &RuntimeInfo) -> Self {
        Self {
            runtime: info.template_values(),
            used: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// 已被模板引用过的变量及其值（随 Run 保存）。
    pub fn used_vars(&self) -> BTreeMap<String, String> {
        self.used.lock().expect("template env lock").clone()
    }

    fn lookup(&self, name: &str, source: &str) -> Result<String, XllmError> {
        let value = if let Some(key) = name.strip_prefix("runtime.") {
            self.runtime
                .get(key)
                .cloned()
                .ok_or_else(|| XllmError::Template {
                    origin: source.to_string(),
                    reason: format!(
                        "unknown runtime variable `{name}` (available: {})",
                        self.runtime
                            .keys()
                            .map(|k| format!("runtime.{k}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                })?
        } else if let Some(key) = name.strip_prefix("env.") {
            std::env::var(key).map_err(|_| XllmError::Template {
                origin: source.to_string(),
                reason: format!("environment variable `{key}` is not set (referenced as `{name}`)"),
            })?
        } else {
            return Err(XllmError::Template {
                origin: source.to_string(),
                reason: format!("unknown template variable `{name}` (use `runtime.*` or `env.*`)"),
            });
        };
        self.used
            .lock()
            .expect("template env lock")
            .insert(name.to_string(), value.clone());
        Ok(value)
    }

    /// 渲染 `{{ name }}`。`\{{` 输出字面 `{{`。替换值不递归解释。
    pub fn render(&self, text: &str, source: &str) -> Result<String, XllmError> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        loop {
            let Some(pos) = rest.find("{{") else {
                out.push_str(rest);
                break;
            };
            // 转义：`\{{`
            if pos > 0 && rest.as_bytes()[pos - 1] == b'\\' {
                out.push_str(&rest[..pos - 1]);
                out.push_str("{{");
                rest = &rest[pos + 2..];
                continue;
            }
            out.push_str(&rest[..pos]);
            let after = &rest[pos + 2..];
            let Some(end) = after.find("}}") else {
                return Err(XllmError::Template {
                    origin: source.to_string(),
                    reason: "unterminated `{{` placeholder".to_string(),
                });
            };
            let name = after[..end].trim();
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
            {
                return Err(XllmError::Template {
                    origin: source.to_string(),
                    reason: format!("invalid placeholder `{{{{{name}}}}}`"),
                });
            }
            out.push_str(&self.lookup(name, source)?);
            rest = &after[end + 2..];
        }
        Ok(out)
    }
}

// =========================================================================
// 提示词组装（F11）
// =========================================================================

/// 一个 section 的最终形态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionRender {
    pub line: u32,
    pub name: String,
    /// 用户可编辑文本（模板渲染后）。`None` = 未声明或被清空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_text: Option<String>,
    /// 用户文本来源（文件路径 / 组名）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_source: Option<String>,
    /// 系统依据生效配置生成的说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_text: Option<String>,
}

impl SectionRender {
    pub fn is_empty(&self) -> bool {
        self.user_text
            .as_deref()
            .map(|s| s.trim().is_empty())
            .unwrap_or(true)
            && self
                .system_text
                .as_deref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
    }
}

/// 组装后的提示词计划（随 Run 保存，resume 直接使用）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PromptPlan {
    pub mode: PromptMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub loop_model: LoopModel,
    #[serde(default)]
    pub sections: Vec<SectionRender>,
    /// 完整自定义业务提示词（渲染后）及来源。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_system_source: Option<String>,
    pub runtime_protocol: String,
    pub protocol_version: String,
    /// 最终 system 提示词。
    pub system_prompt: String,
    /// 本次任务要求（渲染后）；`None` 表示由 stdin 或结构化输入提供。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_request: Option<String>,
    /// `explicit` / `group_default` / `stdin` / `structured`。
    pub user_request_source: String,
    /// 已使用的模板变量与值。
    #[serde(default)]
    pub template_vars: BTreeMap<String, String>,
    /// 本次 runtime 变量全集。
    #[serde(default)]
    pub runtime_vars: BTreeMap<String, String>,
}

/// 渲染单个 action 的调用形式（behavior 协议说明）。
fn render_action_usage(tool: &ResolvedTool) -> String {
    let props = tool
        .args_schema
        .get("properties")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let required: Vec<String> = tool
        .args_schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let body_arg = action_body_arg(&tool.name, &tool.args_schema);
    let mut attrs = Vec::new();
    let mut child_tags = Vec::new();
    for (k, v) in &props {
        if Some(k.as_str()) == body_arg.as_deref() {
            continue;
        }
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("string");
        let opt = if required.contains(k) { "" } else { "?" };
        if matches!(ty, "string" | "integer" | "number" | "boolean") {
            attrs.push(format!("{k}{opt}=\"<{ty}>\""));
        } else {
            child_tags.push(format!("<{k}{opt}><![CDATA[<json {ty}>]]></{k}>"));
        }
    }
    let attr_str = if attrs.is_empty() {
        String::new()
    } else {
        format!(" {}", attrs.join(" "))
    };
    let form = if let Some(b) = &body_arg {
        if child_tags.is_empty() {
            format!(
                "<{n}{a}><![CDATA[<{b} value>]]></{n}>",
                n = tool.name,
                a = attr_str,
                b = b
            )
        } else {
            format!(
                "<{n}{a}>{c}<{b}><![CDATA[...]]></{b}></{n}>",
                n = tool.name,
                a = attr_str,
                c = child_tags.join(""),
                b = b
            )
        }
    } else if child_tags.is_empty() {
        format!("<{n}{a}/>", n = tool.name, a = attr_str)
    } else {
        format!(
            "<{n}{a}>{c}</{n}>",
            n = tool.name,
            a = attr_str,
            c = child_tags.join("")
        )
    };
    let mut lines = vec![format!("- {form}")];
    if let Some(b) = &body_arg {
        if child_tags.is_empty() {
            lines.push(format!(
                "  Body/CDATA contains only the raw value of `{b}`; do not include the field name or a `{b}:` prefix."
            ));
        }
    }
    let desc = tool.description.trim();
    if !desc.is_empty() {
        lines.push(format!("  {desc}"));
    }
    for (k, v) in &props {
        if let Some(d) = v.get("description").and_then(Value::as_str) {
            lines.push(format!("  {k}: {d}"));
        }
    }
    lines.join("\n")
}

/// 决定哪个参数由 XML 元素正文承载：优先 `command` / `content` / `text`，
/// 否则取唯一的必填 string 参数。
fn action_body_arg(name: &str, schema: &Value) -> Option<String> {
    let props = schema.get("properties").and_then(Value::as_object)?;
    for cand in ["command", "content", "text", "body", "query", "message"] {
        if props.contains_key(cand) {
            return Some(cand.to_string());
        }
    }
    let _ = name;
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let string_required: Vec<&str> = required
        .iter()
        .copied()
        .filter(|k| {
            props
                .get(*k)
                .and_then(|v| v.get("type"))
                .and_then(Value::as_str)
                == Some("string")
        })
        .collect();
    if string_required.len() == 1 {
        return Some(string_required[0].to_string());
    }
    None
}

/// 生成运行时协议（F11.2）。由 loop_model、实际可用能力与输出约束决定。
pub fn build_runtime_protocol(loop_model: LoopModel, tools: &EffectiveTools, json: bool) -> String {
    build_runtime_protocol_for(&HostProtocolFlavor::OneShot, loop_model, tools, json)
}

/// Who a hosted run talks to (the opening of the runtime protocol). xllm's
/// own runs are one-shot tasks; a host with a longer conversation (an Agent
/// Session) words the opening itself — whether the agent may wait for the
/// user is the host's rule, not xllm's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum HostProtocolFlavor {
    #[default]
    OneShot,
    Session {
        intro: String,
    },
}

pub fn build_runtime_protocol_for(
    flavor: &HostProtocolFlavor,
    loop_model: LoopModel,
    tools: &EffectiveTools,
    json: bool,
) -> String {
    let mut s = String::new();
    if let HostProtocolFlavor::Session { intro } = flavor {
        s.push_str(intro.trim_end());
        s.push('\n');
    } else {
        s.push_str(&format!(
        "You are running inside xllm ({RUNTIME_PROTOCOL_VERSION}), a one-shot task runner: complete the task given in the user message and deliver one final result. There is no follow-up conversation, so do not ask the user questions; if something essential is missing, state it in the final result. Use only the material provided and the results you obtain during this run; distinguish verified facts from assumptions.\n"
    ));
    }
    match loop_model {
        LoopModel::FunctionCall => {
            if tools.enabled && !tools.native.is_empty() {
                s.push_str("\nExecution loop (native function calling):\n");
                s.push_str("- When you need to act, call one or more of the provided tools; their results are returned to you and you decide the next step. Only the tools declared for this run exist.\n");
                s.push_str("- A failed tool call is not the end of the task: read the error, adjust, and continue within the tool iteration limit.\n");
                if tools.native.iter().any(|tool| tool.name == "report") {
                    s.push_str("- Submit a report with report({report: \"free text or Markdown\", artifacts: [\"relative/file\" or \"cyfile:…\"], result: <optional JSON>, is_end: false}). Omitted is_end means false: it records progress without ending the context or sending a user message.\n");
                    s.push_str("- To request completion, call report with is_end: true and a nonempty final report. The host validates and persists it, returns the tool receipt, and completes the current context without another model reply. It skips later calls in that batch; a rejected report returns an error and can be corrected.\n");
                    s.push_str("- Final report delivery and Session completion follow the host policy. Child contexts return to their caller. Plain assistant text with no tool calls yields the current Turn; it completes a Session only when the host permits ordinary Done completion.\n");
                } else {
                    s.push_str("- When the task is complete, reply with the final result as plain assistant text and no tool calls. That text is delivered verbatim to the caller.\n");
                }
            } else {
                s.push_str("\nExecution loop: no tools or actions are available in this run. Answer directly in a single reply; do not request or describe tool calls. Your reply is delivered verbatim to the caller.\n");
            }
            if json {
                s.push_str("\nOutput constraint: the final reply MUST be exactly one valid JSON value with no surrounding prose or code fences.\n");
            }
        }
        LoopModel::Behavior => {
            let has_actions = tools.enabled && !tools.actions.is_empty();
            let has_native = tools.enabled && !tools.native.is_empty();
            s.push_str("\nExecution loop (behavior protocol): every reply MUST be one XML document with this shape:\n");
            s.push_str("<response>\n  <observation>what the previous action results tell you (omit on the first step)</observation>\n  <intent>the next move, in one short sentence</intent>\n");
            if has_actions {
                s.push_str("  <actions>\n    ...zero or more actions, executed in order...\n  </actions>\n");
            }
            s.push_str("  <report end=\"true\"><![CDATA[the complete final result]]></report>\n</response>\n");
            s.push_str("Rules:\n");
            s.push_str("- <report> or <report end=\"false\"> submits a progress report. Use <report end=\"true\"> only to submit the complete, nonempty final result and request completion. The final report content is delivered verbatim to the caller.\n");
            s.push_str("- A final report cannot share a reply with actions, native tool calls, or a nonempty next_behavior. Observe action results before submitting it. Use only true or false for end and at most one report per reply.\n");
            s.push_str("- A reply without actions, native tool calls, next_behavior or a final report (a progress report alone, or nothing) yields: this context stops and waits for new input, such as the result of work it started that is still running or a new message. Never yield while there is work you can do now.\n");
            s.push_str("- next_behavior is reserved for host scheduling, including WAIT_USER_MSG; END and done are invalid. A report without end=\"true\" never implies completion.\n");
            if matches!(flavor, HostProtocolFlavor::Session { .. }) {
                s.push_str("- When the session requires a work outcome, include outcome=\"succeeded\", outcome=\"failed\" or outcome=\"blocked\" on the final <report end=\"true\">. Only a final report can carry an outcome.\n");
                s.push_str("- A report may include sibling <artifacts> containing a JSON array of relative file paths and <result> containing any JSON value. These require a report in the same response. The host validates and persists the submission; completion applies to the current context, with child reports returned to their caller.\n");
                s.push_str("- Yielding is how you wait for work this session started (tasks, sub sessions): the session wakes you with its result. When nothing it started is running, the session ends the Turn instead.\n");
            }
            if has_actions {
                s.push_str("- To act, put one or more actions inside <actions>; the results come back in the next message. You may include a progress report with end=\"false\".\n");
                s.push_str("- Actions run in order; the first failed action stops the rest of that step. Read the error, adjust, and continue within the tool iteration limit.\n");
                s.push_str("- Only the actions listed below exist; do not invent others. Put multi-line or special-character values inside <![CDATA[ ... ]]>.\n");
                s.push_str("Available actions:\n");
                for t in &tools.actions {
                    s.push_str(&render_action_usage(t));
                    s.push('\n');
                }
                if has_native {
                    s.push_str("- Native function-call tools are also declared for this run; a reply that uses them is treated as a step with actions.\n");
                }
            } else if has_native {
                // No XML actions, but tools: the run acts through them (a
                // run told it has nothing to act with ends at its first step).
                s.push_str("- To act, call one or more of the native function-call tools declared for this run (never inside <actions>); their results come back to you and you may call more. Only the declared tools exist.\n");
                s.push_str("- A failed tool call is not the end of the task: read the error, adjust, and continue within the tool iteration limit.\n");
                s.push_str("- A reply without tool calls is the <response> document of the step: submit <report end=\"true\"> with the complete final result only after you have done the work and observed the results; a reply without it yields.\n");
            } else {
                s.push_str("- No actions or tools are available in this run: reply with a single <response> whose <report end=\"true\"> contains the complete final result. Do not include <actions>.\n");
            }
            if json {
                s.push_str("- Output constraint: the content of the final <report end=\"true\"> MUST be exactly one valid JSON value.\n");
            }
        }
    }
    s
}

/// 依据生效工具生成 `rules`（30）的系统说明。
fn build_rules_system_text(loop_model: LoopModel, tools: &EffectiveTools) -> String {
    if !tools.enabled || (tools.native.is_empty() && tools.actions.is_empty()) {
        return "Capabilities for this run: no tools or actions can be called. Work only with the material submitted in this task.".to_string();
    }
    let mut lines = Vec::new();
    if !tools.native.is_empty() {
        lines.push(format!(
            "Native tools available in this run ({}): {}",
            loop_model.as_str(),
            tools
                .native
                .iter()
                .map(|t| t.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !tools.actions.is_empty() {
        lines.push(format!(
            "Behavior actions available in this run: {}",
            tools
                .actions
                .iter()
                .map(|t| t.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if tools.tools2actions {
        lines.push("Configured tools were converted into actions; call them through the XML action protocol, not through native function calls.".to_string());
    }
    if tools
        .native
        .iter()
        .chain(&tools.actions)
        .any(|tool| tool.source == "groupname:bash" || tool.source == "groupname:bash_core")
    {
        lines.push(match tools.filesystem_policy {
            FilesystemPolicy::Workspace => "Builtin file tools and shell's cwd are restricted to the working directory. Shell commands are not sandboxed and run with the current user's permissions.",
            FilesystemPolicy::Unrestricted => "Builtin file tools and shell's cwd may access paths outside the working directory, subject to the current user's operating-system permissions. Relative paths default to the working directory.",
        }.to_string());
    }
    lines.push("Do not claim a tool or command exists unless it is listed here.".to_string());
    lines.join("\n")
}

/// The capabilities line of a run with the model's own web search on.
pub const WEB_SEARCH_CAPABILITY: &str = "Web search is on for this run: the provider's built-in web search stays available whatever this prompt says about tools and actions. Besides the submitted material, search the web when the task needs current or outside information, and give the full URL of every web page you rely on, exactly as the search returned it.";

/// `capabilities`（30）的系统说明：工具，以及开启时模型自带的网页搜索。
fn build_capabilities_text(loop_model: LoopModel, tools: &EffectiveTools, web_search: bool) -> String {
    let mut text = build_rules_system_text(loop_model, tools);
    if web_search {
        text.push('\n');
        text.push_str(WEB_SEARCH_CAPABILITY);
    }
    text
}

/// 依据 shell 是否启用与 bash_tools 生成 `cmd_manual`（40）的系统说明。
fn build_cmd_manual_system_text(tools: &EffectiveTools) -> Option<String> {
    if !tools.enabled || !tools.exec_enabled {
        return None;
    }
    let mut s = String::from(
        "Commands run through `shell` in the working directory with the PATH inherited from the invoking shell. Documented commands:\n",
    );
    if tools.bash_tools.is_empty() {
        s.push_str("(no additional commands documented; standard commands on PATH may be used)\n");
    }
    for m in &tools.bash_tools {
        s.push_str(&format!(
            "- {}: {} Command: `{}`.{}\n",
            m.name,
            m.description.trim(),
            m.command,
            m.usage
                .as_deref()
                .map(|u| format!(" Usage: `{u}`."))
                .unwrap_or_default()
        ));
    }
    Some(s.trim_end().to_string())
}

pub(crate) fn build_contexts_system_text(
    env: &TemplateEnv,
    referenced: &BTreeMap<String, String>,
) -> Option<String> {
    let mut lines = Vec::new();
    for (key, label) in [
        ("current_time", "Current time"),
        ("timezone", "Timezone"),
        ("os", "Operating system"),
        ("cwd", "Working directory"),
        ("id", "Runtime"),
        ("kind", "Execution mechanism"),
        ("arch", "Architecture"),
        ("hostname", "Hostname"),
        ("shell", "Shell"),
        ("baseline", "Environment baseline"),
        ("tools", "Available tools"),
    ] {
        if referenced.contains_key(&format!("runtime.{key}")) {
            continue;
        }
        if let Some(v) = env.runtime.get(key) {
            if key == "baseline" && v.is_empty() {
                continue;
            }
            lines.push(format!("{label}: {v}"));
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

/// The prompt group a task assembles: `--select` over `prompt.select`; none
/// in custom mode (`--system`, or `prompt.mode: custom` without `--select`).
fn select_prompt_group(
    merged: &MergedConfig,
    overrides: &TaskOverrides,
) -> Result<Option<String>, XllmError> {
    let custom = overrides.system.is_some()
        || (overrides.select.is_none() && merged.prompt.mode == Some(PromptMode::Custom));
    if custom {
        return Ok(None);
    }
    let Some(sel) = overrides
        .select
        .clone()
        .or_else(|| merged.prompt.select.clone())
    else {
        return Ok(None);
    };
    if !merged.prompt.groups.contains_key(&sel) {
        let available: Vec<String> = merged.prompt.groups.keys().cloned().collect();
        let src = if overrides.select.is_some() {
            "cli:--select".to_string()
        } else {
            merged
                .sources
                .get("prompt.select")
                .cloned()
                .unwrap_or_default()
        };
        return Err(XllmError::Config {
            file: src,
            field: "prompt.select".into(),
            reason: format!(
                "prompt group `{sel}` does not exist (available: {})",
                if available.is_empty() {
                    "none".to_string()
                } else {
                    available.join(", ")
                }
            ),
        });
    }
    Ok(Some(sel))
}

/// 组装参数。
pub struct PromptAssembly<'a> {
    pub merged: &'a MergedConfig,
    pub overrides: &'a TaskOverrides,
    pub group_name: Option<&'a str>,
    pub group: Option<&'a GroupDef>,
    pub loop_model: LoopModel,
    pub tools: &'a EffectiveTools,
    pub env: &'a TemplateEnv,
    pub json: bool,
}

/// 按 F11.2 的步骤组装 system 提示词与组默认任务。
pub fn assemble_prompt(a: &PromptAssembly<'_>) -> Result<PromptPlan, XllmError> {
    let runtime_protocol = build_runtime_protocol(a.loop_model, a.tools, a.json);
    let mode = if a.overrides.system.is_some() {
        PromptMode::Custom
    } else if a.overrides.select.is_some() {
        PromptMode::Standard
    } else {
        a.merged.prompt.mode.unwrap_or(PromptMode::Standard)
    };

    let mut sections: Vec<SectionRender> = Vec::new();
    let mut custom_system = None;
    let mut custom_system_source = None;

    if mode == PromptMode::Custom {
        let (text, source) = if let Some(s) = &a.overrides.system {
            (s.clone(), "cli:--system".to_string())
        } else {
            let src = a
                .merged
                .sources
                .get("prompt.system")
                .cloned()
                .unwrap_or_else(|| "prompt.system".into());
            let text = a
                .merged
                .prompt
                .system
                .clone()
                .ok_or_else(|| XllmError::Config {
                    file: src.clone(),
                    field: "prompt.system".into(),
                    reason: "mode `custom` requires `prompt.system`".into(),
                })?;
            (text, src)
        };
        let rendered = a.env.render(&text, &source)?;
        custom_system = Some(rendered);
        custom_system_source = Some(source);
    } else {
        // 1) 系统默认（无用户文本）→ 组 → 目录级覆盖。
        let mut user_texts: BTreeMap<u32, (Option<String>, Option<String>, String)> =
            BTreeMap::new(); // line -> (name, text, source)
        if let Some(g) = a.group {
            for (line, def) in &g.sections {
                user_texts.insert(
                    *line,
                    (
                        def.name.clone(),
                        def.text.clone(),
                        format!("group:{}", a.group_name.unwrap_or("?")),
                    ),
                );
            }
        }
        for (line, def) in &a.merged.prompt.sections {
            let entry = user_texts
                .entry(*line)
                .or_insert((None, None, def.source.clone()));
            if def.name.is_some() {
                entry.0 = def.name.clone();
            }
            if def.text.is_some() {
                entry.1 = def.text.clone();
                entry.2 = def.source.clone();
            }
        }
        // 2) 固定行号始终存在（系统说明可能填充）。
        for line in [10u32, 20, 30, 40, 100] {
            user_texts
                .entry(line)
                .or_insert((None, None, "default".into()));
        }
        // 3) 渲染模板。
        for (line, (name, text, source)) in user_texts {
            let rendered = match text {
                Some(t) if !t.trim().is_empty() => {
                    Some(a.env.render(&t, &format!("{source} (section {line})"))?)
                }
                _ => None,
            };
            sections.push(SectionRender {
                line,
                name: name.unwrap_or_else(|| section_default_name(line)),
                user_text: rendered,
                user_source: Some(source),
                system_text: None,
            });
        }
    }

    // 组默认任务要求也支持模板。
    let group_default_user = match a.group.and_then(|g| g.default_user.as_ref()) {
        Some(t) if !t.trim().is_empty() => Some(a.env.render(
            t,
            &format!("group:{}:default_user", a.group_name.unwrap_or("?")),
        )?),
        _ => None,
    };

    // 4) 系统说明填入对应行号（在用户文本合并与渲染之后）。
    let referenced = a.env.used_vars();
    if mode == PromptMode::Standard {
        for sec in sections.iter_mut() {
            sec.system_text = match sec.line {
                20 => build_contexts_system_text(a.env, &referenced),
                30 => Some(build_capabilities_text(
                    a.loop_model,
                    a.tools,
                    a.overrides.web_search,
                )),
                40 => build_cmd_manual_system_text(a.tools),
                _ => None,
            };
            if sec.line == 40 && !a.tools.exec_enabled {
                // shell 未启用：不提供命令手册，也不把用户写的命令描述为可执行能力。
                sec.user_text = None;
            }
        }
    }

    // 5) 拼接 system。
    let mut system_prompt = String::new();
    match mode {
        PromptMode::Custom => {
            if let Some(cs) = &custom_system {
                system_prompt.push_str(cs.trim_end());
                system_prompt.push_str("\n\n");
            }
            // 自定义模式仍需说明实际能力。
            system_prompt.push_str("## capabilities\n");
            system_prompt.push_str(&build_capabilities_text(
                a.loop_model,
                a.tools,
                a.overrides.web_search,
            ));
            if let Some(m) = build_cmd_manual_system_text(a.tools) {
                system_prompt.push_str("\n\n");
                system_prompt.push_str(&m);
            }
            system_prompt.push_str("\n\n");
        }
        PromptMode::Standard => {
            for sec in &sections {
                if sec.is_empty() {
                    continue;
                }
                system_prompt.push_str(&format!("## {}\n", sec.name));
                if let Some(u) = &sec.user_text {
                    system_prompt.push_str(u.trim_end());
                    system_prompt.push('\n');
                }
                if let Some(s) = &sec.system_text {
                    system_prompt.push_str(s.trim_end());
                    system_prompt.push('\n');
                }
                system_prompt.push('\n');
            }
        }
    }
    system_prompt.push_str("## runtime_protocol\n");
    system_prompt.push_str(runtime_protocol.trim_end());
    system_prompt.push('\n');

    Ok(PromptPlan {
        mode,
        group: a.group_name.map(str::to_string),
        loop_model: a.loop_model,
        sections,
        custom_system,
        custom_system_source,
        runtime_protocol,
        protocol_version: RUNTIME_PROTOCOL_VERSION.to_string(),
        system_prompt,
        user_request: group_default_user,
        user_request_source: "group_default".into(),
        template_vars: a.env.used_vars(),
        runtime_vars: a.env.runtime.clone(),
    })
}

// =========================================================================
// XML 小工具（behavior 动作解析与 result.<path> 提取共用）
// =========================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlElement {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    /// 原始正文（未做 CDATA / 实体处理）。
    pub body: String,
    pub self_closing: bool,
}

impl XmlElement {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// 正文文本：CDATA 取原文，否则反转义。
    pub fn text(&self) -> String {
        element_text(&self.body)
    }

    /// 直接子元素。
    pub fn children(&self) -> Vec<XmlElement> {
        scan_xml_elements(&self.body)
    }
}

pub fn xml_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// CDATA-aware 正文文本。
pub fn element_text(body: &str) -> String {
    let t = body.trim();
    if let Some(inner) = t.strip_prefix("<![CDATA[") {
        if let Some(inner) = inner.strip_suffix("]]>") {
            return inner.to_string();
        }
    }
    // 多段 CDATA 混排：逐段处理。
    if t.contains("<![CDATA[") {
        let mut out = String::new();
        let mut rest = t;
        while let Some(pos) = rest.find("<![CDATA[") {
            out.push_str(&xml_unescape(&rest[..pos]));
            let after = &rest[pos + 9..];
            match after.find("]]>") {
                Some(end) => {
                    out.push_str(&after[..end]);
                    rest = &after[end + 3..];
                }
                None => {
                    out.push_str(after);
                    rest = "";
                }
            }
        }
        out.push_str(&xml_unescape(rest));
        return out;
    }
    xml_unescape(t)
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' || c == ':'
}

/// 扫描 `input` 的直接子元素（跳过 CDATA / 注释 / 处理指令；容忍缺失闭合标签）。
pub fn scan_xml_elements(input: &str) -> Vec<XmlElement> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(rel) = input[i..].find('<') else {
            break;
        };
        let start = i + rel;
        let rest = &input[start..];
        if rest.starts_with("<![CDATA[") {
            i = match rest.find("]]>") {
                Some(e) => start + e + 3,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("<!--") {
            i = match rest.find("-->") {
                Some(e) => start + e + 3,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") || rest.starts_with("</") {
            i = match rest.find('>') {
                Some(e) => start + e + 1,
                None => bytes.len(),
            };
            continue;
        }
        // 标签名
        let mut chars = rest[1..].char_indices();
        let Some((_, c0)) = chars.next() else { break };
        if !is_name_start(c0) {
            i = start + 1;
            continue;
        }
        let mut name_end = 1 + c0.len_utf8();
        for (idx, c) in chars {
            if is_name_char(c) {
                name_end = 1 + idx + c.len_utf8();
            } else {
                break;
            }
        }
        let name = rest[1..name_end].to_string();
        // 属性
        let mut attrs = Vec::new();
        let mut j = name_end;
        let tag_rest = rest.as_bytes();
        let mut self_closing = false;
        let mut closed = false;
        while j < tag_rest.len() {
            let c = tag_rest[j] as char;
            if c.is_whitespace() {
                j += 1;
                continue;
            }
            if c == '/' && tag_rest.get(j + 1) == Some(&b'>') {
                self_closing = true;
                j += 2;
                closed = true;
                break;
            }
            if c == '>' {
                j += 1;
                closed = true;
                break;
            }
            // attr name
            let an_start = j;
            while j < tag_rest.len() {
                let ch = tag_rest[j] as char;
                if ch.is_whitespace() || ch == '=' || ch == '>' || ch == '/' {
                    break;
                }
                j += 1;
            }
            let an = rest[an_start..j].to_string();
            if an.is_empty() {
                j += 1;
                continue;
            }
            while j < tag_rest.len() && (tag_rest[j] as char).is_whitespace() {
                j += 1;
            }
            if tag_rest.get(j) == Some(&b'=') {
                j += 1;
                while j < tag_rest.len() && (tag_rest[j] as char).is_whitespace() {
                    j += 1;
                }
                let quote = tag_rest.get(j).copied();
                if quote == Some(b'"') || quote == Some(b'\'') {
                    let q = quote.unwrap() as char;
                    let v_start = j + 1;
                    let v_end = rest[v_start..]
                        .find(q)
                        .map(|e| v_start + e)
                        .unwrap_or(tag_rest.len());
                    attrs.push((an, xml_unescape(&rest[v_start..v_end])));
                    j = (v_end + 1).min(tag_rest.len());
                } else {
                    let v_start = j;
                    while j < tag_rest.len() {
                        let ch = tag_rest[j] as char;
                        if ch.is_whitespace() || ch == '>' || ch == '/' {
                            break;
                        }
                        j += 1;
                    }
                    attrs.push((an, xml_unescape(&rest[v_start..j])));
                }
            } else {
                attrs.push((an, String::new()));
            }
        }
        if !closed {
            break;
        }
        let body_start = start + j;
        if self_closing {
            out.push(XmlElement {
                name,
                attrs,
                body: String::new(),
                self_closing: true,
            });
            i = body_start;
            continue;
        }
        // 找匹配的闭合标签（同名嵌套计数，跳过 CDATA）。
        let mut depth = 1usize;
        let mut k = body_start;
        let mut body_end = input.len();
        let mut after_close = input.len();
        while k < input.len() {
            let Some(rel) = input[k..].find('<') else {
                break;
            };
            let p = k + rel;
            let r = &input[p..];
            if r.starts_with("<![CDATA[") {
                k = match r.find("]]>") {
                    Some(e) => p + e + 3,
                    None => input.len(),
                };
                continue;
            }
            if r.starts_with("<!--") {
                k = match r.find("-->") {
                    Some(e) => p + e + 3,
                    None => input.len(),
                };
                continue;
            }
            let close_prefix = format!("</{name}");
            let open_prefix = format!("<{name}");
            if r.starts_with(&close_prefix)
                && r[close_prefix.len()..]
                    .chars()
                    .next()
                    .map(|c| c == '>' || c.is_whitespace())
                    .unwrap_or(false)
            {
                depth -= 1;
                let gt = r.find('>').map(|e| p + e + 1).unwrap_or(input.len());
                if depth == 0 {
                    body_end = p;
                    after_close = gt;
                    break;
                }
                k = gt;
                continue;
            }
            if r.starts_with(&open_prefix)
                && r[open_prefix.len()..]
                    .chars()
                    .next()
                    .map(|c| c == '>' || c == '/' || c.is_whitespace())
                    .unwrap_or(false)
            {
                // 自闭合的同名标签不增加深度。
                let gt = r.find('>').map(|e| p + e + 1).unwrap_or(input.len());
                let is_self = input[p..gt].trim_end_matches('>').ends_with('/');
                if !is_self {
                    depth += 1;
                }
                k = gt;
                continue;
            }
            k = p + 1;
        }
        out.push(XmlElement {
            name,
            attrs,
            body: input[body_start..body_end].to_string(),
            self_closing: false,
        });
        i = after_close;
    }
    out
}

/// 去掉 ```xml / ```json / ``` 围栏。
pub fn strip_code_fences(text: &str) -> String {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix("```") {
        let rest = match rest.find('\n') {
            Some(nl) => &rest[nl + 1..],
            None => rest,
        };
        let rest = rest.trim_end();
        let rest = rest.strip_suffix("```").unwrap_or(rest);
        return rest.trim().to_string();
    }
    t.to_string()
}

// =========================================================================
// Behavior 动作解析器（动态标签集）
// =========================================================================

/// 解析 xllm behavior 协议响应。识别的动作标签由本次生效的 actions 决定；
/// 不在集合内的标签仍会生成一次调用，让 ToolManager 返回“tool not found”
/// 供模型纠正，而不是静默跳过。
#[derive(Debug, Clone, Default)]
pub struct XllmActionParser {
    /// action 名 → args schema。
    pub actions: BTreeMap<String, Value>,
}

impl XllmActionParser {
    pub fn new(actions: &[ResolvedTool]) -> Self {
        Self {
            actions: actions
                .iter()
                .map(|t| (t.name.clone(), t.args_schema.clone()))
                .collect(),
        }
    }

    fn coerce(schema: Option<&Value>, raw: String) -> Value {
        let ty = schema
            .and_then(|s| s.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("string");
        match ty {
            "integer" => raw
                .trim()
                .parse::<i64>()
                .map(Value::from)
                .unwrap_or(Value::String(raw)),
            "number" => raw
                .trim()
                .parse::<f64>()
                .map(Value::from)
                .unwrap_or(Value::String(raw)),
            "boolean" => match raw.trim() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => Value::String(raw),
            },
            "object" | "array" => {
                serde_json::from_str::<Value>(raw.trim()).unwrap_or(Value::String(raw))
            }
            _ => Value::String(raw),
        }
    }

    fn element_to_call(&self, el: &XmlElement, auto_id: &mut u32) -> AiToolCall {
        let schema = self.actions.get(&el.name);
        let props = schema
            .and_then(|s| s.get("properties"))
            .and_then(Value::as_object);
        let mut args: HashMap<String, Value> = HashMap::new();
        let mut call_id = None;
        for (k, v) in &el.attrs {
            if k == "call_id" {
                call_id = Some(v.clone());
                continue;
            }
            args.insert(
                k.clone(),
                Self::coerce(props.and_then(|p| p.get(k)), v.clone()),
            );
        }
        let children = el.children();
        if !children.is_empty() {
            for child in &children {
                args.insert(
                    child.name.clone(),
                    Self::coerce(props.and_then(|p| p.get(&child.name)), child.text()),
                );
            }
        } else if !el.body.trim().is_empty() {
            let body_arg = schema.and_then(|s| action_body_arg(&el.name, s));
            let text = el.text();
            match body_arg {
                Some(b) if !args.contains_key(&b) => {
                    args.insert(b, Value::String(text));
                }
                _ => {
                    if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text.trim()) {
                        for (k, v) in obj {
                            args.entry(k).or_insert(v);
                        }
                    } else if let Some(b) = body_arg {
                        args.entry(b).or_insert(Value::String(text));
                    } else {
                        args.insert("body".to_string(), Value::String(text));
                    }
                }
            }
        }
        *auto_id += 1;
        AiToolCall {
            name: el.name.clone(),
            args,
            call_id: call_id.unwrap_or_else(|| format!("action-{auto_id}")),
        }
    }
}

impl LLMResultParser for XllmActionParser {
    fn parse(&self, response: &AiResponse) -> Result<LLMBehaviorResult, String> {
        let raw_text = response.message.text_content();
        let provider_calls = response.message.tool_calls();
        if raw_text.trim().is_empty() && provider_calls.is_empty() {
            return Err("empty response: no text and no tool_calls".to_string());
        }
        let unfenced = strip_code_fences(&raw_text);
        let top = scan_xml_elements(&unfenced);
        let region_el = top.iter().find(|e| e.name == "response").cloned();
        let region_children = match &region_el {
            Some(r) => r.children(),
            None => top.clone(),
        };
        let first_text = |name: &str| -> Option<String> {
            region_children
                .iter()
                .find(|e| e.name == name)
                .map(|e| e.text().trim().to_string())
                .filter(|s| !s.is_empty())
        };
        // `<intent>` is the protocol tag; `<intent>` stays as a legacy alias.
        let thought = first_text("intent").or_else(|| first_text("thinking"));
        let observation = first_text("observation");
        if region_children
            .iter()
            .filter(|el| el.name == "next_behavior")
            .count()
            > 1
        {
            return Err("a decision must contain at most one next_behavior".into());
        }
        let next_behavior = first_text("next_behavior");
        let reports: Vec<_> = region_children
            .iter()
            .filter(|e| e.name == "report")
            .collect();
        if reports.len() > 1 {
            return Err("a decision must contain at most one report".into());
        }
        let self_report = reports.first().map(|e| e.text());
        let report_attr = |name: &str| -> Result<Option<&str>, String> {
            let Some(report) = reports.first() else {
                return Ok(None);
            };
            let mut attrs = report.attrs.iter().filter(|(key, _)| key == name);
            let value = attrs.next().map(|(_, value)| value.as_str());
            if attrs.next().is_some() {
                return Err(format!("report has duplicate {name} attributes"));
            }
            Ok(value)
        };
        let report_end = match report_attr("end")? {
            None | Some("false") => false,
            Some("true") => true,
            Some(_) => return Err("report end must be true or false".into()),
        };
        let report_outcome = report_attr("outcome")?.map(str::to_owned);
        let report_payload = |name: &str| -> Result<Option<Value>, String> {
            let elements: Vec<_> = region_children
                .iter()
                .filter(|el| el.name == name)
                .collect();
            if elements.len() > 1 {
                return Err(format!("a decision must contain at most one {name}"));
            }
            let Some(element) = elements.first() else {
                return Ok(None);
            };
            if self_report.is_none() {
                return Err(format!("{name} requires a report in the same decision"));
            }
            serde_json::from_str(&element.text())
                .map(Some)
                .map_err(|error| format!("invalid report {name} JSON: {error}"))
        };
        let report_artifacts = report_payload("artifacts")?
            .map(serde_json::from_value::<Vec<String>>)
            .transpose()
            .map_err(|error| format!("report artifacts must be an array of strings: {error}"))?;
        let report_result = with_report_artifacts(report_payload("result")?, report_artifacts)?;

        let mut do_actions = Vec::new();
        let mut auto_id = 0u32;
        let action_elements: Vec<_> = region_children
            .iter()
            .filter(|el| el.name == "actions")
            .flat_map(XmlElement::children)
            .collect();
        if report_end
            && (!action_elements.is_empty()
                || region_children
                    .iter()
                    .any(|el| el.name == "actions" && !el.body.trim().is_empty()))
        {
            return Err("a final report cannot be combined with actions".into());
        }
        for el in action_elements {
            do_actions.push(self.element_to_call(&el, &mut auto_id));
        }
        if !provider_calls.is_empty() {
            do_actions = provider_calls;
        }
        let result = LLMBehaviorResult {
            do_actions,
            next_behavior,
            assistant_text: raw_text,
            observation,
            thought,
            self_report,
            report_end,
            report_outcome,
            report_result,
        };
        result.validate()?;
        Ok(result)
    }
}

/// Key of the report attachments inside `report_result` (`<artifacts>`):
/// files relative to the work directory or object ids.
pub const REPORT_ARTIFACTS_KEY: &str = "artifacts";

/// `report_result` with the `<artifacts>` of the same report folded in under
/// [`REPORT_ARTIFACTS_KEY`]. A `<result>` given together with artifacts must
/// be a JSON object; `null` counts as no result.
fn with_report_artifacts(
    result: Option<Value>,
    artifacts: Option<Vec<String>>,
) -> Result<Option<Value>, String> {
    let Some(artifacts) = artifacts else {
        return Ok(result);
    };
    let mut object = match result {
        None | Some(Value::Null) => serde_json::Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => return Err("a report result given with artifacts must be a JSON object".into()),
    };
    if object.contains_key(REPORT_ARTIFACTS_KEY) {
        return Err(format!(
            "report result must not carry `{REPORT_ARTIFACTS_KEY}` when <artifacts> is given"
        ));
    }
    object.insert(REPORT_ARTIFACTS_KEY.to_string(), json!(artifacts));
    Ok(Some(Value::Object(object)))
}

/// The report attachments carried in a `report_result` (see
/// [`REPORT_ARTIFACTS_KEY`]).
pub fn report_artifacts(result: Option<&Value>) -> Vec<String> {
    result
        .and_then(|r| r.get(REPORT_ARTIFACTS_KEY))
        .and_then(|a| serde_json::from_value(a.clone()).ok())
        .unwrap_or_default()
}

/// A `report_result` taken apart again: its attachments and the `<result>`
/// value without them (`None` when nothing else was given).
pub fn split_report_result(result: Option<&Value>) -> (Vec<String>, Option<Value>) {
    let artifacts = report_artifacts(result);
    let rest = match result {
        Some(Value::Object(map)) if map.contains_key(REPORT_ARTIFACTS_KEY) => {
            let mut map = map.clone();
            map.remove(REPORT_ARTIFACTS_KEY);
            (!map.is_empty()).then_some(Value::Object(map))
        }
        other => other.cloned(),
    };
    (artifacts, rest)
}

// =========================================================================
// 观察者（F09）：SDK 只发事件，由调用方决定 stderr 详略。
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPhase {
    PreparingInput,
    FileModel,
    WaitingModel,
    ExecutingTool,
    CompactingContext,
    SavingResult,
}

impl RunPhase {
    pub fn label(&self) -> &'static str {
        match self {
            RunPhase::PreparingInput => "preparing input",
            RunPhase::FileModel => "analyzing attachments with file model",
            RunPhase::WaitingModel => "waiting for model",
            RunPhase::ExecutingTool => "executing tool",
            RunPhase::CompactingContext => "compacting context",
            RunPhase::SavingResult => "saving result",
        }
    }
}

#[derive(Debug, Clone)]
pub enum RunEvent {
    Phase {
        phase: RunPhase,
        detail: String,
    },
    LlmStarted {
        model: String,
    },
    LlmFinished {
        ok: bool,
        elapsed_ms: u64,
    },
    ToolStarted {
        name: String,
        call_id: String,
        command: Option<String>,
    },
    ToolFinished {
        name: String,
        call_id: String,
        command: Option<String>,
        ok: bool,
        duration_ms: u64,
    },
    Warning(String),
    Debug(String),
}

pub trait RunObserver: Send + Sync {
    fn on_event(&self, run_id: &str, event: RunEvent);
}

pub struct NoopRunObserver;

impl RunObserver for NoopRunObserver {
    fn on_event(&self, _run_id: &str, _event: RunEvent) {}
}

struct ObserverWorklog {
    run_id: String,
    observer: Arc<dyn RunObserver>,
    llm_started_at: Mutex<Option<u64>>,
    tool_commands: Mutex<HashMap<String, String>>,
}

#[async_trait]
impl WorklogSink for ObserverWorklog {
    async fn emit(&self, event: WorkEvent) {
        let ev = match event {
            WorkEvent::LLMStarted { model, .. } => {
                *self.llm_started_at.lock().expect("lock") = Some(now_ms());
                Some(RunEvent::LlmStarted { model })
            }
            WorkEvent::LLMFinished { ok, .. } => {
                let started = self.llm_started_at.lock().expect("lock").take();
                Some(RunEvent::LlmFinished {
                    ok,
                    elapsed_ms: started.map(|s| now_ms().saturating_sub(s)).unwrap_or(0),
                })
            }
            WorkEvent::LLMInferenceFailed { error, .. } => {
                Some(RunEvent::Warning(format!("model request failed: {error}")))
            }
            WorkEvent::ToolCallPlanned {
                tool,
                call_id,
                args,
                ..
            } => {
                let command = if tool == TOOL_SHELL {
                    args.get("command")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                } else {
                    None
                };
                let mut commands = self.tool_commands.lock().expect("lock");
                commands.remove(&call_id);
                if let Some(command) = &command {
                    commands.insert(call_id.clone(), command.clone());
                }
                Some(RunEvent::ToolStarted {
                    name: tool,
                    call_id,
                    command,
                })
            }
            WorkEvent::ToolCallFinished {
                tool,
                call_id,
                ok,
                duration_ms,
                ..
            } => Some(RunEvent::ToolFinished {
                name: tool,
                command: self.tool_commands.lock().expect("lock").remove(&call_id),
                call_id,
                ok,
                duration_ms,
            }),
            WorkEvent::ToolCallFailed {
                tool,
                call_id,
                message,
                ..
            } => Some(RunEvent::ToolFinished {
                name: format!("{tool} ({message})"),
                command: self.tool_commands.lock().expect("lock").remove(&call_id),
                call_id,
                ok: false,
                duration_ms: 0,
            }),
            WorkEvent::OutputParseFailed { error, .. } => {
                Some(RunEvent::Warning(format!("response parse failed: {error}")))
            }
            WorkEvent::ToolDispatchFailed {
                tool,
                call_id,
                message,
                ..
            } => {
                self.tool_commands.lock().expect("lock").remove(&call_id);
                Some(RunEvent::Warning(format!(
                    "tool `{tool}` dispatch failed: {message}"
                )))
            }
            WorkEvent::CheckpointFailed { error, .. } => {
                Some(RunEvent::Warning(format!("checkpoint failed: {error}")))
            }
            WorkEvent::ContextRewritten {
                from_messages,
                to_messages,
                ..
            } => Some(RunEvent::Debug(format!(
                "context rewritten: {from_messages} -> {to_messages} messages"
            ))),
            WorkEvent::SelfReportSet { chars, .. } => {
                Some(RunEvent::Debug(format!("report set ({chars} chars)")))
            }
        };
        if let Some(ev) = ev {
            self.observer.on_event(&self.run_id, ev);
        }
    }
}

// =========================================================================
// 工具装配（F04）
// =========================================================================

/// 运行环境注入：LLM 客户端工厂、具名工具、观察者。
#[derive(Clone)]
pub struct XllmDeps {
    pub llm_factory: Arc<dyn LlmClientFactory>,
    /// `tools: - name: xxx` 可选择的具名工具。
    pub host_tools: HashMap<String, Arc<dyn AgentTool>>,
    pub observer: Arc<dyn RunObserver>,
    /// 锁目录（默认 `~/.xllm/locks`）。
    pub lock_dir: Option<PathBuf>,
    /// 执行体（默认按 `.llm_context` 的 runtime 配置构造）。
    pub runtime: Option<Arc<dyn AgentRuntime>>,
    /// How a `remote_node` runtime reaches Node Executors (stream + App
    /// session token); provided by a BuckyOS host. `None`: `remote_node` is a
    /// Capability error.
    pub node_executor: Option<Arc<dyn crate::runtime::node::NodeExecutorConnector>>,
    /// 宿主可访问 buckyos task-mgr 时注入的 task 解析器（long-tool TODO §4）；
    /// 进程内 task-mgr 总是存在。
    pub buckyos_tasks: Option<Arc<dyn RunningTaskResolver>>,
    /// The task manager of this process (`local:` tasks): one per process,
    /// so a task outlives the run (and the tool set) that handed it over.
    /// Every `shell` command that outlives its wait becomes a task here; a
    /// host hands them to the OS before it ends (`release_running`).
    pub local_tasks: Arc<InProcessTaskManager>,
    /// What the model was already shown of results' hints and dedup keys
    /// (`once` per session, `dedup` per run). `None`: one in memory per
    /// tool set.
    pub hint_ledger: Option<Arc<dyn HintLedger>>,
    pub runtime_env: BTreeMap<String, String>,
    pub runtime_path_prefix: Vec<PathBuf>,
    /// 为 true 时不获取工作目录互斥锁（宿主自行协调，例如 libOpenDAN 的
    /// 多个 session 共享 workspace，由活动视图避让）。
    pub skip_workdir_lock: bool,
    /// Opening of the runtime protocol of hosted runs (`prepare_hosted`).
    pub host_protocol: HostProtocolFlavor,
    /// Which of xllm's own sections a hosted run appends after the host's
    /// system text (`prepare_hosted`). Default: all of them.
    pub host_prompt_sections: HostPromptSections,
    /// Host facts appended to the `shell` tool's description (e.g. the
    /// commands its PATH provides). Part of the tool schema: keep it stable.
    pub shell_note: Option<String>,
    /// The command that follows a `shell` task when the task tools are not
    /// offered (`group:bash_core`), e.g. `agent-session task`: it must reach
    /// this run's task resolver through `XLLM_TASK_ENDPOINT`. `None`:
    /// `bash_core` keeps the task tools.
    pub task_cli: Option<String>,
    /// Reads the URLs `read` does not read itself (`obj://`, `cyfs://`,
    /// `https://`, another device's `file://`): the host's object resolver.
    /// `None`: `read` refuses them.
    pub url_reader: Option<Arc<dyn crate::read_tool::UrlReader>>,
}

/// The sections xllm appends to a hosted run's system text. A host that
/// states the capabilities, commands and loop rules itself (an Agent
/// Session's UI conversation) turns them off; xllm still computes the
/// runtime protocol and records it in run.json (`prompt.runtime_protocol`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostPromptSections {
    /// `## capabilities`: the tools of the run and the filesystem policy.
    pub capabilities: bool,
    /// `## cmd_manual`: the documented commands (`bash_tools`).
    pub cmd_manual: bool,
    /// `## runtime_protocol`: the loop rules. Only a function call loop can
    /// run without it (the behavior loop's reply shape is defined there).
    pub runtime_protocol: bool,
}

impl Default for HostPromptSections {
    fn default() -> Self {
        Self {
            capabilities: true,
            cmd_manual: true,
            runtime_protocol: true,
        }
    }
}

impl HostPromptSections {
    pub const NONE: Self = Self {
        capabilities: false,
        cmd_manual: false,
        runtime_protocol: false,
    };
}

impl Default for XllmDeps {
    fn default() -> Self {
        Self {
            llm_factory: Arc::new(DefaultLlmClientFactory),
            host_tools: HashMap::new(),
            observer: Arc::new(NoopRunObserver),
            lock_dir: None,
            runtime: None,
            node_executor: None,
            buckyos_tasks: None,
            local_tasks: InProcessTaskManager::new(),
            hint_ledger: None,
            runtime_env: BTreeMap::new(),
            runtime_path_prefix: Vec::new(),
            skip_workdir_lock: false,
            host_protocol: HostProtocolFlavor::OneShot,
            host_prompt_sections: HostPromptSections::default(),
            shell_note: None,
            task_cli: None,
            url_reader: None,
        }
    }
}

impl XllmDeps {
    /// 测试 / 宿主直接注入一个 LlmClient（忽略 Provider 配置）。
    pub fn with_llm(mut self, llm: Arc<dyn LlmClient>) -> Self {
        self.llm_factory = Arc::new(FixedLlmClientFactory { llm });
        self
    }

    pub fn with_observer(mut self, observer: Arc<dyn RunObserver>) -> Self {
        self.observer = observer;
        self
    }

    pub fn with_host_tool(mut self, tool: Arc<dyn AgentTool>) -> Self {
        let name = tool.spec().name;
        self.host_tools.insert(name, tool);
        self
    }

    pub fn with_lock_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.lock_dir = Some(dir.into());
        self
    }

    pub fn with_runtime(mut self, runtime: Arc<dyn AgentRuntime>) -> Self {
        self.runtime = Some(runtime);
        self
    }

    pub fn with_node_executor(
        mut self,
        connector: Arc<dyn crate::runtime::node::NodeExecutorConnector>,
    ) -> Self {
        self.node_executor = Some(connector);
        self
    }

    fn effective_lock_dir(&self) -> PathBuf {
        self.lock_dir
            .clone()
            .unwrap_or_else(|| resolve_config_path(DEFAULT_LOCK_DIR, Path::new("/")))
    }
}

/// 把 waist 的 ToolManager 接到一组 `AgentTool` 上；同时记录产物路径。
pub struct XllmToolManager {
    workdir: PathBuf,
    runner: Option<Arc<dyn BashRunner>>,
    descriptor: Option<RuntimeDescriptor>,
    info: Option<RuntimeInfo>,
    tools: BTreeMap<String, Arc<dyn AgentTool>>,
    /// Tool calls dispatched so far (`SessionRuntimeContext.tool_call_index`).
    tool_call_index: AtomicU32,
    session_template: SessionRuntimeContext,
    artifacts: Mutex<Vec<String>>,
    /// In-process task manager of this run (`shell` auto mode, task tools).
    tasks: Arc<InProcessTaskManager>,
    /// The run the tools belong to (execution directories).
    run: RunBindingSlot,
    resolver: Arc<CompositeTaskResolver>,
    /// The task CLI bridge over `resolver` (`bash_core` with a task
    /// command); served as long as this manager lives.
    task_bridge: Option<crate::task_bridge::TaskBridge>,
    /// How long a call waits for a task its tool handed the work to before
    /// it returns "still running" (`RuntimeConfig.task_wait_ms`).
    task_wait_ms: AtomicU64,
    /// The call a previous executor may have started (resume, see
    /// [`XllmToolManager::set_recovering`]): its call id and the runtime's
    /// account of it.
    recovering: Mutex<Option<(String, String)>>,
    /// Hints / dedup keys already shown (see [`crate::hints`]).
    hints: Arc<dyn HintLedger>,
    /// Whether a tool's schema offers `intent` (the runtime's standard
    /// tools: optional); taken out before the tool runs.
    intent: BTreeMap<String, IntentPolicy>,
    /// The intent each call stated, by call id.
    intents: Mutex<BTreeMap<String, String>>,
    /// Resume: the specs saved with the run, shown instead of the tools'
    /// own (freeze TODO F6).
    advertised: Option<BTreeMap<String, ToolSpecLite>>,
}

impl XllmToolManager {
    pub fn new(workdir: PathBuf, run_id: &str, loop_model: LoopModel) -> Self {
        Self::with_run_binding(
            workdir,
            run_id,
            loop_model,
            new_run_binding_slot(),
            InProcessTaskManager::new(),
            None,
        )
    }

    pub fn with_run_binding(
        workdir: PathBuf,
        run_id: &str,
        loop_model: LoopModel,
        run: RunBindingSlot,
        tasks: Arc<InProcessTaskManager>,
        buckyos_tasks: Option<Arc<dyn RunningTaskResolver>>,
    ) -> Self {
        let mut resolver = CompositeTaskResolver::new(tasks.clone(), run.clone());
        if let Some(b) = buckyos_tasks {
            resolver = resolver.with_buckyos(b);
        }
        Self {
            workdir,
            runner: None,
            descriptor: None,
            info: None,
            tools: BTreeMap::new(),
            tool_call_index: AtomicU32::new(0),
            session_template: SessionRuntimeContext {
                trace_id: run_id.to_string(),
                agent_name: "xllm".to_string(),
                behavior: loop_model.as_str().to_string(),
                tool_call_index: 0,
                wakeup_id: String::new(),
                session_id: run_id.to_string(),
                read_token_limit: crate::DEFAULT_READ_TOKEN_LIMIT,
            },
            artifacts: Mutex::new(Vec::new()),
            tasks,
            run,
            resolver: Arc::new(resolver),
            task_bridge: None,
            task_wait_ms: AtomicU64::new(DEFAULT_TASK_WAIT_MS),
            recovering: Mutex::new(None),
            hints: MemoryHintLedger::new(),
            intent: BTreeMap::new(),
            intents: Mutex::new(BTreeMap::new()),
            advertised: None,
        }
    }

    /// The ledger hints and dedup keys are kept in.
    pub fn set_hint_ledger(&mut self, ledger: Arc<dyn HintLedger>) {
        self.hints = ledger;
    }

    pub fn hint_ledger(&self) -> Arc<dyn HintLedger> {
        self.hints.clone()
    }

    /// The history was rewritten (compression, a derived context): results
    /// shown before are no longer in it.
    pub fn clear_dedup(&self) {
        self.hints.clear(HINT_NS_DEDUP);
    }

    /// Tokens one result takes at most (the session's read limit, see
    /// [`crate::text_budget`]).
    pub fn result_budget(&self) -> u32 {
        self.session_template.effective_read_token_limit()
    }

    /// The per-result budget (`0`: the default).
    pub fn set_result_budget(&mut self, tokens: u32) {
        self.session_template.read_token_limit = tokens;
    }

    /// Whether `tool`'s schema offers `intent`.
    pub fn set_intent_policy(&mut self, tool: &str, policy: IntentPolicy) {
        if policy == IntentPolicy::Off {
            self.intent.remove(tool);
        } else {
            self.intent.insert(tool.to_string(), policy);
        }
    }

    pub fn intent_policy(&self, tool: &str) -> IntentPolicy {
        self.intent.get(tool).copied().unwrap_or_default()
    }

    /// The intent call `call_id` stated, if any.
    pub fn intent_of(&self, call_id: &str) -> Option<String> {
        self.intents.lock().expect("intents").get(call_id).cloned()
    }

    /// The runtime's wait budget for a task inside one call.
    pub fn set_task_wait_ms(&self, ms: u64) {
        self.task_wait_ms
            .store(ms.clamp(1, MAX_IN_TOOL_WAIT_MS), Ordering::SeqCst);
    }

    pub fn task_wait_ms(&self) -> u64 {
        self.task_wait_ms.load(Ordering::SeqCst)
    }

    /// Resume: `call_id` may have been started by a previous executor
    /// (the first call without a result in the resumed snapshot, see
    /// `exec_tracking::in_flight_call`); `reason` is the runtime's account
    /// of it. When the waist dispatches it again, the manager first looks
    /// for the task it became, runs it again only when the tool is
    /// idempotent, and otherwise answers `Unresolved` with `reason`.
    pub fn set_recovering(&self, call_id: &str, reason: String) {
        *self.recovering.lock().expect("recovering") = Some((call_id.to_string(), reason));
    }

    fn take_recovering(&self, call_id: &str) -> Option<String> {
        let mut slot = self.recovering.lock().expect("recovering");
        match slot.as_ref() {
            Some((id, _)) if id == call_id => slot.take().map(|(_, reason)| reason),
            _ => None,
        }
    }

    /// What became of a call a previous executor may have started: the
    /// task it became (`shell`: `local:shell:<call_id>`, read from its
    /// execution directory), `None` to run it again (idempotent tool), or
    /// `Unresolved` with the runtime's account.
    async fn recover_call(
        &self,
        call: &AiToolCall,
        tool: &dyn AgentTool,
        reason: String,
    ) -> Option<Observation> {
        if call.name == TOOL_SHELL {
            let task_id = format!(
                "{}shell:{}",
                crate::tasks::LOCAL_TASK_PREFIX,
                call.call_id
            );
            let state = self.resolver.state(&task_id).await;
            if matches!(state, TaskState::Finished(_)) {
                return Some(task_state_observation_via(
                    &call.call_id,
                    &task_id,
                    &state,
                    &self.resolver.followup(),
                ));
            }
        }
        if tool.idempotent() {
            return None;
        }
        Some(Observation::Unresolved {
            call_id: call.call_id.clone(),
            reason,
            effect_unknown: true,
        })
    }

    /// Serve this run's task resolver to commands (`XLLM_TASK_ENDPOINT`)
    /// and word task hints for `cli`. `None` when no bridge can be served
    /// here (the caller keeps the task tools then).
    pub fn serve_task_bridge(&mut self, cli: &str) -> Option<String> {
        if self.task_bridge.is_none() {
            match crate::task_bridge::serve(self.resolver.clone()) {
                Ok(bridge) => self.task_bridge = Some(bridge),
                Err(e) => {
                    log::warn!("task bridge not served: {e}");
                    return None;
                }
            }
        }
        self.resolver
            .set_followup(crate::task_model::TaskFollowup::Command(cli.to_string()));
        self.task_bridge.as_ref().map(|b| b.endpoint().to_string())
    }

    /// The task manager `shell` hands long commands to.
    pub fn tasks(&self) -> Arc<InProcessTaskManager> {
        self.tasks.clone()
    }

    /// The resolver this run's tasks are followed with (task tools, task
    /// CLI bridge, the host after the run).
    pub fn resolver(&self) -> Arc<dyn RunningTaskResolver> {
        self.resolver.clone()
    }

    pub fn run_binding(&self) -> RunBindingSlot {
        self.run.clone()
    }

    /// Wait for the task a tool handed its work to: until the task ends,
    /// `wait_ms`, the 30 minute cap or the run deadline, then the task's
    /// state ("still running" with how to follow it, when it did not end);
    /// an interrupt / finish cancels the wait only.
    async fn wait_in_tool(
        &self,
        call_id: String,
        task_id: &str,
        wait_ms: u64,
        ctx: &ToolCallCtx,
    ) -> Observation {
        let until = crate::task_model::wait_until_ms(ctx, Some(wait_ms));
        let state = tokio::select! {
            s = self.resolver.wait(task_id, Some(until)) => s,
            cause = ctx.cancelled() => {
                return Observation::Cancelled {
                    call_id,
                    reason: format!("stopped waiting for task {task_id} ({cause:?}); the task itself continues"),
                    effect_unknown: false,
                };
            }
        };
        task_state_observation_via(&call_id, task_id, &state, &self.resolver.followup())
    }

    pub fn register(
        &mut self,
        tool: Arc<dyn AgentTool>,
        source: &str,
    ) -> Result<ResolvedTool, XllmError> {
        let spec = tool.spec();
        let name = spec.name.trim().to_string();
        if name.is_empty() {
            return Err(XllmError::Tools(format!("{source}: tool with empty name")));
        }
        if self.tools.contains_key(&name) {
            return Err(XllmError::Tools(format!(
                "tool name `{name}` from {source} conflicts with an already expanded tool of the same name"
            )));
        }
        self.tools.insert(name.clone(), tool);
        Ok(ResolvedTool {
            name,
            description: spec.description,
            args_schema: spec.args_schema,
            source: source.to_string(),
        })
    }

    pub fn artifacts(&self) -> Vec<String> {
        self.artifacts.lock().expect("artifacts lock").clone()
    }

    pub fn has(&self, name: &str) -> bool {
        self.tools.contains_key(name)
    }

    /// Show the model `saved` instead of the registered tools' specs; every
    /// saved tool must be registered. Returns the first one that is not.
    pub fn advertise_saved<'a>(
        &mut self,
        saved: impl IntoIterator<Item = &'a ResolvedTool>,
    ) -> Result<(), &'a ResolvedTool> {
        let mut specs = BTreeMap::new();
        for tool in saved {
            if !self.has(&tool.name) {
                return Err(tool);
            }
            specs.insert(
                tool.name.clone(),
                ToolSpecLite {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    args_schema: tool.args_schema.clone(),
                },
            );
        }
        self.advertised = Some(specs);
        Ok(())
    }
}

#[async_trait]
impl ToolManager for XllmToolManager {
    async fn call_tool(
        &self,
        call: AiToolCall,
        call_ctx: ToolCallCtx,
    ) -> Result<Observation, ToolDispatchError> {
        let call_id = call.call_id.clone();
        let mut ctx = self.session_template.clone();
        ctx.tool_call_index = self.tool_call_index.fetch_add(1, Ordering::SeqCst) + 1;
        let Some(tool) = self.tools.get(&call.name) else {
            return Ok(Observation::Error {
                call_id,
                message: format!(
                    "tool `{}` is not available in this run (available: {})",
                    call.name,
                    self.tools.keys().cloned().collect::<Vec<_>>().join(", ")
                ),
                host: None,
            });
        };
        // `intent` is host metadata: recorded, never passed to the tool.
        let call = match take_intent(&call, self.intent_policy(&call.name)) {
            Ok((exec, intent)) => {
                if let Some(intent) = intent {
                    self.intents
                        .lock()
                        .expect("intents")
                        .insert(call_id.clone(), intent);
                }
                exec
            }
            Err(message) => {
                return Ok(Observation::Error {
                    call_id,
                    message,
                    host: None,
                })
            }
        };
        if let Some(reason) = self.take_recovering(&call_id) {
            if let Some(obs) = self.recover_call(&call, tool.as_ref(), reason).await {
                return Ok(obs);
            }
        }
        let path_arg = call
            .args
            .get("path")
            .and_then(Value::as_str)
            .map(str::to_string);
        let args = Value::Object(call.args.into_iter().collect());
        let fut = crate::runtime::CURRENT_TOOL_CTX.scope(
            call_ctx.clone(),
            crate::runtime::CURRENT_TOOL_CALL.scope(call_id.clone(), tool.call(&ctx, args)),
        );
        let result = if tool.cancellable() {
            // The tool observes the ctx itself and answers `Cancelled`.
            fut.await
        } else {
            // The work cannot be cancelled: a graceful finish waits for it
            // (the waist escalates after its grace period), an interrupt or
            // the deadline abandons it with an unknown effect.
            tokio::select! {
                result = fut => result,
                cause = call_ctx.cancelled_hard() => {
                    return Ok(Observation::Cancelled {
                        call_id,
                        reason: format!(
                            "tool `{}` was abandoned while running ({cause:?}); it cannot be cancelled, so its effect is unknown",
                            call.name
                        ),
                        effect_unknown: true,
                    });
                }
            }
        };
        let observation = match result {
            Ok(res) if res.status == AgentToolStatus::Pending => {
                let Some(task_id) = res.task_id.clone().filter(|t| !t.trim().is_empty()) else {
                    return Ok(Observation::Error {
                        call_id,
                        message: format!(
                            "tool `{}` returned a pending result without a task_id",
                            call.name
                        ),
                        host: Some(res.to_host()),
                    });
                };
                // Every task is waited for within the runtime's budget; a
                // `check_after` of the tool can only shorten it.
                let budget = self.task_wait_ms();
                let wait_ms = res
                    .check_after
                    .map_or(budget, |secs| secs.saturating_mul(1000).min(budget));
                self.wait_in_tool(call_id, &task_id, wait_ms, &call_ctx)
                    .await
            }
            Ok(mut res) => {
                if res.status == AgentToolStatus::Success
                    && matches!(call.name.as_str(), TOOL_WRITE_FILE | TOOL_EDIT_FILE)
                {
                    if let Some(p) = path_arg {
                        let abs = if Path::new(&p).is_absolute() {
                            PathBuf::from(&p)
                        } else {
                            normalize_path(&self.workdir.join(&p))
                        };
                        let mut a = self.artifacts.lock().expect("artifacts lock");
                        let s = abs.display().to_string();
                        if !a.contains(&s) {
                            a.push(s);
                        }
                    }
                }
                fit_result_budget(&mut res, self.result_budget());
                let shown = apply_hints(&mut res, self.hints.as_ref(), &call_id);
                map_result_to_observation_with_hints(call_id, res, &shown)
            }
            Err(AgentToolError::Transport {
                message,
                effect_unknown,
            }) => {
                return Err(ToolDispatchError {
                    message,
                    effect_unknown,
                })
            }
            Err(AgentToolError::Cancelled {
                message,
                effect_unknown,
            }) => Observation::Cancelled {
                call_id,
                reason: message,
                effect_unknown,
            },
            Err(e) => Observation::Error {
                call_id,
                message: e.to_string(),
                host: None,
            },
        };
        // The task a result refers to is followed by this run's resolver
        // (task tools, the host after the run).
        if let Some(task_id) = ToolResultView::from_host(match &observation {
            Observation::Success { host, .. } | Observation::Error { host, .. } => host,
            _ => &None,
        })
        .and_then(|v| v.task_id)
        .filter(|id| !id.trim().is_empty())
        {
            self.resolver.watch(&task_id);
        }
        Ok(observation)
    }

    fn list_tool_specs(&self) -> Vec<ToolSpecLite> {
        let specs: Vec<ToolSpecLite> = match &self.advertised {
            Some(saved) => saved.values().cloned().collect(),
            None => self
                .tools
                .values()
                .map(|t| {
                    let spec = t.spec();
                    ToolSpecLite {
                        name: spec.name,
                        description: spec.description,
                        args_schema: spec.args_schema,
                    }
                })
                .collect(),
        };
        specs
            .into_iter()
            .map(|spec| {
                let policy = self.intent_policy(&spec.name);
                with_intent(spec, policy)
            })
            .collect()
    }
}

/// What the per-result budget's marker says about the part left out.
const RESULT_BUDGET_MORE: &str = "narrow the call (a range, a filter, less output) to see the rest";

/// Keep `result` within `budget` tokens (prompt mechanics TODO B1): a
/// longer text keeps its head and tail with what was left out; the summary
/// takes at most a quarter of it. A result cut here is not shown in full,
/// so it is no dedup source (its key is dropped).
fn fit_result_budget(result: &mut AgentToolResult, budget: u32) {
    use crate::text_budget::clip_to_budget;
    let tokenizer = llm_context::deps::ByteHeuristicTokenizer;
    let count = |s: &str| llm_context::deps::Tokenizer::count_tokens(&tokenizer, s);
    if count(&result.observation_text()) <= budget {
        return;
    }
    let summary_budget = budget / 4;
    if count(&result.summary) > summary_budget {
        result.summary = clip_to_budget(&result.summary, summary_budget, &tokenizer, None).0;
    }
    if result.status == AgentToolStatus::Error {
        let rest = budget.saturating_sub(count(result.summary.trim()) + 1);
        if let Some(out) = result.output.as_deref() {
            result.output = Some(clip_to_budget(out, rest, &tokenizer, Some(RESULT_BUDGET_MORE)).0);
        }
    } else {
        let text = result.observation_text();
        result.output = Some(clip_to_budget(&text, budget, &tokenizer, Some(RESULT_BUDGET_MORE)).0);
    }
    result.dedup = None;
}

/// The observation of `result`, with the hints shown after its text
/// (`<output>` / `<runtime_hints>`).
fn map_result_to_observation_with_hints(
    call_id: String,
    mut result: AgentToolResult,
    hints: &[String],
) -> Observation {
    let host = Some(result.to_host());
    let text = render_with_hints(&result.observation_text(), hints);
    match result.status {
        AgentToolStatus::Success | AgentToolStatus::Pending => {
            let bytes = text.len();
            let truncated = result
                .details
                .get("output_truncated")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Observation::Success {
                call_id,
                content: Value::String(text),
                bytes,
                truncated,
                host,
                images: std::mem::take(&mut result.images),
            }
        }
        AgentToolStatus::Error => Observation::Error {
            call_id,
            message: text,
            host,
        },
    }
}

/// MCP 远端工具（HTTP JSON-RPC `tools/call`）。
pub struct McpRemoteTool {
    spec: ToolSpec,
    endpoint: String,
    remote_name: String,
    client: reqwest::Client,
}

#[async_trait]
impl AgentTool for McpRemoteTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn calling(&self) -> crate::CallingConventions {
        crate::CallingConventions::ALL
    }

    async fn call(
        &self,
        ctx: &SessionRuntimeContext,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let body = json!({
            "jsonrpc": "2.0",
            "id": format!("{}:{}:{}", ctx.trace_id, ctx.tool_call_index, self.spec.name),
            "method": "tools/call",
            "params": { "name": self.remote_name, "arguments": args }
        });
        let resp = tokio::time::timeout(
            Duration::from_millis(MCP_CALL_TIMEOUT_MS),
            self.client.post(&self.endpoint).json(&body).send(),
        )
        .await
        .map_err(|_| AgentToolError::Timeout)?
        .map_err(|e| AgentToolError::ExecFailed(format!("mcp request failed: {e}")))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| AgentToolError::ExecFailed(format!("read mcp response failed: {e}")))?;
        if !status.is_success() {
            return Err(AgentToolError::ExecFailed(format!(
                "mcp server returned http {}: {}",
                status.as_u16(),
                truncate_chars(&text, 512)
            )));
        }
        let payload: Value = serde_json::from_str(&text)
            .map_err(|e| AgentToolError::ExecFailed(format!("invalid mcp response json: {e}")))?;
        if let Some(err) = payload.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| err.to_string());
            return Err(AgentToolError::ExecFailed(format!(
                "mcp tool call error: {msg}"
            )));
        }
        let result = payload.get("result").cloned().ok_or_else(|| {
            AgentToolError::ExecFailed("mcp response missing `result` field".to_string())
        })?;
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let content_text = result
            .get("content")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|c| c.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if is_error {
            return Err(AgentToolError::ExecFailed(format!(
                "mcp tool returned error: {}",
                if content_text.is_empty() {
                    result.to_string()
                } else {
                    content_text
                }
            )));
        }
        let output = if content_text.is_empty() {
            result.to_string()
        } else {
            content_text
        };
        Ok(AgentToolResult::from_details(result)
            .with_title(format!("mcp {} => success", self.spec.name))
            .with_output(output))
    }
}

/// 通过 `tools/list` 发现 MCP 服务提供的工具。
pub async fn discover_mcp_tools(endpoint: &str) -> Result<Vec<Arc<dyn AgentTool>>, XllmError> {
    let client = reqwest::Client::builder()
        .build()
        .map_err(|e| XllmError::Tools(format!("mcp {endpoint}: build http client failed: {e}")))?;
    let body = json!({"jsonrpc":"2.0","id":"xllm-tools-list","method":"tools/list","params":{}});
    let resp = tokio::time::timeout(
        Duration::from_millis(MCP_DISCOVERY_TIMEOUT_MS),
        client.post(endpoint).json(&body).send(),
    )
    .await
    .map_err(|_| XllmError::Tools(format!("mcp {endpoint}: tools/list timed out")))?
    .map_err(|e| XllmError::Tools(format!("mcp {endpoint}: connection failed: {e}")))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| XllmError::Tools(format!("mcp {endpoint}: read response failed: {e}")))?;
    if !status.is_success() {
        return Err(XllmError::Tools(format!(
            "mcp {endpoint}: tools/list returned http {}: {}",
            status.as_u16(),
            truncate_chars(&text, 256)
        )));
    }
    let payload: Value = serde_json::from_str(&text)
        .map_err(|e| XllmError::Tools(format!("mcp {endpoint}: invalid JSON: {e}")))?;
    if let Some(err) = payload.get("error") {
        return Err(XllmError::Tools(format!(
            "mcp {endpoint}: tools/list error: {}",
            err.get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
        )));
    }
    let tools = payload
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| {
            XllmError::Tools(format!(
                "mcp {endpoint}: tools/list result has no `tools` array"
            ))
        })?;
    let mut out: Vec<Arc<dyn AgentTool>> = Vec::new();
    for t in tools {
        let name = t
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| XllmError::Tools(format!("mcp {endpoint}: a tool entry has no name")))?
            .to_string();
        let description = t
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let args_schema = t
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| json!({"type":"object"}));
        out.push(Arc::new(McpRemoteTool {
            spec: ToolSpec {
                name: name.clone(),
                description,
                args_schema,
                output_schema: json!({"type":"object"}),
                usage: None,
            },
            endpoint: endpoint.to_string(),
            remote_name: name,
            client: client.clone(),
        }));
    }
    Ok(out)
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let t: String = s.chars().take(max).collect();
        format!("{t}…")
    }
}

/// `shell` 工具说明里的 runtime 事实。
fn shell_runtime_note(descriptor: &RuntimeDescriptor) -> ShellRuntimeNote {
    let target = match descriptor.kind.as_str() {
        "remote_node" => descriptor.host.clone().unwrap_or_default(),
        "remote_ssh" => descriptor
            .target
            .get("connection")
            .and_then(|c| c.get("hostname"))
            .and_then(Value::as_str)
            .or(descriptor.host.as_deref())
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    };
    ShellRuntimeNote {
        kind: descriptor.kind.clone(),
        target,
        os: descriptor.capabilities.os.clone(),
    }
}

/// How `shell` commands of a builtin group follow tasks and what the host
/// adds to its description.
#[derive(Clone, Default)]
struct ShellExtras {
    followup: crate::task_model::TaskFollowup,
    endpoint: Option<String>,
    note: Option<String>,
    run: Option<RunBindingSlot>,
    /// A session host: the wait is the runtime's, not the model's.
    expose_wait_ms: bool,
    urls: Option<Arc<dyn crate::read_tool::UrlReader>>,
}

/// 内置组 `bash`：`read_file` / `write_file` / `edit_file` / `shell`；
/// `core`（`bash_core`）以 `read` 取代 `read_file`。
#[allow(clippy::too_many_arguments)]
fn builtin_bash_group(
    workdir: &Path,
    filesystem_policy: FilesystemPolicy,
    bash_runner: Option<Arc<dyn BashRunner>>,
    files: Arc<dyn FileBackend>,
    shell: &ShellSettings,
    runtime: ShellRuntimeNote,
    tasks: Arc<InProcessTaskManager>,
    core: bool,
    extras: ShellExtras,
) -> Vec<Arc<dyn AgentTool>> {
    let mut cfg = FileToolConfig::new(workdir.to_path_buf());
    cfg.backend = files;
    if runtime.kind == "native" {
        cfg.dfs_root = Some(buckyos_kit::get_buckyos_root_dir().join("data"));
    }
    let restrict_cwd = filesystem_policy == FilesystemPolicy::Workspace;
    if !restrict_cwd {
        cfg.allowed_read_roots.clear();
        cfg.allowed_write_roots.clear();
    }
    let audit = Arc::new(NoopFileWriteAudit);
    let bash_cfg = LlmBashConfig::local_workspace(workdir.to_path_buf())
        .with_tool_name(TOOL_SHELL)
        .with_restrict_cwd(restrict_cwd)
        .with_overlay(BinOverlayConfig::disabled())
        .with_default_timeout_ms(shell.timeout_ms)
        .with_max_timeout_ms(shell.max_timeout_ms)
        .with_max_output_bytes(EXEC_MAX_OUTPUT_BYTES)
        .with_allow_env(true)
        .with_default_wait_ms(shell.wait_ms)
        .with_runtime_note(runtime)
        .with_tasks(tasks)
        .with_run(extras.run)
        .with_expose_wait_ms(extras.expose_wait_ms)
        .with_task_followup(extras.followup)
        .with_task_endpoint(extras.endpoint)
        .with_note(extras.note);
    let reader: Arc<dyn AgentTool> = if core {
        Arc::new(crate::read_tool::ReadTool::new(cfg.clone()).with_urls(extras.urls.clone()))
    } else {
        Arc::new(crate::read_tool::DedupReadFile::new(Arc::new(
            TypedToolHandle::new(ReadFileTool::new(cfg.clone())),
        )))
    };
    vec![
        reader,
        Arc::new(TypedToolHandle::new(WriteFileTool::new(
            cfg.clone(),
            audit.clone(),
        ))),
        Arc::new(TypedToolHandle::new(EditFileTool::new(
            cfg, audit,
        ))),
        match bash_runner {
            Some(runner) => Arc::new(ShellTool::with_runner(bash_cfg, runner)),
            None => Arc::new(ShellTool::new(bash_cfg)),
        },
    ]
}

async fn expand_tool_sources(
    sources: &[ToolSource],
    workdir: &Path,
    filesystem_policy: FilesystemPolicy,
    deps: &XllmDeps,
    manager: &mut XllmToolManager,
    runner: Arc<dyn BashRunner>,
    files: Arc<dyn FileBackend>,
    shell: &ShellSettings,
    runtime: &ShellRuntimeNote,
) -> Result<Vec<ResolvedTool>, XllmError> {
    let mut out = Vec::new();
    for src in sources {
        let desc = src.describe();
        match src {
            ToolSource::Group { groupname } => {
                if groupname == "executor" {
                    for tool in crate::runtime::executor::executor_tools(manager.run_binding()) {
                        out.push(manager.register(tool, &desc)?);
                    }
                    continue;
                }
                let core = groupname == BUILTIN_TOOL_GROUP_BASH_CORE;
                if groupname != BUILTIN_TOOL_GROUP_BASH && !core {
                    return Err(XllmError::Tools(format!(
                        "unknown builtin tool group `{groupname}` (available: {BUILTIN_TOOL_GROUP_BASH}, {BUILTIN_TOOL_GROUP_BASH_CORE}, executor)"
                    )));
                }
                let session = matches!(deps.host_protocol, HostProtocolFlavor::Session { .. });
                let mut extras = ShellExtras {
                    note: deps.shell_note.clone(),
                    urls: deps.url_reader.clone(),
                    run: Some(manager.run_binding()),
                    expose_wait_ms: !session,
                    ..Default::default()
                };
                // `bash_core` follows tasks with the host's command when a
                // bridge can be served; otherwise with the task tools.
                let mut task_tools_needed = shell.wait_ms < shell.timeout_ms;
                if core && task_tools_needed {
                    if let Some(cli) = deps.task_cli.as_deref() {
                        if let Some(endpoint) = manager.serve_task_bridge(cli) {
                            extras.followup =
                                crate::task_model::TaskFollowup::Command(cli.to_string());
                            extras.endpoint = Some(endpoint);
                            task_tools_needed = false;
                        }
                    }
                }
                // A session host follows the tasks itself and brings their
                // ends back as input: nothing for the model to wait on.
                if session {
                    let cli = match &extras.followup {
                        crate::task_model::TaskFollowup::Command(cli) => Some(cli.clone()),
                        _ => None,
                    };
                    extras.followup = crate::task_model::TaskFollowup::Input(cli);
                    manager.resolver.set_followup(extras.followup.clone());
                }
                // Handed-over commands stay tasks of this process.
                let tasks = manager.tasks();
                for t in builtin_bash_group(
                    workdir,
                    filesystem_policy,
                    Some(runner.clone()),
                    files.clone(),
                    shell,
                    runtime.clone(),
                    tasks,
                    core,
                    extras,
                ) {
                    // The runtime's standard tools take an optional intent.
                    let name = t.spec().name;
                    let r = manager.register(t, &desc)?;
                    manager.set_intent_policy(&name, IntentPolicy::Optional);
                    out.push(r);
                }
                if task_tools_needed {
                    // The model follows a command that became a task with
                    // these (§4); registered with the group that can create
                    // tasks. A session brings a task's end back as input and
                    // shows its new output before every inference: there is
                    // nothing to wait for or check on (a model offered a
                    // state tool polls it), only a cancel.
                    for t in task_tools(manager.resolver()) {
                        let name = t.spec().name;
                        if session
                            && (name == crate::tasks::TOOL_WAIT_TASK
                                || name == crate::tasks::TOOL_GET_TASK_STATE)
                        {
                            continue;
                        }
                        out.push(manager.register(t, &desc)?);
                    }
                }
            }
            ToolSource::Mcp { endpoint } => {
                let tools = discover_mcp_tools(endpoint).await?;
                if tools.is_empty() {
                    return Err(XllmError::Tools(format!(
                        "mcp {endpoint}: server exposes no tools"
                    )));
                }
                for t in tools {
                    out.push(manager.register(t, &desc)?);
                }
            }
            ToolSource::Named { name } => {
                let tool = deps.host_tools.get(name).cloned().ok_or_else(|| {
                    XllmError::Tools(format!(
                        "named tool `{name}` is not provided by the runtime environment{}",
                        if deps.host_tools.is_empty() {
                            String::new()
                        } else {
                            format!(
                                " (available: {})",
                                deps.host_tools
                                    .keys()
                                    .cloned()
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        }
                    ))
                })?;
                out.push(manager.register(tool, &desc)?);
            }
        }
    }
    Ok(out)
}

/// 依据工具配置展开来源并做 loop 校验，得到最终工具集与派发器。
pub(crate) async fn build_runtime_toolset(
    cfg: &ToolsConfig,
    sources: BTreeMap<String, String>,
    loop_model: LoopModel,
    workdir: &Path,
    run_id: &str,
    deps: &XllmDeps,
    runner: Arc<dyn BashRunner>,
    files: Arc<dyn FileBackend>,
    descriptor: &RuntimeDescriptor,
    run: RunBindingSlot,
    task_wait_ms: u64,
) -> Result<(EffectiveTools, XllmToolManager), XllmError> {
    let enabled = cfg.enabled.unwrap_or(false);
    let filesystem_policy = cfg.filesystem_policy.unwrap_or_default();
    let tools2actions = cfg.tools2actions.unwrap_or(false);
    let shell = ShellSettings::from_config(cfg.shell.as_ref(), task_wait_ms);
    let runtime_note = shell_runtime_note(descriptor);
    let mut manager = XllmToolManager::with_run_binding(
        workdir.to_path_buf(),
        run_id,
        loop_model,
        run.clone(),
        deps.local_tasks.clone(),
        deps.buckyos_tasks.clone(),
    );
    manager.set_task_wait_ms(task_wait_ms);
    if let Some(ledger) = &deps.hint_ledger {
        manager.set_hint_ledger(ledger.clone());
    }
    let mut eff = EffectiveTools {
        enabled,
        filesystem_policy,
        tools2actions,
        tool_sources: cfg.tools.clone().unwrap_or_default(),
        action_sources: cfg.actions.clone().unwrap_or_default(),
        native: Vec::new(),
        actions: Vec::new(),
        bash_tools: cfg.bash_tools.clone().unwrap_or_default(),
        shell: shell.clone(),
        exec_enabled: false,
        sources,
    };
    if loop_model == LoopModel::FunctionCall {
        if tools2actions {
            return Err(XllmError::Capability(
                "`tools2actions: true` requires `loop_model: behavior`; function_call cannot convert tools into actions".into(),
            ));
        }
        if cfg.actions.as_ref().map(|a| !a.is_empty()).unwrap_or(false) {
            return Err(XllmError::Capability(
                "`actions` are configured but `loop_model` is function_call; use `loop_model: behavior` or remove `actions`".into(),
            ));
        }
    }
    if !enabled {
        return Ok((eff, manager));
    }
    // 仅显式启用但未配置列表时使用默认 bash 组；显式空列表则不提供。
    let tool_sources = match &cfg.tools {
        Some(list) => list.clone(),
        None => vec![ToolSource::Group {
            groupname: BUILTIN_TOOL_GROUP_BASH.into(),
        }],
    };
    eff.tool_sources = tool_sources.clone();
    let native = expand_tool_sources(
        &tool_sources,
        workdir,
        filesystem_policy,
        deps,
        &mut manager,
        runner.clone(),
        files.clone(),
        &shell,
        &runtime_note,
    )
    .await?;
    let explicit_actions = expand_tool_sources(
        &eff.action_sources,
        workdir,
        filesystem_policy,
        deps,
        &mut manager,
        runner.clone(),
        files.clone(),
        &shell,
        &runtime_note,
    )
    .await?;
    match loop_model {
        LoopModel::FunctionCall => {
            eff.native = native;
        }
        LoopModel::Behavior => {
            if tools2actions {
                eff.actions = native;
                eff.actions.extend(explicit_actions);
                eff.native = Vec::new();
            } else {
                eff.native = native;
                eff.actions = explicit_actions;
            }
        }
    }
    eff.exec_enabled = manager.has(TOOL_SHELL)
        && (eff.native.iter().any(|t| t.name == TOOL_SHELL)
            || eff.actions.iter().any(|t| t.name == TOOL_SHELL));
    Ok((eff, manager))
}

pub async fn build_toolset(
    cfg: &ToolsConfig,
    sources: BTreeMap<String, String>,
    loop_model: LoopModel,
    workdir: &Path,
    run_id: &str,
    deps: &XllmDeps,
) -> Result<(EffectiveTools, XllmToolManager), XllmError> {
    let mut ctx = RuntimeOpenCtx::new(workdir, run_id, loop_model);
    ctx.sources = sources;
    ctx.env = deps.runtime_env.clone();
    ctx.path_prefix = deps.runtime_path_prefix.clone();
    let cfg_runtime = deps
        .runtime
        .as_ref()
        .map(|r| r.config())
        .unwrap_or_default();
    let (_, tools, manager) = crate::runtime::open_runtime(&cfg_runtime, &ctx, cfg, deps).await?;
    Ok((tools, manager))
}

// =========================================================================
// Provider / LlmClient（F03）
// =========================================================================

/// 依据 Provider 配置创建 LlmClient。
#[async_trait]
pub trait LlmClientFactory: Send + Sync {
    async fn create(&self, provider: &ProviderConfig) -> Result<Arc<dyn LlmClient>, XllmError>;
}

struct FixedLlmClientFactory {
    llm: Arc<dyn LlmClient>,
}

#[async_trait]
impl LlmClientFactory for FixedLlmClientFactory {
    async fn create(&self, _provider: &ProviderConfig) -> Result<Arc<dyn LlmClient>, XllmError> {
        Ok(self.llm.clone())
    }
}

/// 默认工厂：buckyos → AICC；openai → Chat Completions。
pub struct DefaultLlmClientFactory;

#[async_trait]
impl LlmClientFactory for DefaultLlmClientFactory {
    async fn create(&self, provider: &ProviderConfig) -> Result<Arc<dyn LlmClient>, XllmError> {
        match provider.effective_kind() {
            ProviderKind::Buckyos => {
                ensure_buckyos_runtime().await.map_err(|e| {
                    XllmError::Capability(format!(
                        "buckyos provider: cannot initialize BuckyOS runtime (check zone/session setup): {e}"
                    ))
                })?;
                let token = match &provider.session_token {
                    Some(r) => Some(r.resolve()?),
                    None => None,
                };
                Ok(Arc::new(
                    AiccLlmClient::with_session_token(token)
                        .with_on_behalf_of(provider.on_behalf_of.clone()),
                ))
            }
            ProviderKind::Openai => {
                let api_key = match &provider.api_key {
                    Some(r) => Some(r.resolve()?),
                    None => std::env::var("OPENAI_API_KEY").ok(),
                };
                Ok(Arc::new(OpenAiLlmClient::new(
                    provider.base_url.clone(),
                    api_key,
                    provider.headers.clone(),
                )?))
            }
        }
    }
}

/// 初始化（或复用）BuckyOS API runtime，并完成登录。
///
/// 登录身份按以下顺序决定（可用 `BUCKYOS_APP_ID` 覆盖默认的 `buckycli`）：
/// 1. 设置了 `BUCKYOS_APPCLIENT_SESSION_TOKEN`：AppClient，直接使用该会话（OpenDAN
///    给工具注入的方式）。
/// 2. 在 OOD 本机且能读到设备私钥（`/opt/buckyos/security/...`）：以内核服务身份
///    （KernelService 语义，服务地址走 127.0.0.1）用设备私钥签登录断言，system-config 把它当作内核引导
///    断言接受，`buckycli` 在 RBAC 中属于 kernel 角色；这是 DV Test 环境下最直接的
///    方式。
/// 3. 否则：AppClient，用 dev 目录（`$BUCKYOS_DEV_HOME` / `~/.buckycli`）里的用户
///    私钥签断言，先到 verify-hub 换会话再登录（需要该 app 已安装在 zone 中）。
pub async fn ensure_buckyos_runtime() -> Result<(), Box<dyn std::error::Error>> {
    if get_buckyos_api_runtime().is_ok() {
        return Ok(());
    }
    let app_id = std::env::var("BUCKYOS_APP_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "buckycli".to_string());
    let has_token = std::env::var("BUCKYOS_APPCLIENT_SESSION_TOKEN")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    if !has_token {
        // 2. OOD 本机：内核服务身份 + 设备私钥。服务型 runtime 要求存在
        //    `<APP_ID>_SESSION_TOKEN` 环境变量；留空表示“没有预置会话，用设备私钥登录”。
        let token_key = buckyos_api::get_service_session_token_env_key(app_id.as_str());
        if std::env::var_os(&token_key).is_none() {
            std::env::set_var(&token_key, "");
        }
        match init_buckyos_api_runtime(app_id.as_str(), None, BuckyOSRuntimeType::KernelService)
            .await
        {
            Ok(mut runtime) => match Box::pin(bootstrap_service_session(&mut runtime))
                .await
                .map_err(|e| e.to_string())
            {
                Ok(()) => {
                    Box::pin(runtime.login()).await?;
                    set_buckyos_api_runtime(runtime)?;
                    return Ok(());
                }
                Err(e) => {
                    log::info!(
                        "xllm: device-key login unavailable ({e}); falling back to AppClient login"
                    );
                }
            },
            Err(e) => {
                log::info!(
                    "xllm: service-style runtime init failed ({e}); falling back to AppClient login"
                );
            }
        }
    }

    // 1 / 3. AppClient。
    let mut runtime =
        init_buckyos_api_runtime(app_id.as_str(), None, BuckyOSRuntimeType::AppClient).await?;
    Box::pin(bootstrap_appclient_session(&mut runtime)).await?;
    Box::pin(runtime.login()).await?;
    set_buckyos_api_runtime(runtime)?;
    Ok(())
}

/// OOD 本机的服务身份：用设备密钥签一份 `sub = iss = 设备名` 的登录断言，通过
/// node gateway 上的 verify-hub 换取正式会话（system-config 只接受 verify-hub 会话或
/// node-daemon 签发的引导断言）。
async fn bootstrap_service_session(
    runtime: &mut buckyos_api::BuckyOSRuntime,
) -> Result<(), Box<dyn std::error::Error>> {
    if !runtime.session_token.read().await.trim().is_empty() {
        return Ok(());
    }
    runtime.load_device_private_key()?;
    let (Some(key), Some(device)) = (
        runtime.device_private_key.as_ref(),
        runtime.device_config.as_ref(),
    ) else {
        return Err("device config or signing key missing".into());
    };
    let (jwt, _) = buckyos_api::generate_service_login_assertion(
        device.name.as_str(),
        runtime.app_id.as_str(),
        device.name.as_str(),
        key,
    )?;
    let target = runtime.get_auth_target()?;
    let port = std::env::var("BUCKYOS_NODE_GATEWAY_PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(3180);
    let url = format!("http://127.0.0.1:{port}/kapi/verify-hub");
    let krpc = ::kRPC::kRPC::new_with_timeout_secs(&url, None, 30);
    let verify_hub = buckyos_api::VerifyHubClient::new(krpc);
    let pair = verify_hub.login_by_jwt(jwt.as_str(), target).await?;
    runtime.replace_token_pair(pair).await?;
    Ok(())
}

/// AppClient 且没有会话时：用本地私钥签登录断言，到 verify-hub 换取正式会话。
async fn bootstrap_appclient_session(
    runtime: &mut buckyos_api::BuckyOSRuntime,
) -> Result<(), Box<dyn std::error::Error>> {
    if !runtime.session_token.read().await.trim().is_empty() {
        return Ok(());
    }
    let target = runtime.get_auth_target()?;
    let jwt = if let (Some(key), Some(user_id)) =
        (runtime.user_private_key.as_ref(), runtime.user_id.as_ref())
    {
        buckyos_api::generate_user_login_assertion(user_id, runtime.app_id.as_str(), key)?.0
    } else {
        if let Err(e) = runtime.load_device_private_key() {
            log::info!("xllm: no user or device private key, login needs a session token: {e}");
            return Ok(());
        }
        let (Some(key), Some(device)) = (
            runtime.device_private_key.as_ref(),
            runtime.device_config.as_ref(),
        ) else {
            return Ok(());
        };
        let Some(owner) = runtime.app_owner_id.as_deref() else {
            return Ok(());
        };
        buckyos_api::generate_service_login_assertion(
            owner,
            runtime.app_id.as_str(),
            device.name.as_str(),
            key,
        )?
        .0
    };
    let verify_hub = runtime.get_verify_hub_client().await?;
    let pair = verify_hub.login_by_jwt(jwt.as_str(), target).await?;
    runtime.replace_token_pair(pair).await?;
    Ok(())
}

/// `force_json` without a schema: any JSON object. A bare `{"type": "object"}`
/// gets `{}` from Gemini, so further properties are allowed explicitly.
fn any_json_object_schema() -> Value {
    json!({"type": "object", "additionalProperties": true})
}

/// AICC → `LlmClient` 适配（buckyos Provider）。
pub struct AiccLlmClient {
    session_token: Option<String>,
    on_behalf_of: Option<AiccOnBehalfOf>,
}

impl AiccLlmClient {
    pub fn new() -> Self {
        Self {
            session_token: None,
            on_behalf_of: None,
        }
    }

    pub fn with_session_token(token: Option<String>) -> Self {
        Self {
            session_token: token,
            on_behalf_of: None,
        }
    }

    /// Charge the calls to `on_behalf_of.user_id` (a system service running
    /// a user's work, e.g. AIWorkspace wish runs).
    pub fn with_on_behalf_of(mut self, on_behalf_of: Option<AiccOnBehalfOf>) -> Self {
        self.on_behalf_of = on_behalf_of;
        self
    }
}

impl Default for AiccLlmClient {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl LlmClient for AiccLlmClient {
    async fn infer(&self, req: LlmInferenceRequest) -> Result<AiResponse, LLMComputeError> {
        self.infer_routed(req).await.map(|r| r.response)
    }

    async fn infer_routed(&self, req: LlmInferenceRequest) -> Result<LlmInference, LLMComputeError> {
        let runtime = get_buckyos_api_runtime()
            .map_err(|e| provider_error_from_rpc("get buckyos runtime failed", e))?;
        let client = self.client(runtime).await?;
        Self::infer_with_client(&client, req).await
    }
}

impl AiccLlmClient {
    async fn client(&self, runtime: &buckyos_api::BuckyOSRuntime) -> Result<AiccClient, LLMComputeError> {
        if self.session_token.is_none() {
            runtime.renew_token_from_verify_hub().await
                .map_err(|e| provider_error_from_rpc("renew aicc session failed", e))?;
        }
        let client = runtime
            .get_aicc_client()
            .await
            .map_err(|e| provider_error_from_rpc("get aicc client failed", e))?;
        if let Some(token) = &self.session_token {
            client.set_context(::kRPC::RPCContext {
                token: Some(token.clone()),
                ..Default::default()
            }).await;
        }
        Ok(match &self.on_behalf_of {
            Some(on_behalf_of) => client.with_on_behalf_of(on_behalf_of),
            None => client,
        })
    }

    async fn infer_with_client(
        client: &AiccClient,
        req: LlmInferenceRequest,
    ) -> Result<LlmInference, LLMComputeError> {
        let LlmInferenceRequest {
            trace_id,
            messages,
            model_alias,
            fallbacks: _,
            temperature,
            max_completion_tokens,
            force_json,
            json_schema,
            provider_options,
            disable_capabilities,
            tool_specs,
            allow_tool_calls,
            route_group,
            abort: _,
        } = req;

        // Tool catalogue (only advertised when the policy lets the LLM call tools).
        let advertised_tools: Vec<AiToolSpec> = if allow_tool_calls {
            tool_specs
                .into_iter()
                .map(|spec| AiToolSpec {
                    tool_type: "function".to_string(),
                    name: spec.name,
                    description: spec.description,
                    args_json_schema: spec.args_schema,
                    output_schema: None,
                })
                .collect()
        } else {
            Vec::new()
        };
        let web_search = provider_options
            .as_ref()
            .and_then(|options| options.get(features::WEB_SEARCH))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut disable = ModelDisable::default();
        for feature in disable_capabilities {
            disable.set_feature_disabled(&feature);
        }
        let response_format = force_json.then(|| match json_schema {
            Some(schema) => {
                LlmResponseFormat::json_schema(Some("llm_response".to_string()), schema, None)
            }
            None => LlmResponseFormat::json_schema(
                Some("llm_response".to_string()),
                any_json_object_schema(),
                Some(false),
            ),
        });
        let request = LlmChatInvokeRequest {
            web_search,
            trace_id,
            execution_mode: AiccExecutionMode::Immediate,
            tools: advertised_tools,
            response_format,
            temperature: temperature.map(f64::from),
            max_output_tokens: max_completion_tokens.map(u64::from),
            ..LlmChatInvokeRequest::new(model_alias, messages)
        };
        let (method, response) = if request.exact_model.contains('@') {
            (
                ai_methods::CHAT_COMPLETIONS_CREATE,
                client.chat_completions_create(request).await,
            )
        } else {
            let mut request = LlmChatHelperRequest {
                trace_id: request.trace_id,
                execution_mode: request.execution_mode,
                requirements: HelperModelRequirement {
                    tool_call: allow_tool_calls && !request.tools.is_empty(),
                    json_schema: force_json,
                    ..Default::default()
                },
                disable,
                tools: request.tools,
                response_format: request.response_format,
                temperature: request.temperature,
                max_output_tokens: request.max_output_tokens,
                // An exact model bypasses the usecase table: only a logical
                // request is routed by a group.
                route_group,
                ..LlmChatHelperRequest::new(request.exact_model, request.messages)
            };
            if web_search {
                Self::check_web_search(client, &request).await?;
                request.requirements.web_search = true;
            }
            (
                ai_methods::HELPER_LLM_CHAT,
                client.helper_llm_chat(request).await,
            )
        };
        let method = if web_search {
            format!("{method} with web search")
        } else {
            method.to_string()
        };
        let response =
            response.map_err(|e| provider_error_from_rpc(&format!("aicc {method} failed"), e))?;
        match response.status {
            AiMethodStatus::Succeeded => {
                let message = response.message.ok_or_else(|| {
                    LLMComputeError::provider(
                        ProviderFailure::Unknown,
                        format!("aicc {method} succeeded but message is empty"),
                    )
                })?;
                Ok(LlmInference {
                    response: AiResponse {
                        message,
                        usage: response.usage,
                        cost: response.cost,
                        finish_reason: response.finish_reason,
                        provider_task_ref: response.provider_task_ref,
                        // The model the route ended on (usage statistics by model).
                        extra: response
                            .route_trace
                            .as_ref()
                            .and_then(|t| t.final_model.clone())
                            .map(|model| serde_json::json!({ "model": model })),
                    },
                    route_trace: response.route_trace,
                })
            }
            AiMethodStatus::Failed => Err(LLMComputeError::provider(
                response
                    .error
                    .as_ref()
                    .and_then(aicc_provider_failure)
                    .unwrap_or(ProviderFailure::Unknown),
                format!(
                    "aicc {method} failed{}: task_id={}, event_ref={}",
                    response.error.as_ref().map(|e| format!(" ({e})")).unwrap_or_default(),
                    response.task_id,
                    response.event_ref.as_deref().unwrap_or("")
                ),
            )),
            AiMethodStatus::Running => Err(LLMComputeError::provider(
                ProviderFailure::Permanent,
                format!(
                    "aicc {method} returned async task `{}`; xllm does not poll async tasks — use a synchronous-capable model",
                    response.task_id
                ),
            )),
        }
    }

    /// The model a routed request lands on must search by itself: AICC never
    /// switches models (design/aicc/aicc_router.md §9), and requiring
    /// `web_search` would route past the usecase's own model to one that
    /// can. So the route is resolved as it would be without web search, and
    /// a model that cannot search fails the call.
    async fn check_web_search(
        client: &AiccClient,
        request: &LlmChatHelperRequest,
    ) -> Result<(), LLMComputeError> {
        let route = client
            .route_resolve(RouteResolveRequest {
                trace_id: request.trace_id.clone(),
                requirements: request.requirements.clone().into(),
                disable: request.disable.clone(),
                route_group: request.route_group.clone(),
                ..RouteResolveRequest::new(ApiType::Llm, request.logical_model.clone())
            })
            .await
            .map_err(|e| {
                provider_error_from_rpc(&format!("aicc {} failed", ai_methods::ROUTE_RESOLVE), e)
            })?;
        let has = |list: &[String]| list.iter().any(|f| f == features::WEB_SEARCH);
        if has(&route.enabled_capabilities) {
            return Ok(());
        }
        let why = if has(&route.disabled_capabilities) {
            format!("web search is turned off on `{}`", request.logical_model)
        } else {
            "the model has no web search".to_string()
        };
        Err(LLMComputeError::provider(
            ProviderFailure::Refused {
                code: REFUSED_UNSUPPORTED_OPERATION.to_string(),
            },
            format!(
                "web search unavailable: `{}` uses `{}` and {why}; AICC does not switch models for it, so search another way or choose a model with web search",
                request.logical_model, route.selected_exact_model
            ),
        ))
    }
}

/// `ProviderFailure::Refused.code` of the AICC refusals
/// (design/aicc/aicc_user_policy.md §6); also the `RunErrorRecord.kind` hosts read.
pub const REFUSED_QUOTA_EXHAUSTED: &str = "quota_exhausted";
/// The user's AI Credit balance is used up (not a Provider account balance).
pub const REFUSED_CREDIT_INSUFFICIENT: &str = "credit_insufficient";
pub const REFUSED_RESOURCE_NOT_PERMITTED: &str = "resource_not_permitted";
pub const REFUSED_ATTRIBUTION_UNAVAILABLE: &str = "attribution_unavailable";
/// No configured model can serve the request (the Provider model inventory or
/// the capabilities the request requires); AICC never switches models itself.
pub const REFUSED_NO_CANDIDATE_MODEL: &str = "no_candidate_model";
/// The model does not support the requested operation or parameters.
pub const REFUSED_UNSUPPORTED_OPERATION: &str = "unsupported_operation";
/// AICC denied the caller under its access rules (RBAC, API token, identity).
pub const REFUSED_POLICY_DENIED: &str = "policy_denied";
/// The service refused the caller's credentials (kRPC token errors, HTTP
/// 401 / 403): a run paused on it resumes once the credential is fixed.
pub const REFUSED_CREDENTIALS: &str = "credentials";

/// A refusal under the user's AI policy (design/aicc/aicc_user_policy.md §6):
/// a limit, the Credit balance or the visibility of a model, as opposed to a
/// request no configured model can serve or a denied caller.
pub fn is_user_policy_refusal(code: &str) -> bool {
    matches!(
        code,
        REFUSED_QUOTA_EXHAUSTED
            | REFUSED_CREDIT_INSUFFICIENT
            | REFUSED_RESOURCE_NOT_PERMITTED
            | REFUSED_ATTRIBUTION_UNAVAILABLE
    )
}

/// AICC 的拒绝：用户策略（design/aicc/aicc_user_policy.md §6）、没有能服务这个请求的
/// 模型、模型不支持所请求的操作或参数、调用方被拒绝；原样重试不会成功，即使标了
/// `retriable`。暂不可用的策略状态可以稍后重试。
fn aicc_refusal(code: AiccErrorCode) -> Option<ProviderFailure> {
    let refused = |code: &str| {
        Some(ProviderFailure::Refused {
            code: code.to_string(),
        })
    };
    match code {
        AiccErrorCode::QuotaExhausted => refused(REFUSED_QUOTA_EXHAUSTED),
        AiccErrorCode::CreditInsufficient => refused(REFUSED_CREDIT_INSUFFICIENT),
        AiccErrorCode::ResourceNotPermitted => refused(REFUSED_RESOURCE_NOT_PERMITTED),
        AiccErrorCode::AttributionUnavailable => refused(REFUSED_ATTRIBUTION_UNAVAILABLE),
        AiccErrorCode::NoCandidateModel => refused(REFUSED_NO_CANDIDATE_MODEL),
        AiccErrorCode::UnsupportedOperation => refused(REFUSED_UNSUPPORTED_OPERATION),
        AiccErrorCode::PolicyDenied => refused(REFUSED_POLICY_DENIED),
        AiccErrorCode::QuotaUnavailable => Some(ProviderFailure::Transient),
        _ => None,
    }
}

/// AICC 失败 → Provider 失败类别：拒绝与上下文超限按错误码；其余以 AICC 的
/// `retriable` 为准（AICC 已按协议错误种类定了它，并做过同模型重试与 fallback）。
/// Provider 以 413 拒收请求体与上下文超限同样靠缩小请求补救。
fn aicc_provider_failure(error: &AiccError) -> Option<ProviderFailure> {
    aicc_refusal(error.code).or_else(|| {
        let http_status = error
            .details
            .as_ref()
            .and_then(|details| details.get("http_status"))
            .and_then(Value::as_u64);
        if error.code == AiccErrorCode::ContextLengthExceeded || http_status == Some(413) {
            Some(ProviderFailure::ContextLimit)
        } else if error.code == AiccErrorCode::Timeout || error.retriable {
            Some(ProviderFailure::Transient)
        } else {
            None
        }
    })
}

/// kRPC 错误 → Provider 失败类别（AICC 的结构化错误码优先）。
pub fn provider_error_from_rpc(context: &str, err: RPCErrors) -> LLMComputeError {
    if let Some(failure) = AiccError::from_krpc_error(&err)
        .as_ref()
        .and_then(aicc_provider_failure)
    {
        return LLMComputeError::provider(failure, format!("{context}: {err}"));
    }
    let http_status = match &err {
        RPCErrors::Detailed(detail) if detail.code == "http_error" => detail
            .data
            .as_ref()
            .and_then(|data| data.get("status"))
            .and_then(Value::as_u64),
        _ => None,
    };
    let credentials = || ProviderFailure::Refused {
        code: REFUSED_CREDENTIALS.to_string(),
    };
    let failure = match &err {
        RPCErrors::HttpTransportError(_) => {
            if err.is_retryable_transport() {
                ProviderFailure::Transient
            } else {
                ProviderFailure::Permanent
            }
        }
        // 413：请求体超过服务的上限，补救与上下文超限相同（缩小后再发）。
        RPCErrors::Detailed(_) if http_status == Some(413) => ProviderFailure::ContextLimit,
        RPCErrors::Detailed(_) if matches!(http_status, Some(408 | 504)) => {
            ProviderFailure::Transient
        }
        RPCErrors::Detailed(_) if matches!(http_status, Some(401 | 403)) => credentials(),
        RPCErrors::S2sTransientError(_) => ProviderFailure::Transient,
        RPCErrors::InvalidToken(_) | RPCErrors::TokenExpired(_) | RPCErrors::NoPermission(_) => {
            credentials()
        }
        RPCErrors::InvalidPassword
        | RPCErrors::UserNotFound(_)
        | RPCErrors::UnknownMethod(_)
        | RPCErrors::ServiceNotValid(_)
        | RPCErrors::S2sPermanentError(_) => ProviderFailure::Permanent,
        RPCErrors::ReasonError(_)
        | RPCErrors::ParseRequestError(_)
        | RPCErrors::ParserResponseError(_)
        | RPCErrors::KeyNotExist(_)
        | RPCErrors::Detailed(_) => ProviderFailure::Unknown,
    };
    LLMComputeError::provider(failure, format!("{context}: {err}"))
}

/// The provider failure of a non-2xx OpenAI-compatible response.
fn openai_http_failure(status: u16, body: &str) -> LLMComputeError {
    // OpenAI-compatible APIs report a prompt that does not fit with
    // the structured error code `context_length_exceeded`.
    let context_limit = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/code")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .is_some_and(|c| c == "context_length_exceeded");
    let failure = match status {
        _ if context_limit => ProviderFailure::ContextLimit,
        401 | 403 => ProviderFailure::Refused {
            code: REFUSED_CREDENTIALS.to_string(),
        },
        404 | 400 | 422 => ProviderFailure::Permanent,
        408 | 409 | 425 | 429 | 500 | 502 | 503 | 504 => ProviderFailure::Transient,
        _ => ProviderFailure::Unknown,
    };
    LLMComputeError::provider(
        failure,
        format!("openai http {status}: {}", truncate_chars(body, 512)),
    )
}

/// OpenAI 兼容 Chat Completions 客户端（openai Provider）。
pub struct OpenAiLlmClient {
    base_url: String,
    api_key: Option<String>,
    headers: BTreeMap<String, String>,
    client: reqwest::Client,
}

impl OpenAiLlmClient {
    pub fn new(
        base_url: Option<String>,
        api_key: Option<String>,
        headers: BTreeMap<String, String>,
    ) -> Result<Self, XllmError> {
        let base_url = base_url
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "https://api.openai.com/v1".to_string())
            .trim_end_matches('/')
            .to_string();
        if api_key.as_deref().map(str::trim).unwrap_or("").is_empty() {
            return Err(XllmError::Capability(
                "openai provider: no API key; set `provider.api_key`, `provider.api_key_env` or the OPENAI_API_KEY environment variable".into(),
            ));
        }
        let client = reqwest::Client::builder().build().map_err(|e| {
            XllmError::Capability(format!("openai provider: build http client failed: {e}"))
        })?;
        Ok(Self {
            base_url,
            api_key,
            headers,
            client,
        })
    }

    fn content_to_openai(content: &[AiContent]) -> Value {
        let mut parts = Vec::new();
        for c in content {
            match c {
                AiContent::Text { text } => parts.push(json!({"type":"text","text":text})),
                AiContent::Image { source } => {
                    let url = match source {
                        ResourceRef::Url { url, .. } => url.clone(),
                        ResourceRef::Base64 { mime, data_base64 } => {
                            format!("data:{mime};base64,{data_base64}")
                        }
                        ResourceRef::NamedObject { obj_id } => obj_id.to_string(),
                    };
                    parts.push(json!({"type":"image_url","image_url":{"url":url}}));
                }
                AiContent::Document { source, title } => {
                    let label = title.clone().unwrap_or_else(|| "document".into());
                    let desc = match source {
                        ResourceRef::Url { url, .. } => url.clone(),
                        _ => "(inline document omitted)".into(),
                    };
                    parts.push(json!({"type":"text","text":format!("[{label}: {desc}]")}));
                }
                AiContent::Thinking { .. }
                | AiContent::ProviderState { .. }
                | AiContent::ToolUse { .. }
                | AiContent::ToolResult { .. } => {}
            }
        }
        if parts.len() == 1 && parts[0].get("type").and_then(Value::as_str) == Some("text") {
            return parts[0]["text"].clone();
        }
        Value::Array(parts)
    }

    fn messages_to_openai(messages: &[AiMessage]) -> Vec<Value> {
        let mut out = Vec::new();
        for m in messages {
            match m.role {
                AiRole::System | AiRole::Developer => out.push(json!({
                    "role": "system",
                    "content": m.text_content()
                })),
                AiRole::User => out.push(json!({
                    "role": "user",
                    "content": Self::content_to_openai(&m.content)
                })),
                AiRole::Assistant => {
                    let text = m.text_content();
                    let calls: Vec<Value> = m
                        .tool_calls()
                        .into_iter()
                        .map(|c| {
                            json!({
                                "id": c.call_id,
                                "type": "function",
                                "function": {
                                    "name": c.name,
                                    "arguments": Value::Object(c.args.into_iter().collect()).to_string()
                                }
                            })
                        })
                        .collect();
                    let mut obj = json!({"role":"assistant"});
                    obj["content"] = if text.is_empty() {
                        Value::Null
                    } else {
                        Value::String(text)
                    };
                    if !calls.is_empty() {
                        obj["tool_calls"] = Value::Array(calls);
                    }
                    out.push(obj);
                }
                AiRole::Tool => {
                    for block in &m.content {
                        if let AiContent::ToolResult {
                            call_id, content, ..
                        } = block
                        {
                            let text = content
                                .iter()
                                .filter_map(|c| c.text_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            out.push(json!({
                                "role": "tool",
                                "tool_call_id": call_id,
                                "content": text
                            }));
                        }
                    }
                }
            }
        }
        out
    }
}

#[async_trait]
impl LlmClient for OpenAiLlmClient {
    async fn infer(&self, req: LlmInferenceRequest) -> Result<AiResponse, LLMComputeError> {
        let mut body = json!({
            "model": req.model_alias,
            "messages": Self::messages_to_openai(&req.messages),
        });
        if let Some(t) = req.temperature {
            body["temperature"] = json!(t);
        }
        if let Some(m) = req.max_completion_tokens {
            body["max_tokens"] = json!(m);
        }
        if req.allow_tool_calls && !req.tool_specs.is_empty() {
            body["tools"] = Value::Array(
                req.tool_specs
                    .iter()
                    .map(|s| {
                        json!({
                            "type": "function",
                            "function": {
                                "name": s.name,
                                "description": s.description,
                                "parameters": s.args_schema
                            }
                        })
                    })
                    .collect(),
            );
            body["tool_choice"] = json!("auto");
        }
        if req.force_json {
            let schema = req.json_schema.unwrap_or_else(any_json_object_schema);
            body["response_format"] =
                json!({"type":"json_schema","json_schema":{"name":"xllm_result","schema":schema}});
        }
        if let Some(Value::Object(extra)) = req.provider_options {
            for (k, v) in extra {
                body[k] = v;
            }
        }
        let mut request = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .json(&body);
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }
        for (k, v) in &self.headers {
            request = request.header(k, v);
        }
        let abort = req.abort.clone();
        let response = tokio::select! {
            r = request.send() => r,
            _ = abort.cancelled() => return Err(LLMComputeError::Cancelled),
        }
        .map_err(|e| {
            let failure = if e.is_timeout() || e.is_connect() || e.is_request() {
                ProviderFailure::Transient
            } else {
                ProviderFailure::Unknown
            };
            LLMComputeError::provider(failure, format!("openai request failed: {e}"))
        })?;
        let status = response.status();
        let text = response.text().await.map_err(|e| {
            LLMComputeError::provider(
                ProviderFailure::Transient,
                format!("openai read body failed: {e}"),
            )
        })?;
        if !status.is_success() {
            return Err(openai_http_failure(status.as_u16(), &text));
        }
        let parsed: Value = serde_json::from_str(&text).map_err(|e| {
            LLMComputeError::provider(
                ProviderFailure::Unknown,
                format!("openai invalid JSON: {e}"),
            )
        })?;
        let choice = parsed
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|c| c.first())
            .cloned()
            .ok_or_else(|| {
                LLMComputeError::provider(
                    ProviderFailure::Unknown,
                    "openai response has no choices",
                )
            })?;
        let message = choice.get("message").cloned().unwrap_or(Value::Null);
        let content = message
            .get("content")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut tool_calls = Vec::new();
        if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
            for c in calls {
                let id = c
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let name = c
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let args_raw = c
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .and_then(Value::as_str)
                    .unwrap_or("{}");
                let args: HashMap<String, Value> = match serde_json::from_str::<Value>(args_raw) {
                    Ok(Value::Object(m)) => m.into_iter().collect(),
                    _ => HashMap::new(),
                };
                tool_calls.push(AiToolCall {
                    name,
                    args,
                    call_id: id,
                });
            }
        }
        let mut resp = AiResponse::from_parts(content, tool_calls, Vec::new());
        resp.finish_reason = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(u) = parsed.get("usage") {
            resp.usage = Some(AiUsage {
                input_tokens: u.get("prompt_tokens").and_then(Value::as_u64),
                output_tokens: u.get("completion_tokens").and_then(Value::as_u64),
                total_tokens: u.get("total_tokens").and_then(Value::as_u64),
                request_units: Some(1),
                ..Default::default()
            });
        }
        if let Some(model) = parsed.get("model").and_then(Value::as_str) {
            resp.extra = Some(json!({ "model": model }));
        }
        Ok(resp)
    }
}

/// 给任意 LlmClient 加单次请求超时（`llm_timeout`），并记录实际返回的模型信息。
pub struct TimeoutLlmClient {
    inner: Arc<dyn LlmClient>,
    timeout: Duration,
    last_model: Mutex<Option<String>>,
    calls: AtomicU64,
}

impl TimeoutLlmClient {
    pub fn new(inner: Arc<dyn LlmClient>, timeout: Duration) -> Self {
        Self {
            inner,
            timeout,
            last_model: Mutex::new(None),
            calls: AtomicU64::new(0),
        }
    }

    pub fn last_model(&self) -> Option<String> {
        self.last_model.lock().expect("lock").clone()
    }

    pub fn calls(&self) -> u64 {
        self.calls.load(Ordering::SeqCst)
    }
}

/// Who started this process keeps the model tokens it uses in this file, one
/// JSON record per call (a job of an OpenDAN Goal).
pub const ENV_USAGE_LOG: &str = "OPENDAN_USAGE_LOG";
/// Model tokens it may still use (`0`: none). With [`ENV_USAGE_LOG`] the
/// records of its own run (`OPENDAN_JOB_RUN_ID`) count against it.
pub const ENV_MODEL_BUDGET: &str = "OPENDAN_MODEL_BUDGET";
const ENV_JOB_RUN_ID: &str = "OPENDAN_JOB_RUN_ID";

/// The model budget this process was given is used up.
fn model_budget_spent() -> Option<String> {
    let log = std::env::var_os(ENV_USAGE_LOG).and_then(|p| std::fs::read_to_string(p).ok());
    budget_spent(
        &std::env::var(ENV_MODEL_BUDGET).ok()?,
        std::env::var(ENV_JOB_RUN_ID).ok().as_deref(),
        &log.unwrap_or_default(),
    )
}

/// `log`: the usage records; those of `run` count.
fn budget_spent(budget: &str, run: Option<&str>, log: &str) -> Option<String> {
    let budget: u64 = budget.trim().parse().ok()?;
    let used: u64 = log
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|r| run.is_some() && r["run_id"].as_str() == run)
        .filter_map(|r| r["total_tokens"].as_u64())
        .sum();
    (used >= budget).then(|| format!("model budget: {used} of {budget} tokens used (the period's budget of this goal)"))
}

/// The record of one call (none: it reports no tokens).
fn usage_record(alias: &str, response: &AiResponse, run: Option<&str>) -> Option<Value> {
    let usage = response.usage.as_ref()?;
    let input = usage.input_tokens.unwrap_or(0);
    let output = usage.output_tokens.unwrap_or(0);
    let total = usage.total_tokens.unwrap_or(input + output);
    if total == 0 {
        return None;
    }
    let model = response.extra.as_ref().and_then(|e| e["model"].as_str()).filter(|m| !m.is_empty()).unwrap_or(alias);
    Some(serde_json::json!({
        "at_ms": now_ms(), "model": model, "run_id": run,
        "input_tokens": input, "output_tokens": output, "total_tokens": total,
    }))
}

fn record_usage(alias: &str, response: &AiResponse) {
    let Some(path) = std::env::var_os(ENV_USAGE_LOG) else {
        return;
    };
    let Some(line) = usage_record(alias, response, std::env::var(ENV_JOB_RUN_ID).ok().as_deref()) else {
        return;
    };
    use std::io::Write;
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()));
    if let Err(e) = written {
        log::warn!("usage log {}: {e}", Path::new(&path).display());
    }
}

#[async_trait]
impl LlmClient for TimeoutLlmClient {
    async fn infer(&self, req: LlmInferenceRequest) -> Result<AiResponse, LLMComputeError> {
        self.infer_routed(req).await.map(|r| r.response)
    }

    async fn infer_routed(&self, req: LlmInferenceRequest) -> Result<LlmInference, LLMComputeError> {
        if let Some(why) = model_budget_spent() {
            return Err(LLMComputeError::provider(llm_context::error::ProviderFailure::Refused { code: "model_budget".into() }, why));
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        let alias = req.model_alias.clone();
        let result = tokio::time::timeout(self.timeout, self.inner.infer_routed(req))
            .await
            .map_err(|_| LLMComputeError::Timeout)?;
        if let Ok(LlmInference { response: resp, .. }) = &result {
            record_usage(&alias, resp);
            let model = resp
                .extra
                .as_ref()
                .and_then(|e| e.get("model"))
                .and_then(Value::as_str)
                .map(str::to_string);
            if model.is_some() {
                *self.last_model.lock().expect("lock") = model;
            }
        }
        result
    }
}

// =========================================================================
// Run 记录（F05 / F06）
// =========================================================================

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputRecord {
    /// 本次任务要求（渲染后）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// `explicit` / `group_default` / `stdin` / `structured`。
    pub request_source: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentRecord>,
    /// stdin 的角色：`material`（补充材料）或 `request`（作为任务要求）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin_role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin_chars: Option<usize>,
    /// 结构化输入的消息数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_messages: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileModelStageRecord {
    pub model: String,
    pub analysis: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<AiUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_model: Option<String>,
    pub completed_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunErrorRecord {
    /// `file_model` / `model` / `tool` / `storage` / `output`。
    pub phase: String,
    pub kind: String,
    pub message: String,
    pub recoverable: bool,
    /// 恢复条件说明（等待服务恢复 / 修复凭据 / 修复存储）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    pub at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunResultRecord {
    /// 模型最终完成响应的原文。
    pub raw: String,
    /// 按保存的 result_format 提取的结果。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extracted: Option<ExtractedValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_error: Option<String>,
    /// `--json` 校验结果（未要求时为 None）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_valid: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<AiUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_model: Option<AiUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<AiUsage>,
    /// Host `LlmClient::infer` attempts made for this run, added up by every
    /// executor segment and never reset: xllm adds every call of its run
    /// client (main-loop Rounds, failed ones included, and its own context
    /// compaction summaries) plus the file-model stage; a host such as
    /// libopendan adds its context Rounds (its history summaries excluded).
    #[serde(default)]
    pub llm_requests: u64,
}

fn add_usage(base: &mut Option<AiUsage>, extra: &AiUsage) {
    let mut cur = base.clone().unwrap_or_default();
    fn add(a: &mut Option<u64>, b: Option<u64>) {
        if let Some(b) = b {
            *a = Some(a.unwrap_or(0) + b);
        }
    }
    add(&mut cur.input_tokens, extra.input_tokens);
    add(&mut cur.output_tokens, extra.output_tokens);
    add(&mut cur.total_tokens, extra.total_tokens);
    add(&mut cur.request_units, extra.request_units);
    *base = Some(cur);
}

impl UsageRecord {
    pub fn total(&self) -> Option<AiUsage> {
        let mut t = None;
        for u in [&self.main, &self.file_model, &self.compaction]
            .into_iter()
            .flatten()
        {
            add_usage(&mut t, u);
        }
        t
    }
}

/// `run.json`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub version: u32,
    pub run_id: String,
    pub status: RunStatus,
    pub workdir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_dir: Option<String>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    /// 任务概要（任务要求首行）。
    pub summary: String,
    pub input: InputRecord,
    pub config: EffectiveConfig,
    pub prompt: PromptPlan,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_model_stage: Option<FileModelStageRecord>,
    /// 首次快照前的输入；快照提交后清空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_input: Option<PendingInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_snapshot_idx: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<RunErrorRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<RunResultRecord>,
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default)]
    pub usage: UsageRecord,
    /// 达到限制时的说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_reason: Option<String>,
    /// 中断原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupt_reason: Option<String>,
    /// 本次上下文整理次数。
    #[serde(default)]
    pub compactions: u32,
    #[serde(default)]
    pub pid: u32,
    /// 由宿主（如 libOpenDAN）装配的 Run：提示词与输入来自宿主，xllm 接手时
    /// 不重新装配（Agent Session SDK §8.7 X2）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<HostRunInfo>,
    /// 宿主输入提交门槛：该批输入已写入快照、宿主尚未提交其消费状态。
    /// 非空时任何执行者都不得推理或调用工具（xllm 拒绝接手）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_commit_pending: Option<u64>,
    /// Hints of results shown once in this run (`once` keys of the hint
    /// ledger): a resumed run does not show them again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hints_once: Vec<String>,
    /// 宿主 Run 停在 behavior 交接点：模型声明了 `next_behavior`，转移由
    /// 宿主 Session 提交。非空时状态为 `paused`，任何执行者都不得继续推理；
    /// 宿主重新打开该 Run 执行时清除。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handover: Option<RunHandover>,
}

/// 宿主 Run 的 behavior 交接点（context switch TODO S3）。xllm 只记录事实，
/// 目标的进入模式由宿主读取自己的配置决定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunHandover {
    pub next_behavior: String,
    pub at_ms: u64,
}

/// `next_behavior` 是否指向另一个 behavior（而不是结束 / 等待输入）。
pub fn is_handover_target(next_behavior: &str) -> bool {
    !next_behavior.trim().is_empty() && next_behavior != "WAIT_USER_MSG"
}

fn ensure_workspace_host_runner(record: &RunRecord) -> Result<(), XllmError> {
    if record.host.as_ref().is_some_and(|host| {
        host.extra.get("workspace_binding").is_some_and(|binding| !binding.is_null())
    }) {
        return Err(XllmError::NotResumable {
            run_id: record.run_id.clone(),
            reason: "managed workspace execution requires its Session host to verify the immutable binding and hold the workspace writer lock; use xagent run".into(),
        });
    }
    Ok(())
}

fn ensure_host_report_not_pending(record: &RunRecord) -> Result<(), XllmError> {
    if record
        .host
        .as_ref()
        .and_then(|host| host.extra.get("reports"))
        .and_then(Value::as_array)
        .is_some_and(|reports| {
            reports
                .iter()
                .any(|report| report.get("is_end").and_then(Value::as_bool) == Some(true))
        })
    {
        return Err(XllmError::NotResumable {
            run_id: record.run_id.clone(),
            reason: "an accepted final report requires its host to finish the submission; drive the session with its host runner".into(),
        });
    }
    Ok(())
}

fn ensure_host_final_step_not_pending(
    record: &RunRecord,
    store: &RunStore,
) -> Result<(), XllmError> {
    if record.host.is_some() && record.config.loop_model == LoopModel::Behavior {
        if let Some(idx) = record.latest_snapshot_idx {
            if store.get_snapshot(&record.run_id, idx)?.state.report_end {
                return Err(XllmError::NotResumable {
                    run_id: record.run_id.clone(),
                    reason: "the final XML report requires Session host validation; drive the session with its host runner".into(),
                });
            }
        }
    }
    Ok(())
}

impl RunRecord {
    /// 构造一条最小记录（供测试与工具适配层使用；不写盘）。
    pub fn synthetic(run_id: &str, workdir: &Path, status: RunStatus) -> Self {
        let now = now_ms();
        let tools = EffectiveTools::default();
        let runtime_protocol = build_runtime_protocol(LoopModel::FunctionCall, &tools, false);
        Self {
            version: RUN_RECORD_VERSION,
            run_id: run_id.to_string(),
            status,
            workdir: workdir.display().to_string(),
            runs_dir: None,
            created_at_ms: now,
            updated_at_ms: now,
            summary: String::new(),
            input: InputRecord {
                request: None,
                request_source: "structured".into(),
                ..Default::default()
            },
            config: EffectiveConfig {
                runtime: RuntimeConfig {
                    workdir: Some(workdir.display().to_string()),
                    ..Default::default()
                },
                runtime_descriptor: RuntimeDescriptor {
                    runtime_id: String::new(),
                    kind: "native".into(),
                    host: Some(crate::runtime::native_host_id()),
                    target: Value::Null,
                    workdir: workdir.display().to_string(),
                    capabilities: Default::default(),
                },
                provider: ProviderConfig::default(),
                model: "llm.chat".into(),
                file_model: None,
                loop_model: LoopModel::FunctionCall,
                limits: RunLimits {
                    max_tokens: None,
                    max_tool_iterations: DEFAULT_MAX_TOOL_ITERATIONS,
                    timeout_secs: DEFAULT_TIMEOUT_SECS,
                    llm_timeout_secs: DEFAULT_LLM_TIMEOUT_SECS,
                    context_window_tokens: None,
                    context_yield_ratio: None,
                    max_consecutive_errors: None,
                },
                run_logs: RunLogLevel::Info,
                result_format: ResultFormat::Raw,
                json: false,
                json_schema: None,
                disable_capabilities: Vec::new(),
                web_search: false,
                tools,
                config_files: Vec::new(),
                sources: BTreeMap::new(),
            },
            prompt: PromptPlan {
                mode: PromptMode::Custom,
                group: None,
                loop_model: LoopModel::FunctionCall,
                sections: Vec::new(),
                custom_system: None,
                custom_system_source: None,
                runtime_protocol: runtime_protocol.clone(),
                protocol_version: RUNTIME_PROTOCOL_VERSION.into(),
                system_prompt: runtime_protocol,
                user_request: None,
                user_request_source: "structured".into(),
                template_vars: BTreeMap::new(),
                runtime_vars: BTreeMap::new(),
            },
            file_model_stage: None,
            pending_input: None,
            latest_snapshot_idx: None,
            last_error: None,
            result: None,
            artifacts: Vec::new(),
            usage: UsageRecord::default(),
            limit_reason: None,
            interrupt_reason: None,
            compactions: 0,
            pid: std::process::id(),
            host: None,
            host_commit_pending: None,
            handover: None,
            hints_once: Vec::new(),
        }
    }

    /// 是否可恢复：非终态且存在快照或尚未开始主模型阶段。
    pub fn resumable(&self) -> bool {
        !self.status.is_terminal()
    }

    /// The command that continues this run (`agent_tool xllm`; the runs
    /// directory is named so it is found from any working directory).
    pub fn resume_command(&self) -> String {
        match &self.runs_dir {
            Some(dir) => format!(
                "agent_tool xllm --resume --run {} --runs-dir {}",
                self.run_id,
                crate::runtime::shell_quote(dir)
            ),
            None => format!("agent_tool xllm --resume --run {}", self.run_id),
        }
    }
}

/// 列表条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunSummary {
    pub run_id: String,
    pub summary: String,
    pub workdir: String,
    pub status: RunStatus,
    pub status_label: String,
    pub is_terminal: bool,
    pub resumable: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    /// 记录写着执行中但进程已消失。
    #[serde(default)]
    pub stale_running: bool,
}

// -------------------------------------------------------------------------
// 存储后端
// -------------------------------------------------------------------------

/// 内存后端（`runs_dir: none`）。
#[derive(Default)]
pub struct MemoryStore {
    records: HashMap<String, RunRecord>,
    snapshots: HashMap<String, Vec<LLMContextSnapshot>>,
}

/// Runs 目录访问。`Memory` 用于 `runs_dir: none`。
#[derive(Clone)]
pub enum RunStore {
    Disk { runs_dir: PathBuf },
    Memory(Arc<Mutex<MemoryStore>>),
}

impl std::fmt::Debug for RunStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunStore::Disk { runs_dir } => write!(f, "RunStore::Disk({})", runs_dir.display()),
            RunStore::Memory(_) => write!(f, "RunStore::Memory"),
        }
    }
}

impl RunStore {
    pub fn disk(runs_dir: impl Into<PathBuf>) -> Self {
        RunStore::Disk {
            runs_dir: runs_dir.into(),
        }
    }

    pub fn memory() -> Self {
        RunStore::Memory(Arc::new(Mutex::new(MemoryStore::default())))
    }

    pub fn runs_dir(&self) -> Option<&Path> {
        match self {
            RunStore::Disk { runs_dir } => Some(runs_dir),
            RunStore::Memory(_) => None,
        }
    }

    pub fn is_persistent(&self) -> bool {
        matches!(self, RunStore::Disk { .. })
    }

    pub fn run_dir(&self, run_id: &str) -> Option<PathBuf> {
        self.runs_dir().map(|d| d.join(run_id))
    }

    /// 确保 Runs 目录可写（F05：执行前检查）。
    pub fn ensure_writable(&self) -> Result<(), XllmError> {
        if let RunStore::Disk { runs_dir } = self {
            std::fs::create_dir_all(runs_dir).map_err(|e| {
                XllmError::Storage(format!(
                    "runs directory {} cannot be created: {e}",
                    runs_dir.display()
                ))
            })?;
            let probe = runs_dir.join(format!(".probe-{}", std::process::id()));
            std::fs::write(&probe, b"").map_err(|e| {
                XllmError::Storage(format!(
                    "runs directory {} is not writable: {e}",
                    runs_dir.display()
                ))
            })?;
            let _ = std::fs::remove_file(&probe);
        }
        Ok(())
    }

    /// 创建新的 Run 目录并返回 run_id（目录已存在时换编号重试）。
    pub fn create_run(&self) -> Result<String, XllmError> {
        for _ in 0..8 {
            let run_id = generate_run_id();
            match self {
                RunStore::Disk { runs_dir } => {
                    let dir = runs_dir.join(&run_id);
                    match std::fs::create_dir(&dir) {
                        Ok(()) => {
                            std::fs::create_dir_all(dir.join("snapshots"))?;
                            return Ok(run_id);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(e) => {
                            return Err(XllmError::Storage(format!(
                                "cannot create run directory {}: {e}",
                                dir.display()
                            )))
                        }
                    }
                }
                RunStore::Memory(m) => {
                    let guard = m.lock().expect("memory store lock");
                    if guard.records.contains_key(&run_id) {
                        continue;
                    }
                    return Ok(run_id);
                }
            }
        }
        Err(XllmError::Storage("cannot allocate a unique run id".into()))
    }

    pub fn write_record(&self, rec: &RunRecord) -> Result<(), XllmError> {
        match self {
            RunStore::Disk { runs_dir } => {
                let dir = runs_dir.join(&rec.run_id);
                std::fs::create_dir_all(&dir)?;
                let path = dir.join("run.json");
                let tmp = dir.join(format!(
                    "run.json.tmp-{}-{}",
                    std::process::id(),
                    RUN_ID_COUNTER.fetch_add(1, Ordering::SeqCst)
                ));
                let bytes = serde_json::to_vec_pretty(rec)
                    .map_err(|e| XllmError::Storage(format!("serialize run.json: {e}")))?;
                write_file_synced(&tmp, &bytes)
                    .map_err(|e| XllmError::Storage(format!("write {}: {e}", tmp.display())))?;
                std::fs::rename(&tmp, &path)
                    .map_err(|e| XllmError::Storage(format!("commit {}: {e}", path.display())))?;
                sync_dir(&dir)
                    .map_err(|e| XllmError::Storage(format!("sync {}: {e}", dir.display())))?;
                Ok(())
            }
            RunStore::Memory(m) => {
                m.lock()
                    .expect("memory store lock")
                    .records
                    .insert(rec.run_id.clone(), rec.clone());
                Ok(())
            }
        }
    }

    pub fn read_record(&self, run_id: &str) -> Result<RunRecord, XllmError> {
        match self {
            RunStore::Disk { runs_dir } => {
                let path = runs_dir.join(run_id).join("run.json");
                let bytes = match std::fs::read(&path) {
                    Ok(b) => b,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        return Err(XllmError::RunNotFound {
                            run_id: run_id.to_string(),
                            runs_dir: runs_dir.display().to_string(),
                        })
                    }
                    Err(e) => {
                        return Err(XllmError::Storage(format!("read {}: {e}", path.display())))
                    }
                };
                let value: Value =
                    serde_json::from_slice(&bytes).map_err(|e| XllmError::CorruptedRun {
                        run_id: run_id.into(),
                        reason: e.to_string(),
                    })?;
                if value.get("version").and_then(Value::as_u64) != Some(RUN_RECORD_VERSION as u64) {
                    return Err(XllmError::NotResumable {
                        run_id: run_id.into(),
                        reason: "unsupported run record version".into(),
                    });
                }
                serde_json::from_slice::<RunRecord>(&bytes).map_err(|e| XllmError::CorruptedRun {
                    run_id: run_id.to_string(),
                    reason: format!("run.json unreadable: {e}"),
                })
            }
            RunStore::Memory(m) => m
                .lock()
                .expect("memory store lock")
                .records
                .get(run_id)
                .cloned()
                .ok_or_else(|| XllmError::RunNotFound {
                    run_id: run_id.to_string(),
                    runs_dir: "(memory)".into(),
                }),
        }
    }

    pub fn list_records(&self) -> Result<Vec<RunRecord>, XllmError> {
        match self {
            RunStore::Disk { runs_dir } => {
                let mut out = Vec::new();
                let entries = match std::fs::read_dir(runs_dir) {
                    Ok(e) => e,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
                    Err(e) => {
                        return Err(XllmError::Storage(format!(
                            "read runs directory {}: {e}",
                            runs_dir.display()
                        )))
                    }
                };
                for entry in entries.flatten() {
                    let path = entry.path().join("run.json");
                    if !path.is_file() {
                        continue;
                    }
                    if let Ok(bytes) = std::fs::read(&path) {
                        if let Ok(rec) = serde_json::from_slice::<RunRecord>(&bytes) {
                            out.push(rec);
                        }
                    }
                }
                Ok(out)
            }
            RunStore::Memory(m) => Ok(m
                .lock()
                .expect("memory store lock")
                .records
                .values()
                .cloned()
                .collect()),
        }
    }

    pub fn put_snapshot(&self, run_id: &str, snap: &LLMContextSnapshot) -> Result<u32, XllmError> {
        match self {
            RunStore::Disk { runs_dir } => {
                let dir = runs_dir.join(run_id).join("snapshots");
                std::fs::create_dir_all(&dir)?;
                let next = self
                    .list_snapshots(run_id)?
                    .last()
                    .copied()
                    .map_or(1, |i| i + 1);
                let path = dir.join(format!("{next:04}.json"));
                let tmp = dir.join(format!("{next:04}.json.tmp"));
                let bytes = serde_json::to_vec(snap)
                    .map_err(|e| XllmError::Storage(format!("serialize snapshot: {e}")))?;
                write_file_synced(&tmp, &bytes)?;
                std::fs::rename(&tmp, &path)?;
                sync_dir(&dir)?;
                Ok(next)
            }
            RunStore::Memory(m) => {
                let mut g = m.lock().expect("memory store lock");
                let v = g.snapshots.entry(run_id.to_string()).or_default();
                v.push(snap.clone());
                Ok(v.len() as u32)
            }
        }
    }

    pub fn get_snapshot(&self, run_id: &str, idx: u32) -> Result<LLMContextSnapshot, XllmError> {
        match self {
            RunStore::Disk { runs_dir } => {
                let path = runs_dir
                    .join(run_id)
                    .join("snapshots")
                    .join(format!("{idx:04}.json"));
                let bytes = std::fs::read(&path).map_err(|e| XllmError::CorruptedRun {
                    run_id: run_id.to_string(),
                    reason: format!("snapshot {idx} missing at {}: {e}", path.display()),
                })?;
                serde_json::from_slice(&bytes).map_err(|e| XllmError::CorruptedRun {
                    run_id: run_id.to_string(),
                    reason: format!("snapshot {idx} unreadable: {e}"),
                })
            }
            RunStore::Memory(m) => m
                .lock()
                .expect("memory store lock")
                .snapshots
                .get(run_id)
                .and_then(|v| v.get((idx as usize).saturating_sub(1)))
                .cloned()
                .ok_or_else(|| XllmError::CorruptedRun {
                    run_id: run_id.to_string(),
                    reason: format!("snapshot {idx} missing"),
                }),
        }
    }

    pub fn list_snapshots(&self, run_id: &str) -> Result<Vec<u32>, XllmError> {
        match self {
            RunStore::Disk { runs_dir } => {
                let dir = runs_dir.join(run_id).join("snapshots");
                if !dir.exists() {
                    return Ok(Vec::new());
                }
                let mut idxs: Vec<u32> = std::fs::read_dir(&dir)?
                    .filter_map(|e| e.ok())
                    .filter_map(|e| {
                        let name = e.file_name().into_string().ok()?;
                        name.strip_suffix(".json")?.parse::<u32>().ok()
                    })
                    .collect();
                idxs.sort();
                Ok(idxs)
            }
            RunStore::Memory(m) => Ok((1..=m
                .lock()
                .expect("memory store lock")
                .snapshots
                .get(run_id)
                .map(|v| v.len())
                .unwrap_or(0) as u32)
                .collect()),
        }
    }

    /// 持有 Run 执行锁（`<run>/.lock`，长期持有的排他 flock）。被占用返回
    /// `Ok(None)`；内存模式返回 `Ok(None)` 以外的空锁无意义，因此报错。
    pub fn lock_run(&self, run_id: &str) -> Result<Option<FileLock>, XllmError> {
        match self.run_dir(run_id) {
            Some(dir) => FileLock::try_acquire(&dir.join(".lock")),
            None => Err(XllmError::Storage(
                "memory run store has no run locks".into(),
            )),
        }
    }

    /// 删除 Run 目录。调用方须持有该 Run 的锁并确认没有未核对的执行。
    pub fn remove_run(&self, run_id: &str) -> Result<(), XllmError> {
        match self {
            RunStore::Disk { runs_dir } => {
                let dir = runs_dir.join(run_id);
                match std::fs::remove_dir_all(&dir) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        return Err(XllmError::Storage(format!("remove {}: {e}", dir.display())))
                    }
                }
                let _ = sync_dir(runs_dir);
                Ok(())
            }
            RunStore::Memory(m) => {
                let mut g = m.lock().expect("memory store lock");
                g.records.remove(run_id);
                g.snapshots.remove(run_id);
                Ok(())
            }
        }
    }

    /// 裁剪旧快照：保留 `keep` 中的编号与最新的 `keep_latest` 份。
    pub fn prune_snapshots(
        &self,
        run_id: &str,
        keep: &[u32],
        keep_latest: usize,
    ) -> Result<usize, XllmError> {
        let RunStore::Disk { runs_dir } = self else {
            return Ok(0);
        };
        let idxs = self.list_snapshots(run_id)?;
        let cut = idxs.len().saturating_sub(keep_latest);
        let mut removed = 0;
        for idx in &idxs[..cut] {
            if keep.contains(idx) {
                continue;
            }
            let p = runs_dir
                .join(run_id)
                .join("snapshots")
                .join(format!("{idx:04}.json"));
            if std::fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// 该 Run 是否正被某个进程执行（持有 `.lock`）。内存模式恒为 false。
    pub fn is_run_live(&self, run_id: &str) -> bool {
        let Some(dir) = self.run_dir(run_id) else {
            return false;
        };
        let lock_path = dir.join(".lock");
        let Ok(file) = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&lock_path)
        else {
            return false;
        };
        match FileExt::try_lock_exclusive(&file) {
            Ok(()) => {
                let _ = FileExt::unlock(&file);
                false
            }
            Err(_) => true,
        }
    }

    pub fn summarize(&self, rec: &RunRecord) -> RunSummary {
        let stale = rec.status == RunStatus::Running && !self.is_run_live(&rec.run_id);
        let status = if stale {
            RunStatus::Interrupted
        } else {
            rec.status
        };
        RunSummary {
            run_id: rec.run_id.clone(),
            summary: rec.summary.clone(),
            workdir: rec.workdir.clone(),
            status,
            status_label: status.label().to_string(),
            is_terminal: status.is_terminal(),
            resumable: !status.is_terminal() && status != RunStatus::Running,
            created_at_ms: rec.created_at_ms,
            updated_at_ms: rec.updated_at_ms,
            stale_running: stale,
        }
    }
}

/// 进程级 flock 句柄；drop 即释放。
pub struct FileLock {
    _file: File,
    pub path: PathBuf,
}

impl FileLock {
    /// 非阻塞获取；被占用返回 `Ok(None)`。
    pub fn try_acquire(path: &Path) -> Result<Option<FileLock>, XllmError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                XllmError::Storage(format!(
                    "cannot create lock directory {}: {e}",
                    parent.display()
                ))
            })?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| XllmError::Storage(format!("cannot open lock {}: {e}", path.display())))?;
        match FileExt::try_lock_exclusive(&file) {
            Ok(()) => {
                let _ = std::fs::write(path, format!("{}\n", std::process::id()));
                Ok(Some(FileLock {
                    _file: file,
                    path: path.to_path_buf(),
                }))
            }
            Err(_) => Ok(None),
        }
    }
}

/// 写文件并 fsync（Run 记录与快照先落盘，再原子发布）。
fn write_file_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut f = File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// fsync 目录，使其中的 rename 持久化。
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

fn workdir_lock_path(lock_dir: &Path, workdir: &Path) -> PathBuf {
    let key = blake3::hash(workdir.display().to_string().as_bytes()).to_hex();
    lock_dir.join(format!("{}.lock", &key.as_str()[..24]))
}

fn read_lock_owner(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

static RUN_ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// `YYYYMMDD-HHMMSS-<6 hex>`：本地时间便于阅读，随机后缀防冲突。
pub fn generate_run_id() -> String {
    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let counter = RUN_ID_COUNTER.fetch_add(1, Ordering::SeqCst);
    let seed = format!("{nanos}:{}:{counter}", std::process::id());
    let hash = blake3::hash(seed.as_bytes()).to_hex();
    format!("{ts}-{}", &hash.as_str()[..6])
}

fn summarize_request(text: &str) -> String {
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    truncate_chars(first, 80)
}

// =========================================================================
// 结果提取（F07）
// =========================================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExtractedValue {
    Text { text: String },
    Json { value: Value },
    Xml { xml: String },
}

impl ExtractedValue {
    /// 文本输出形态：字符串按正文输出，JSON 结构序列化，XML 保留结构。
    pub fn to_output_text(&self) -> String {
        match self {
            ExtractedValue::Text { text } => text.clone(),
            ExtractedValue::Json { value } => {
                serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
            }
            ExtractedValue::Xml { xml } => xml.clone(),
        }
    }

    /// `--json` 校验：必须是合法 JSON。
    pub fn as_json(&self) -> Result<Value, String> {
        match self {
            ExtractedValue::Json { value } => Ok(value.clone()),
            ExtractedValue::Text { text } => {
                let stripped = strip_code_fences(text);
                serde_json::from_str::<Value>(stripped.trim())
                    .map_err(|e| format!("result is not valid JSON: {e}"))
            }
            ExtractedValue::Xml { .. } => Err("result is XML, not JSON".to_string()),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            ExtractedValue::Text { .. } => "text",
            ExtractedValue::Json { .. } => "json",
            ExtractedValue::Xml { .. } => "xml",
        }
    }
}

/// 对最终完成响应应用 `result_format`。失败时明确报错，不回退 raw。
pub fn extract_result(raw: &str, fmt: &ResultFormat) -> Result<ExtractedValue, XllmError> {
    let segments = match fmt {
        ResultFormat::Raw => {
            return Ok(ExtractedValue::Text {
                text: raw.to_string(),
            })
        }
        ResultFormat::Path { segments } => segments,
    };
    let body = strip_code_fences(raw);
    let trimmed = body.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        let mut cur: Value = serde_json::from_str(trimmed).map_err(|e| {
            XllmError::Extract(format!(
                "final response looks like JSON but does not parse: {e}"
            ))
        })?;
        for (i, seg) in segments.iter().enumerate() {
            let path_so_far = segments[..=i].join(".");
            cur = match cur {
                Value::Object(mut m) => m.remove(seg).ok_or_else(|| {
                    XllmError::Extract(format!(
                        "JSON field `result.{path_so_far}` is missing (available: {})",
                        m.keys().cloned().collect::<Vec<_>>().join(", ")
                    ))
                })?,
                Value::Array(mut a) => {
                    let idx: usize = seg.parse().map_err(|_| {
                        XllmError::Extract(format!(
                            "`result.{path_so_far}`: parent is an array, segment `{seg}` is not an index"
                        ))
                    })?;
                    if idx >= a.len() {
                        return Err(XllmError::Extract(format!(
                            "`result.{path_so_far}`: index {idx} out of range ({} items)",
                            a.len()
                        )));
                    }
                    a.swap_remove(idx)
                }
                other => {
                    return Err(XllmError::Extract(format!(
                        "`result.{path_so_far}`: cannot descend into a {} value",
                        match other {
                            Value::Null => "null",
                            Value::Bool(_) => "boolean",
                            Value::Number(_) => "number",
                            Value::String(_) => "string",
                            _ => "scalar",
                        }
                    )))
                }
            };
        }
        return Ok(match cur {
            Value::String(text) => ExtractedValue::Text { text },
            value => ExtractedValue::Json { value },
        });
    }
    if trimmed.starts_with('<') {
        let roots = scan_xml_elements(trimmed);
        let root = roots.into_iter().next().ok_or_else(|| {
            XllmError::Extract("final response looks like XML but has no root element".to_string())
        })?;
        let mut cur = root;
        for (i, seg) in segments.iter().enumerate() {
            let path_so_far = segments[..=i].join(".");
            let matches: Vec<XmlElement> = cur
                .children()
                .into_iter()
                .filter(|c| &c.name == seg)
                .collect();
            match matches.len() {
                0 => {
                    return Err(XllmError::Extract(format!(
                        "XML element `result.{path_so_far}` not found under <{}>",
                        cur.name
                    )))
                }
                1 => cur = matches.into_iter().next().unwrap(),
                n => {
                    return Err(XllmError::Extract(format!(
                    "XML path `result.{path_so_far}` matches {n} elements; the path must be unique"
                )))
                }
            }
        }
        return Ok(if cur.children().is_empty() {
            ExtractedValue::Text { text: cur.text() }
        } else {
            ExtractedValue::Xml {
                xml: cur.body.trim().to_string(),
            }
        });
    }
    Err(XllmError::Extract(format!(
        "final response is neither JSON nor XML, cannot apply `{}` (use raw or adjust output_format)",
        fmt.as_string()
    )))
}

/// 从已保存的最终原文重新导出（`xllm result`）。
pub fn export_result(
    record: &RunRecord,
    fmt: Option<&ResultFormat>,
) -> Result<ExtractedValue, XllmError> {
    let result = record.result.as_ref().ok_or_else(|| {
        XllmError::Other(format!(
            "run `{}` has no final response yet (status: {})",
            record.run_id,
            record.status.label()
        ))
    })?;
    let fmt = fmt.unwrap_or(&record.config.result_format);
    extract_result(&result.raw, fmt)
}

// =========================================================================
// 任务准备（F02 / F03 / F04 / F10 / F11 汇合点）
// =========================================================================

/// 文件模型阶段计划。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileStagePlan {
    pub model: String,
    pub request_text: String,
    pub images: Vec<(String, ResourceRef)>,
}

/// 首次快照之前需要保留的输入（含附件正文），使文件模型阶段失败后也能 resume。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingInput {
    pub initial_messages: Vec<AiMessage>,
    pub main_user_parts: Vec<AiContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_stage: Option<FileStagePlan>,
}

/// 预检完成、尚未建立 Run 的任务。
pub struct PreparedTask {
    pub workdir: PathBuf,
    pub store: RunStore,
    pub config: EffectiveConfig,
    pub merged: MergedConfig,
    pub prompt: PromptPlan,
    pub input: InputRecord,
    pub summary: String,
    /// 主模型的初始消息（不含文件模型分析；有文件阶段时在执行时重组）。
    pub initial_messages: Vec<AiMessage>,
    /// 文件模型阶段（有图片且配置了 file_model 时）。
    pub file_stage: Option<FileStagePlan>,
    /// 有文件阶段时，主模型 user 消息的文本部分（分析结果插入其后）。
    pub main_user_parts: Vec<AiContent>,
    pub tools: EffectiveTools,
    manager: XllmToolManager,
}

impl std::fmt::Debug for PreparedTask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedTask")
            .field("workdir", &self.workdir)
            .field("model", &self.config.model)
            .field("loop_model", &self.config.loop_model)
            .field("summary", &self.summary)
            .finish()
    }
}

/// 任务入口。
pub struct XllmTask;

impl XllmTask {
    /// 合并配置、选组、展开工具、读取材料、组装提示词并校验；不建立 Run。
    pub async fn prepare(
        workdir: &Path,
        input: TaskInput,
        overrides: TaskOverrides,
        deps: &XllmDeps,
    ) -> Result<PreparedTask, XllmError> {
        let workdir = workdir.canonicalize().map_err(|e| {
            XllmError::Input(format!(
                "working directory {} is not accessible: {e}",
                workdir.display()
            ))
        })?;
        if !workdir.is_dir() {
            return Err(XllmError::Input(format!(
                "working directory {} is not a directory",
                workdir.display()
            )));
        }
        let base_dir = input
            .base_dir
            .clone()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| workdir.clone()));

        // ---- 输入互斥 ----
        if overrides.select.is_some() && overrides.system.is_some() {
            return Err(XllmError::Input(
                "--select and --system are mutually exclusive (custom prompt vs. standard group assembly)".into(),
            ));
        }
        if input.structured.is_some()
            && (input.user.is_some()
                || !input.attachments.is_empty()
                || input.stdin.is_some()
                || overrides.select.is_some()
                || overrides.system.is_some())
        {
            return Err(XllmError::Input(
                "--input-file is mutually exclusive with question/--user/--system/--select/--file/--image/stdin".into(),
            ));
        }
        if let Some(s) = &input.stdin {
            if s.trim().is_empty() {
                return Err(XllmError::Input(
                    "stdin was connected but contained no usable input; check the upstream command and its exit status".into(),
                ));
            }
        }

        // ---- 配置合并 ----
        let layers = load_config_layers(&workdir)?;
        let merged = merge_config_layers(&layers)?;
        let mut sources = merged.sources.clone();

        let mut provider = merged.provider.clone();
        if let Some(k) = overrides.provider {
            if provider.kind != Some(k) {
                provider = ProviderConfig {
                    kind: Some(k),
                    ..Default::default()
                };
            }
            sources.insert("provider.type".into(), "cli".into());
        }
        let provider_kind = provider.effective_kind();
        let model = match (&overrides.model, &merged.model) {
            (Some(m), _) => {
                sources.insert("model".into(), "cli".into());
                m.clone()
            }
            (None, Some(m)) => m.clone(),
            (None, None) => match provider_kind {
                ProviderKind::Buckyos => {
                    sources.insert("model".into(), "default".into());
                    "llm.chat".to_string()
                }
                ProviderKind::Openai => return Err(XllmError::Capability(
                    "openai provider requires a model: set `model` in .llm_context or pass --model"
                        .into(),
                )),
            },
        };
        let file_model = match (&overrides.file_model, &merged.file_model) {
            (Some(m), _) => {
                sources.insert("file_model".into(), "cli".into());
                Some(m.clone())
            }
            (None, m) => m.clone(),
        };
        let loop_model = match (overrides.loop_model, merged.loop_model) {
            (Some(l), _) => {
                sources.insert("loop_model".into(), "cli".into());
                l
            }
            (None, Some(l)) => l,
            (None, None) => {
                sources.insert("loop_model".into(), "default".into());
                LoopModel::FunctionCall
            }
        };
        let result_format = match (&overrides.result_format, &merged.result_format) {
            (Some(f), _) => {
                sources.insert("result_format".into(), "cli".into());
                f.clone()
            }
            (None, Some(f)) => f.clone(),
            (None, None) => {
                sources.insert("result_format".into(), "default".into());
                ResultFormat::Raw
            }
        };
        // `--json` / an SDK schema, or the `.llm_context` keys.
        let json_out = overrides.json
            || merged.json == Some(true)
            || overrides.json_schema.is_some()
            || merged.json_schema.is_some();
        let json_schema = overrides
            .json_schema
            .clone()
            .or_else(|| merged.json_schema.clone());
        let run_logs = match (overrides.run_logs, merged.run_logs) {
            (Some(l), _) => {
                sources.insert("run_logs".into(), "cli".into());
                l
            }
            (None, Some(l)) => l,
            (None, None) => RunLogLevel::Info,
        };
        macro_rules! pick_limit {
            ($cli:expr, $file:expr, $default:expr, $name:expr) => {
                match ($cli, $file) {
                    (Some(v), _) => {
                        sources.insert($name.into(), "cli".into());
                        v
                    }
                    (None, Some(v)) => v,
                    (None, None) => {
                        sources.insert($name.into(), "default".into());
                        $default
                    }
                }
            };
        }
        let limits = RunLimits {
            max_tokens: match (overrides.max_tokens, merged.max_tokens) {
                (Some(v), _) => {
                    sources.insert("max_tokens".into(), "cli".into());
                    Some(v)
                }
                (None, v) => v,
            },
            max_tool_iterations: pick_limit!(
                overrides.max_tool_iterations,
                merged.max_tool_iterations,
                DEFAULT_MAX_TOOL_ITERATIONS,
                "max_tool_iterations"
            ),
            timeout_secs: pick_limit!(
                overrides.timeout_secs,
                merged.timeout,
                DEFAULT_TIMEOUT_SECS,
                "timeout"
            ),
            llm_timeout_secs: pick_limit!(
                overrides.llm_timeout_secs,
                merged.llm_timeout,
                DEFAULT_LLM_TIMEOUT_SECS,
                "llm_timeout"
            ),
            context_window_tokens: merged.context_window,
            context_yield_ratio: merged.context_yield_ratio,
            max_consecutive_errors: merged.max_consecutive_errors,
        };
        let store = match (&overrides.runs_dir, &merged.runs_dir) {
            (Some(p), _) => {
                sources.insert("runs_dir".into(), "cli".into());
                RunStore::disk(resolve_config_path(&p.display().to_string(), &base_dir))
            }
            (None, Some(RunsDirSetting::Disabled)) => RunStore::memory(),
            (None, Some(RunsDirSetting::Path { path })) => RunStore::disk(path.clone()),
            (None, None) => {
                sources.insert("runs_dir".into(), "default".into());
                RunStore::disk(resolve_config_path(DEFAULT_RUNS_DIR, &base_dir))
            }
        };
        if json_out && loop_model == LoopModel::Behavior && result_format == ResultFormat::Raw
        {
            return Err(XllmError::Capability(
                "--json cannot be satisfied with `loop_model: behavior` and `result_format: raw` (the raw behavior response is XML); use e.g. `result_format: result.report`".into(),
            ));
        }
        if overrides.web_search {
            if provider_kind != ProviderKind::Buckyos {
                return Err(XllmError::Capability(
                    "--web-search needs the buckyos provider: the model's own web search goes through AICC".into(),
                ));
            }
            if overrides
                .disable_capabilities
                .iter()
                .any(|c| c == features::WEB_SEARCH)
            {
                return Err(XllmError::Input(
                    "web_search is both enabled and in disable_capabilities".into(),
                ));
            }
            sources.insert("web_search".into(), "cli".into());
        }

        // ---- 模式与选组 ----
        let structured = input.structured.is_some();
        let group_name = if structured {
            None
        } else {
            select_prompt_group(&merged, &overrides)?
        };
        if group_name.is_some() && overrides.select.is_some() {
            sources.insert("prompt.select".into(), "cli".into());
        }
        let group = group_name
            .as_ref()
            .and_then(|n| merged.prompt.groups.get(n))
            .cloned();

        // ---- 工具 ----
        let (tools_cfg, tool_sources) =
            compute_tools_config(&merged, group.as_ref(), overrides.tools, group.is_some());
        let mut runtime_config = merged.runtime.clone();
        if let Some(r) = &overrides.runtime {
            runtime_config.merge_over(r);
        }
        let mut open = RuntimeOpenCtx::new(&workdir, "pending", loop_model);
        open.sources = tool_sources;
        open.env = deps.runtime_env.clone();
        open.path_prefix = deps.runtime_path_prefix.clone();
        let (runtime, tools, manager) =
            crate::runtime::open_runtime(&runtime_config, &open, &tools_cfg, deps).await?;
        let runtime_config = runtime.config();
        let runtime_descriptor = runtime.descriptor().clone();

        // ---- 提示词 ----
        let env = TemplateEnv::for_new_run(
            manager
                .runtime_info()
                .ok_or_else(|| XllmError::Capability("runtime info unavailable".into()))?,
        );
        let prompt = if structured {
            let runtime_protocol = build_runtime_protocol(loop_model, &tools, json_out);
            PromptPlan {
                mode: PromptMode::Custom,
                group: None,
                loop_model,
                sections: Vec::new(),
                custom_system: None,
                custom_system_source: Some("structured input".into()),
                runtime_protocol: runtime_protocol.clone(),
                protocol_version: RUNTIME_PROTOCOL_VERSION.into(),
                system_prompt: format!(
                    "## capabilities\n{}\n\n## runtime_protocol\n{}\n",
                    build_capabilities_text(loop_model, &tools, overrides.web_search),
                    runtime_protocol.trim_end()
                ),
                user_request: None,
                user_request_source: "structured".into(),
                template_vars: BTreeMap::new(),
                runtime_vars: env.runtime.clone(),
            }
        } else {
            assemble_prompt(&PromptAssembly {
                merged: &merged,
                overrides: &overrides,
                group_name: group_name.as_deref(),
                group: group.as_ref(),
                loop_model,
                tools: &tools,
                env: &env,
                json: json_out,
            })?
        };

        // ---- 任务要求 ----
        let explicit = input
            .user
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let (request, request_source, stdin_role) = if structured {
            (None, "structured".to_string(), None)
        } else if let Some(u) = explicit {
            (
                Some(u),
                "explicit".to_string(),
                input.stdin.as_ref().map(|_| "material".to_string()),
            )
        } else if let Some(g) = prompt.user_request.clone() {
            (
                Some(g),
                "group_default".to_string(),
                input.stdin.as_ref().map(|_| "material".to_string()),
            )
        } else if let Some(s) = input.stdin.as_ref() {
            (
                Some(s.trim_end().to_string()),
                "stdin".to_string(),
                Some("request".to_string()),
            )
        } else if input.user.is_some() {
            return Err(XllmError::Input("the task request is empty".into()));
        } else if group_name.is_some() {
            return Err(XllmError::Input(format!(
                "prompt group `{}` has no default task; pass a question or configure `default_user`",
                group_name.as_deref().unwrap_or("")
            )));
        } else if !input.attachments.is_empty() {
            return Err(XllmError::Input(
                "attachments were given without a task request; add a question or --user".into(),
            ));
        } else {
            return Err(XllmError::Input(
                "no task request: pass a question, --user, --select <group with default_user>, or pipe input".into(),
            ));
        };

        // ---- 附件 ----
        let (loaded, attachment_records) = load_attachments(&input.attachments, &base_dir)?;
        let has_images = loaded
            .iter()
            .any(|a| matches!(a, LoadedAttachment::Image { .. }));

        // ---- 消息组装 ----
        let mut user_parts: Vec<AiContent> = Vec::new();
        let mut text_material_parts: Vec<AiContent> = Vec::new();
        let mut images: Vec<(String, ResourceRef)> = Vec::new();
        if let Some(r) = &request {
            user_parts.push(AiContent::text(r.clone()));
        }
        let mut image_index = 0usize;
        for att in &loaded {
            match att {
                LoadedAttachment::Text { label, text } => {
                    let part = AiContent::text(format!(
                        "<material name=\"{}\">\n{}\n</material>",
                        xml_escape(label),
                        text
                    ));
                    text_material_parts.push(part);
                }
                LoadedAttachment::Image { label, source } => {
                    image_index += 1;
                    images.push((format!("image {image_index}: {label}"), source.clone()));
                }
            }
        }
        let stdin_part = match (&input.stdin, stdin_role.as_deref()) {
            (Some(s), Some("material")) => Some(AiContent::text(format!(
                "<stdin>\n{}\n</stdin>",
                s.trim_end()
            ))),
            _ => None,
        };

        let file_stage = if has_images {
            file_model.as_ref().map(|fm| FileStagePlan {
                model: fm.clone(),
                request_text: request.clone().unwrap_or_default(),
                images: images.clone(),
            })
        } else {
            None
        };

        // 主模型 user 消息：要求 → 材料（命令顺序；图片在无文件模型时直接进入）→ stdin。
        let mut main_user_parts = user_parts.clone();
        let mut ordered_parts: Vec<AiContent> = Vec::new();
        let mut img_iter = images.iter();
        for att in &loaded {
            match att {
                LoadedAttachment::Text { .. } => {
                    if let Some(p) = text_material_parts.first().cloned() {
                        text_material_parts.remove(0);
                        ordered_parts.push(p);
                    }
                }
                LoadedAttachment::Image { .. } => {
                    if let Some((label, src)) = img_iter.next() {
                        if file_stage.is_none() {
                            ordered_parts.push(AiContent::text(format!("[{label}]")));
                            ordered_parts.push(AiContent::image(src.clone()));
                        }
                    }
                }
            }
        }
        main_user_parts.extend(ordered_parts);
        if let Some(p) = stdin_part {
            main_user_parts.push(p);
        }

        let initial_messages: Vec<AiMessage> = if let Some(msgs) = input.structured.clone() {
            let mut out = vec![AiMessage::text(
                AiRole::System,
                prompt.system_prompt.clone(),
            )];
            out.extend(msgs);
            out
        } else {
            vec![
                AiMessage::text(AiRole::System, prompt.system_prompt.clone()),
                AiMessage::new(AiRole::User, main_user_parts.clone()),
            ]
        };

        let summary = request
            .as_deref()
            .map(summarize_request)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "(structured input)".to_string());

        let mut prompt = prompt;
        prompt.user_request = request.clone();
        prompt.user_request_source = request_source.clone();

        let config = EffectiveConfig {
            runtime: runtime_config,
            runtime_descriptor,
            provider,
            model,
            file_model,
            loop_model,
            limits,
            run_logs,
            result_format,
            json: json_out,
            json_schema,
            disable_capabilities: overrides.disable_capabilities.clone(),
            web_search: overrides.web_search,
            tools,
            config_files: merged.files.clone(),
            sources,
        };
        let input_record = InputRecord {
            request: request.clone(),
            request_source,
            attachments: attachment_records,
            stdin_role,
            stdin_chars: input.stdin.as_ref().map(|s| s.chars().count()),
            structured_messages: input.structured.as_ref().map(|m| m.len()),
        };
        let tools = config.tools.clone();
        Ok(PreparedTask {
            workdir,
            store,
            config,
            merged,
            prompt,
            input: input_record,
            summary,
            initial_messages,
            file_stage,
            main_user_parts,
            tools,
            manager,
        })
    }
}

// =========================================================================
// 宿主装配的 Run（Agent Session SDK §8.7 X2）
// =========================================================================

/// A run assembled by a host: the host supplies an `.llm_context` (JSON
/// form, same schema and strict keys) and its own system text; xllm supplies
/// the effective config, tool set, capability / runtime-protocol text and the
/// run record layout. The resulting run directory can later be continued by
/// `xllm --resume` without understanding the host (it never re-assembles).
pub struct HostedTask {
    pub workdir: PathBuf,
    pub config: EffectiveConfig,
    pub prompt: PromptPlan,
    pub manager: XllmToolManager,
}

impl std::fmt::Debug for HostedTask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostedTask")
            .field("workdir", &self.workdir)
            .field("model", &self.config.model)
            .field("loop_model", &self.config.loop_model)
            .finish()
    }
}

/// The loops a hosted run can drive with the sections its host allows.
fn check_hosted_loop(
    origin: &str,
    sections: HostPromptSections,
    loop_model: LoopModel,
    json: bool,
) -> Result<(), XllmError> {
    if !sections.runtime_protocol && loop_model != LoopModel::FunctionCall {
        return Err(XllmError::Capability(format!(
            "{origin}: the runtime protocol defines the reply shape of the behavior loop; only a function call loop can run without it"
        )));
    }
    if json && loop_model != LoopModel::FunctionCall {
        return Err(XllmError::Capability(format!(
            "{origin}: a JSON reply (json / json_schema) needs loop_model function_call; a behavior loop reply is its XML step"
        )));
    }
    Ok(())
}

/// The system prompt of a hosted run (`PromptPlan` pieces).
struct HostedSystem {
    /// The host's system text, rendered.
    custom_system: String,
    runtime_protocol: String,
    system_prompt: String,
    template_vars: BTreeMap<String, String>,
}

/// The host's system text (rendered with `env`, which a hosted run gives no
/// `current_time` / `timezone`) followed by the sections the host allows.
#[allow(clippy::too_many_arguments)]
fn assemble_hosted_system(
    host_system: &str,
    origin: &str,
    env: &TemplateEnv,
    sections: HostPromptSections,
    flavor: &HostProtocolFlavor,
    loop_model: LoopModel,
    tools: &EffectiveTools,
    json: bool,
) -> Result<HostedSystem, XllmError> {
    let runtime_protocol = build_runtime_protocol_for(flavor, loop_model, tools, json);
    let rendered_host_system = env.render(host_system, &format!("host:{origin}"))?;
    let mut appended = Vec::new();
    if sections.capabilities {
        appended.push(format!(
            "## capabilities\n{}",
            build_rules_system_text(loop_model, tools).trim_end()
        ));
    }
    if sections.cmd_manual {
        if let Some(manual) = build_cmd_manual_system_text(tools) {
            appended.push(format!("## cmd_manual\n{}", manual.trim_end()));
        }
    }
    if sections.runtime_protocol {
        appended.push(format!("## runtime_protocol\n{}", runtime_protocol.trim_end()));
    }
    let mut system = rendered_host_system.trim_end().to_string();
    for section in appended {
        if !system.is_empty() {
            system.push_str("\n\n");
        }
        system.push_str(&section);
    }
    if !system.is_empty() {
        system.push('\n');
    }
    Ok(HostedSystem {
        custom_system: rendered_host_system,
        runtime_protocol,
        system_prompt: system,
        template_vars: env.used_vars(),
    })
}

impl XllmTask {
    /// Prepare a host-assembled run. `llm_context` is the JSON form of an
    /// `.llm_context` file (`origin` names it in diagnostics); `host_system`
    /// is the host's system text, followed by xllm's capability and
    /// runtime-protocol sections.
    pub async fn prepare_hosted(
        workdir: &Path,
        llm_context: &Value,
        origin: &str,
        host_system: &str,
        deps: &XllmDeps,
    ) -> Result<HostedTask, XllmError> {
        let workdir = workdir.canonicalize().map_err(|e| {
            XllmError::Input(format!(
                "working directory {} is not accessible: {e}",
                workdir.display()
            ))
        })?;
        let raw = if llm_context.is_null() {
            "{}".to_string()
        } else {
            serde_json::to_string(llm_context)
                .map_err(|e| XllmError::Input(format!("{origin}: {e}")))?
        };
        let origin_path = PathBuf::from(origin);
        let file = parse_llm_context_file(&origin_path, &raw)?;
        let merged = merge_config_layers(&[ConfigLayer {
            path: origin_path.clone(),
            file,
        }])?;
        let mut sources = merged.sources.clone();
        let provider = merged.provider.clone();
        let model = match &merged.model {
            Some(m) => m.clone(),
            None => match provider.effective_kind() {
                ProviderKind::Buckyos => {
                    sources.insert("model".into(), "default".into());
                    "llm.chat".to_string()
                }
                ProviderKind::Openai => {
                    return Err(XllmError::Capability(format!(
                        "{origin}: openai provider requires a model"
                    )))
                }
            },
        };
        let loop_model = merged.loop_model.unwrap_or(LoopModel::FunctionCall);
        let sections = deps.host_prompt_sections;
        let json = merged.json == Some(true) || merged.json_schema.is_some();
        check_hosted_loop(origin, sections, loop_model, json)?;
        let limits = RunLimits {
            max_tokens: merged.max_tokens,
            max_tool_iterations: merged
                .max_tool_iterations
                .unwrap_or(DEFAULT_MAX_TOOL_ITERATIONS),
            timeout_secs: merged.timeout.unwrap_or(DEFAULT_TIMEOUT_SECS),
            llm_timeout_secs: merged.llm_timeout.unwrap_or(DEFAULT_LLM_TIMEOUT_SECS),
            context_window_tokens: merged.context_window,
            context_yield_ratio: merged.context_yield_ratio,
            max_consecutive_errors: merged.max_consecutive_errors,
        };
        let group = merged
            .prompt
            .select
            .as_ref()
            .and_then(|n| merged.prompt.groups.get(n))
            .cloned();
        let (tools_cfg, tool_sources) =
            compute_tools_config(&merged, group.as_ref(), None, group.is_some());
        let runtime_config = merged.runtime.clone();
        let mut open = RuntimeOpenCtx::new(&workdir, "pending", loop_model);
        open.sources = tool_sources;
        open.env = deps.runtime_env.clone();
        open.path_prefix = deps.runtime_path_prefix.clone();
        let (runtime, tools, manager) =
            crate::runtime::open_runtime(&runtime_config, &open, &tools_cfg, deps).await?;
        let runtime_config = runtime.config();
        let runtime_descriptor = runtime.descriptor().clone();
        let mut template_env = TemplateEnv::for_new_run(
            manager
                .runtime_info()
                .ok_or_else(|| XllmError::Capability("runtime info unavailable".into()))?,
        );
        template_env.runtime.remove("current_time");
        template_env.runtime.remove("timezone");
        let hosted = assemble_hosted_system(
            host_system,
            origin,
            &template_env,
            sections,
            &deps.host_protocol,
            loop_model,
            &tools,
            json,
        )?;
        let prompt = PromptPlan {
            mode: PromptMode::Custom,
            group: None,
            loop_model,
            sections: Vec::new(),
            custom_system: Some(hosted.custom_system),
            custom_system_source: Some(format!("host:{origin}")),
            runtime_protocol: hosted.runtime_protocol,
            protocol_version: RUNTIME_PROTOCOL_VERSION.into(),
            system_prompt: hosted.system_prompt,
            user_request: None,
            user_request_source: "structured".into(),
            template_vars: hosted.template_vars,
            runtime_vars: manager
                .runtime_info()
                .ok_or_else(|| XllmError::Capability("runtime info unavailable".into()))?
                .template_values(),
        };
        let config = EffectiveConfig {
            runtime: runtime_config,
            runtime_descriptor,
            provider,
            model,
            file_model: merged.file_model.clone(),
            loop_model,
            limits,
            run_logs: merged.run_logs.unwrap_or(RunLogLevel::Warn),
            result_format: merged.result_format.clone().unwrap_or(ResultFormat::Raw),
            json,
            json_schema: merged.json_schema.clone(),
            disable_capabilities: Vec::new(),
            web_search: false,
            tools,
            config_files: vec![origin.to_string()],
            sources,
        };
        if let Some(warning) = unused_context_yield_ratio(&config) {
            log::warn!("{warning}");
        }
        Ok(HostedTask {
            workdir,
            config,
            prompt,
            manager,
        })
    }
}

impl HostedTask {
    /// Create the provider client for this run (with the per-request timeout).
    pub async fn create_llm(&self, deps: &XllmDeps) -> Result<Arc<dyn LlmClient>, XllmError> {
        let inner = deps.llm_factory.create(&self.config.provider).await?;
        Ok(Arc::new(TimeoutLlmClient::new(
            inner,
            Duration::from_secs(self.config.limits.llm_timeout_secs.max(1)),
        )))
    }

    /// Initial run record (status `running`, no snapshot yet).
    pub fn new_record(
        &self,
        run_id: &str,
        runs_dir: Option<&Path>,
        summary: &str,
        host: HostRunInfo,
    ) -> RunRecord {
        let now = now_ms();
        RunRecord {
            version: RUN_RECORD_VERSION,
            run_id: run_id.to_string(),
            status: RunStatus::Running,
            workdir: self.workdir.display().to_string(),
            runs_dir: runs_dir.map(|p| p.display().to_string()),
            created_at_ms: now,
            updated_at_ms: now,
            summary: summarize_request(summary),
            input: InputRecord {
                request: None,
                request_source: "structured".into(),
                ..Default::default()
            },
            config: self.config.clone(),
            prompt: self.prompt.clone(),
            file_model_stage: None,
            pending_input: None,
            latest_snapshot_idx: None,
            last_error: None,
            result: None,
            artifacts: Vec::new(),
            usage: UsageRecord::default(),
            limit_reason: None,
            interrupt_reason: None,
            compactions: 0,
            pid: std::process::id(),
            host: Some(host),
            host_commit_pending: None,
            handover: None,
            hints_once: Vec::new(),
        }
    }

    /// Waist request with xllm's tool / budget policy for this config.
    pub fn build_request(
        &self,
        owner: Value,
        trace: &str,
        objective: &str,
        behavior_name: &str,
        input: Vec<AiMessage>,
    ) -> LLMContextRequest {
        hosted_request(&self.config, owner, trace, objective, behavior_name, input)
    }
}

struct HostedReportUnavailable {
    spec: ToolSpec,
}

#[async_trait]
impl AgentTool for HostedReportUnavailable {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn calling(&self) -> crate::CallingConventions {
        crate::CallingConventions::ALL
    }

    async fn call(
        &self,
        _: &SessionRuntimeContext,
        _: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        Err(AgentToolError::ExecFailed(
            "report requires the Session host executor; resume this Session with its host to submit a report".into(),
        ))
    }
}

fn restore_host_report_tool(record: &RunRecord, deps: &XllmDeps) -> XllmDeps {
    let mut restored = deps.clone();
    if !deps.host_tools.contains_key("report")
        && record
            .host
            .as_ref()
            .is_some_and(|host| host.assembled_by == "libopendan")
    {
        if let Some(tool) = record
            .config
            .tools
            .native
            .iter()
            .chain(record.config.tools.actions.iter())
            .find(|tool| tool.name == "report" && tool.source == "name:report")
        {
            restored.host_tools.insert(
                "report".into(),
                Arc::new(HostedReportUnavailable {
                    spec: ToolSpec {
                        name: tool.name.clone(),
                        description: tool.description.clone(),
                        args_schema: tool.args_schema.clone(),
                        output_schema: json!({"type":"object"}),
                        usage: None,
                    },
                }),
            );
        }
    }
    restored
}

/// Rebuild the tool set of a saved run from its recorded sources and policy
/// (what `XllmRun::resume` does), bound to the run id. The model is shown
/// the specs saved in the record; a saved tool the rebuilt set cannot
/// dispatch makes the run not resumable.
pub async fn rebuild_toolset(
    record: &RunRecord,
    deps: &XllmDeps,
) -> Result<XllmToolManager, XllmError> {
    let workdir = PathBuf::from(&record.workdir);
    let tools_cfg = ToolsConfig {
        enabled: Some(record.config.tools.enabled),
        filesystem_policy: Some(record.config.tools.filesystem_policy),
        tools2actions: Some(record.config.tools.tools2actions),
        tools: Some(record.config.tools.tool_sources.clone()),
        actions: Some(record.config.tools.action_sources.clone()),
        bash_tools: Some(record.config.tools.bash_tools.clone()),
        shell: Some(ShellToolConfig {
            timeout_ms: Some(record.config.tools.shell.timeout_ms),
            max_timeout_ms: Some(record.config.tools.shell.max_timeout_ms),
        }),
    };
    let mut open = RuntimeOpenCtx::new(&workdir, &record.run_id, record.config.loop_model);
    open.sources = record.config.tools.sources.clone();
    open.env = deps.runtime_env.clone();
    open.path_prefix = deps.runtime_path_prefix.clone();
    restore_host_environment(record, &mut open)?;
    let restored_deps = restore_host_report_tool(record, deps);
    let (runtime, _eff, mut manager) =
        crate::runtime::open_runtime(&record.config.runtime, &open, &tools_cfg, &restored_deps)
            .await?;
    if runtime.descriptor() != &record.config.runtime_descriptor {
        return Err(XllmError::RuntimeMismatch(
            "saved runtime target or workdir changed".into(),
        ));
    }
    let saved = &record.config.tools;
    manager
        .advertise_saved(saved.native.iter().chain(saved.actions.iter()))
        .map_err(|tool| XllmError::NotResumable {
            run_id: record.run_id.clone(),
            reason: format!(
                "saved tool `{}` ({}) is not available on this executor",
                tool.name, tool.source
            ),
        })?;
    manager.bind_run_dir(
        &record.run_id,
        record
            .runs_dir
            .as_ref()
            .map(|d| PathBuf::from(d).join(&record.run_id)),
    );
    Ok(manager)
}

fn restore_host_environment(
    record: &RunRecord,
    open: &mut RuntimeOpenCtx,
) -> Result<(), XllmError> {
    let Some(host) = record
        .host
        .as_ref()
        .filter(|h| h.assembled_by == "libopendan")
    else {
        return Ok(());
    };
    let blocked = |reason: String| XllmError::RecoveryBlocked(reason);
    let check = &host.env_check;
    let descriptor: RuntimeDescriptor = serde_json::from_value(check["runtime"].clone())
        .map_err(|e| blocked(format!("saved Session runtime check is invalid: {e}")))?;
    if descriptor != record.config.runtime_descriptor {
        return Err(blocked(
            "Session runtime check differs from saved target".into(),
        ));
    }
    let saved_env: std::collections::BTreeMap<String, String> =
        serde_json::from_value(check["env"].clone()).map_err(|e| blocked(e.to_string()))?;
    for (key, value) in saved_env {
        if open.env.get(&key).is_some_and(|v| v != &value) {
            return Err(blocked(format!("Session environment {key} changed")));
        }
        open.env.insert(key, value);
    }
    let refs: Vec<String> =
        serde_json::from_value(check["env_refs"].clone()).map_err(|e| blocked(e.to_string()))?;
    for key in refs {
        if !open.env.contains_key(&key) {
            let value = std::env::var(&key).map_err(|_| {
                blocked(format!(
                    "Session credential environment {key} is unavailable"
                ))
            })?;
            open.env.insert(key, value);
        }
    }
    let paths: Vec<PathBuf> =
        serde_json::from_value(check["path_prefix"].clone()).map_err(|e| blocked(e.to_string()))?;
    if !open.path_prefix.is_empty() && open.path_prefix != paths {
        return Err(blocked("Session tool paths changed".into()));
    }
    for path in &paths {
        if !path.is_absolute() || !path.is_dir() {
            return Err(blocked(format!(
                "Session tool directory {} is unavailable",
                path.display()
            )));
        }
    }
    let bin: PathBuf =
        serde_json::from_value(check["bin_dir"].clone()).map_err(|e| blocked(e.to_string()))?;
    // A node runtime has no PATH layers here (its commands are on the node's
    // own PATH); its overlay is still checked below.
    if !paths.is_empty() && paths.first() != Some(&bin) {
        return Err(blocked("Session bin path check differs from PATH".into()));
    }
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(bin.join(".manifest.json"))
            .map_err(|e| blocked(format!("Session bin manifest unavailable: {e}")))?,
    )
    .map_err(|e| blocked(e.to_string()))?;
    if manifest["entries"] != check["bin_manifest"]["entries"]
        || manifest["programs"] != check["bin_manifest"]["programs"]
        || manifest["tool_plan"] != check["bin_manifest"]["tool_plan"]
    {
        return Err(blocked("Session bin manifest changed".into()));
    }
    let entry_path = |name: &str| {
        if name.contains(['/', '\\']) || name == "." || name == ".." {
            return Err(blocked("invalid Session bin entry".into()));
        }
        Ok(bin.join(name))
    };
    if let Some(programs) = manifest["programs"].as_object() {
        for (name, recorded) in programs {
            let found = session_program_stamp(&entry_path(name)?)
                .map_err(|e| blocked(format!("Session helper {name} unavailable: {e}")))?;
            if recorded.as_str() != Some(found.as_str()) {
                return Err(blocked(format!("Session helper {name} changed")));
            }
        }
    }
    let entries = manifest["entries"]
        .as_object()
        .ok_or_else(|| blocked("Session bin manifest entries missing".into()))?;
    for (name, digest) in entries {
        let path = entry_path(name)?;
        let content = std::fs::read(&path)
            .map_err(|e| blocked(format!("Session helper {name} unavailable: {e}")))?;
        if digest.as_str() != Some(sha256_hex(&content).as_str()) {
            return Err(blocked(format!("Session helper {name} changed")));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if std::fs::metadata(&path)
                .map_err(|e| blocked(e.to_string()))?
                .permissions()
                .mode()
                & 0o111
                == 0
            {
                return Err(blocked(format!("Session helper {name} is not executable")));
            }
        }
    }
    open.path_prefix = paths;
    Ok(())
}

/// Provider client of a saved run (credentials re-resolved from references).
pub async fn create_run_llm(
    record: &RunRecord,
    deps: &XllmDeps,
) -> Result<Arc<dyn LlmClient>, XllmError> {
    let inner = deps.llm_factory.create(&record.config.provider).await?;
    Ok(Arc::new(TimeoutLlmClient::new(
        inner,
        Duration::from_secs(record.config.limits.llm_timeout_secs.max(1)),
    )))
}

/// `ModelPolicy.provider_options` of a run: `{"web_search": true}` asks
/// [`AiccLlmClient`] for the model's own web search.
fn web_search_options(cfg: &EffectiveConfig) -> Option<Value> {
    cfg.web_search.then(|| json!({ features::WEB_SEARCH: true }))
}

/// Waist request for an effective config (same policy as xllm's own runs).
pub fn hosted_request(
    cfg: &EffectiveConfig,
    owner: Value,
    trace: &str,
    objective: &str,
    behavior_name: &str,
    input: Vec<AiMessage>,
) -> LLMContextRequest {
    let native_names: Vec<String> = cfg.tools.native.iter().map(|t| t.name.clone()).collect();
    let action_names: Vec<String> = cfg.tools.actions.iter().map(|t| t.name.clone()).collect();
    let tool_policy = ToolPolicy {
        mode: if native_names.is_empty() {
            ToolMode::None
        } else {
            ToolMode::Whitelist
        },
        whitelist: native_names,
        action_mode: if action_names.is_empty() {
            ToolMode::None
        } else {
            ToolMode::Whitelist
        },
        action_whitelist: action_names,
        max_tool_iterations: if cfg.tools.enabled {
            cfg.limits.max_tool_iterations
        } else {
            0
        },
        max_calls_per_round: 16,
        disable_capabilities: cfg.disable_capabilities.clone(),
        finish_grace_ms: 30_000,
        // Wrap-up tools are the host's (libopendan: `report` / `ask_user`).
        wrap_up_tools: Vec::new(),
        wrap_up_rounds: DEFAULT_WRAP_UP_ROUNDS,
    };
    LLMContextRequest {
        owner,
        trace: Some(trace.to_string()),
        objective: objective.to_string(),
        behavior_name: if cfg.loop_model == LoopModel::Behavior {
            if behavior_name.is_empty() {
                "xllm".to_string()
            } else {
                behavior_name.to_string()
            }
        } else {
            String::new()
        },
        input,
        model_policy: ModelPolicy {
            preferred: cfg.model.clone(),
            fallbacks: Vec::new(),
            temperature: None,
            max_completion_tokens: cfg.limits.max_tokens,
            provider_options: web_search_options(cfg),
        },
        tool_policy,
        // A JSON reply of a hosted run is a contract: one repair, then the
        // host gets the raw reply (`ContextOutput::Invalid`).
        output: if cfg.json {
            OutputSpec::Json {
                schema: cfg.json_schema.clone(),
                strict: true,
                max_repairs: Some(1),
            }
        } else {
            OutputSpec::Text
        },
        budget: BudgetSpec {
            max_total_tokens: None,
            max_completion_tokens: cfg.limits.max_tokens,
            max_wallclock_ms: Some(cfg.limits.timeout_secs * 1000),
            max_cost_units: None,
            on_exhausted: llm_context::request::BudgetAction::Fail,
            context_yield_threshold: context_yield_threshold(&cfg.limits),
            context_window_tokens: cfg.limits.context_window_tokens,
        },
        error_policy: ErrorPolicy {
            max_consecutive_errors: cfg.limits.max_consecutive_errors.unwrap_or(DEFAULT_MAX_CONSECUTIVE_ERRORS),
        },
        forbid_next_behavior: false,
    }
}

/// Step renderer of a run: hosted runs render without wall-clock timestamps
/// (their history is a stable prefix), whoever executes them.
fn step_renderer(hosted: bool) -> XmlStepRenderer {
    if hosted {
        XmlStepRenderer::new().without_timestamps()
    } else {
        XmlStepRenderer::new()
    }
}

/// Waist deps for a hosted run: behavior runs use xllm's action parser and
/// step renderer (without wall-clock timestamps, so the rendered history is
/// byte-stable for a prefix cache) — xllm can continue the run unchanged.
pub fn hosted_waist_deps(
    cfg: &EffectiveConfig,
    llm: Arc<dyn LlmClient>,
    tools: Arc<dyn ToolManager>,
) -> LLMContextDeps {
    let mut d = LLMContextDeps::new(llm, tools);
    if cfg.loop_model == LoopModel::Behavior {
        d = d
            .with_result_parser(Arc::new(XllmActionParser::new(&cfg.tools.actions)))
            .with_step_renderer(Arc::new(step_renderer(true)));
    }
    d
}

// =========================================================================
// 执行（F05 / F08 / F09）
// =========================================================================

/// 一次 `execute()` 的结果。Run 记录里保存了完整状态。
#[derive(Debug, Clone)]
pub enum RunOutcome {
    Completed(RunRecord),
    Paused(RunRecord),
    Interrupted(RunRecord),
    Failed(RunRecord),
    LimitReached(RunRecord),
}

impl RunOutcome {
    pub fn record(&self) -> &RunRecord {
        match self {
            RunOutcome::Completed(r)
            | RunOutcome::Paused(r)
            | RunOutcome::Interrupted(r)
            | RunOutcome::Failed(r)
            | RunOutcome::LimitReached(r) => r,
        }
    }

    pub fn status(&self) -> RunStatus {
        self.record().status
    }

    fn from_record(r: RunRecord) -> Self {
        match r.status {
            RunStatus::Completed => RunOutcome::Completed(r),
            RunStatus::Paused => RunOutcome::Paused(r),
            RunStatus::Interrupted | RunStatus::Running => RunOutcome::Interrupted(r),
            RunStatus::Failed => RunOutcome::Failed(r),
            RunStatus::LimitReached => RunOutcome::LimitReached(r),
        }
    }
}

/// `last_error.kind` / message of a run whose context does not fit after
/// the compactions it may make: the run fails.
const CONTEXT_CAPACITY_EXHAUSTED: (&str, &str) = (
    "context_capacity",
    "the task context still exceeds the model capacity after repeated compaction",
);

/// What `XllmRun::execute` does with a waist outcome ([`run_step`]).
#[derive(Debug)]
enum RunStep {
    /// The reply is the result.
    Complete { raw: String, usage: AiUsage },
    /// A hosted behavior step submitted its final report; the host commits it.
    HostReport { usage: AiUsage },
    /// A hosted run hands over to another behavior.
    Handover { target: String, usage: AiUsage },
    /// The model yielded, or tasks of this run are still running.
    Wait {
        kind: &'static str,
        message: String,
        condition: String,
        usage: AiUsage,
    },
    LimitReached { reason: String, usage: AiUsage },
    /// `keep_context`: the error left the context valid (a runtime failure).
    Error {
        error: RunErrorRecord,
        keep_context: bool,
        usage: AiUsage,
    },
    Interrupted { reason: String, usage: AiUsage },
    /// The context does not fit: compact it and continue.
    Compact {
        snapshot: LLMContextSnapshot,
        accumulated: Vec<AiMessage>,
        usage: AiUsage,
    },
}

impl RunStep {
    /// The status the run records (still `running` while compacting).
    fn status(&self) -> RunStatus {
        match self {
            RunStep::Complete { .. } => RunStatus::Completed,
            RunStep::HostReport { .. } | RunStep::Handover { .. } | RunStep::Wait { .. } => {
                RunStatus::Paused
            }
            RunStep::LimitReached { .. } => RunStatus::LimitReached,
            RunStep::Error { error, .. } => {
                if error.recoverable {
                    RunStatus::Paused
                } else {
                    RunStatus::Failed
                }
            }
            RunStep::Interrupted { .. } => RunStatus::Interrupted,
            RunStep::Compact { .. } => RunStatus::Running,
        }
    }
}

/// How a run ends a command on a waist outcome. `hosted`: the run has a
/// host (`RunRecord.host`); `running_tasks`: tasks of this run still running
/// when a function call reply ended it.
fn run_step(
    outcome: LLMContextOutcome,
    hosted: bool,
    running_tasks: &[String],
    limits: &RunLimits,
    provider: &ProviderConfig,
) -> RunStep {
    match outcome {
        LLMContextOutcome::Done {
            output,
            usage,
            response,
            behavior_result,
            ..
        } => {
            if hosted && behavior_result.as_ref().is_some_and(|result| result.report_end) {
                return RunStep::HostReport { usage };
            }
            // A hosted run that hands over to another behavior is not
            // finished: it yields at the hand-over point and its host
            // session commits the transfer.
            let target = behavior_result
                .as_ref()
                .and_then(|b| b.next_behavior.clone())
                .filter(|b| is_handover_target(b));
            if let (Some(target), true) = (target, hosted) {
                return RunStep::Handover { target, usage };
            }
            // The loop never waits (freeze TODO F17/F18): a behavior step
            // that yields, or a reply while tasks of this run are still
            // running, pauses the run; `resume` (with a message, when there
            // is something to say) continues the same snapshot.
            let yielded = behavior_result
                .as_ref()
                .is_some_and(|b| !b.report_end && b.next_behavior.is_none());
            if yielded {
                return RunStep::Wait {
                    kind: "yield",
                    message: behavior_result
                        .as_ref()
                        .and_then(|b| b.self_report.clone())
                        .unwrap_or_else(|| response.message.text_content()),
                    condition:
                        "the model stopped to wait for new input; resume with a message to continue"
                            .to_string(),
                    usage,
                };
            }
            if !running_tasks.is_empty() {
                return RunStep::Wait {
                    kind: "tasks_running",
                    message: response.message.text_content(),
                    condition: format!(
                        "tasks {} are still running; resume once they ended (optionally with a message)",
                        running_tasks.join(", ")
                    ),
                    usage,
                };
            }
            let raw = match &output {
                ContextOutput::Json { content } => {
                    let text = response.message.text_content();
                    if text.trim().is_empty() {
                        content.to_string()
                    } else {
                        text
                    }
                }
                ContextOutput::Text { .. } | ContextOutput::Invalid { .. } => {
                    response.message.text_content()
                }
            };
            RunStep::Complete { raw, usage }
        }
        LLMContextOutcome::BudgetExhausted { which, usage, .. } => RunStep::LimitReached {
            reason: match which {
                BudgetKind::ToolIterations => format!(
                    "tool iteration limit ({}) reached",
                    limits.max_tool_iterations
                ),
                BudgetKind::Wallclock => format!(
                    "total execution time limit ({}s) reached",
                    limits.timeout_secs
                ),
                BudgetKind::Tokens => "token budget exhausted".to_string(),
                BudgetKind::CostUnits => "cost budget exhausted".to_string(),
            },
            usage,
        },
        LLMContextOutcome::Error { error, usage, .. } => RunStep::Error {
            keep_context: error.source() == ErrorSource::Runtime,
            error: XllmRun::classify_error(&error, provider),
            usage,
        },
        LLMContextOutcome::Interrupted { reason, usage, .. }
        | LLMContextOutcome::Settled { reason, usage, .. } => {
            RunStep::Interrupted { reason, usage }
        }
        LLMContextOutcome::ContextLimitReached {
            accumulated,
            snapshot,
            usage,
            ..
        } => RunStep::Compact {
            snapshot,
            accumulated,
            usage,
        },
    }
}

/// resume 时允许显式调整的执行限制（只对非终态任务生效）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResumeLimits {
    pub max_tokens: Option<u32>,
    pub max_tool_iterations: Option<u32>,
    pub timeout_secs: Option<u64>,
    pub llm_timeout_secs: Option<u64>,
}

impl ResumeLimits {
    pub fn is_empty(&self) -> bool {
        *self == ResumeLimits::default()
    }
}

/// `resume` 的两种结果：终态只展示结果；非终态得到可执行的 Run。
pub enum ResumeStart {
    Terminal(RunRecord),
    Run(Box<XllmRun>),
}

impl std::fmt::Debug for ResumeStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResumeStart::Terminal(r) => {
                write!(f, "ResumeStart::Terminal({}, {})", r.run_id, r.status)
            }
            ResumeStart::Run(r) => write!(f, "ResumeStart::Run({})", r.run_id),
        }
    }
}

impl std::fmt::Debug for XllmRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XllmRun")
            .field("run_id", &self.run_id)
            .field("store", &self.store)
            .field("status", &self.record().status)
            .finish()
    }
}

/// 外部中断句柄（Ctrl-C）。
#[derive(Clone)]
pub struct XllmInterrupter {
    requested: Arc<Mutex<Option<String>>>,
    handle: Arc<Mutex<Option<LLMContextInterruptHandle>>>,
}

impl XllmInterrupter {
    /// Ctrl-C semantics: the inference is dropped, a running tool is
    /// cancelled or abandoned (`LLMContextInterruptHandle::interrupt`).
    pub fn interrupt(&self, reason: impl Into<String>) {
        let reason = reason.into();
        *self.requested.lock().expect("lock") = Some(reason.clone());
        if let Some(h) = self.handle.lock().expect("lock").as_ref() {
            h.interrupt(reason);
        }
    }

    /// Graceful finish (`LLMContextInterruptHandle::finish`): nothing new
    /// starts, the run settles with every call paired.
    pub fn finish(&self, reason: impl Into<String>) {
        let reason = reason.into();
        *self.requested.lock().expect("lock") = Some(reason.clone());
        if let Some(h) = self.handle.lock().expect("lock").as_ref() {
            h.finish(reason);
        }
    }

    fn requested(&self) -> Option<String> {
        self.requested.lock().expect("lock").clone()
    }
}

struct SnapshotHook {
    store: RunStore,
    record: Arc<Mutex<RunRecord>>,
}

impl SnapshotHook {
    fn commit(&self, snapshot: &LLMContextSnapshot) -> Result<u32, XllmError> {
        let run_id = self.record.lock().expect("record lock").run_id.clone();
        let idx = self.store.put_snapshot(&run_id, snapshot)?;
        let mut rec = self.record.lock().expect("record lock");
        rec.latest_snapshot_idx = Some(idx);
        rec.updated_at_ms = now_ms();
        self.store.write_record(&rec)?;
        Ok(idx)
    }
}

/// The run's checkpoints: the outer snapshot before every tool call (the
/// single source of truth for what was dispatched) and before every
/// inference at a boundary.
#[async_trait]
impl CheckpointHook for SnapshotHook {
    async fn before_tool_call(&self, snapshot: &LLMContextSnapshot) -> Result<(), String> {
        self.commit(snapshot).map(|_| ()).map_err(|e| e.to_string())
    }

    async fn before_inference(
        &self,
        snapshot: &LLMContextSnapshot,
    ) -> Result<Option<Injection>, String> {
        self.commit(snapshot).map(|_| None).map_err(|e| e.to_string())
    }
}

/// 一次 Run 的执行句柄。
pub struct XllmRun {
    run_id: String,
    store: RunStore,
    record: Arc<Mutex<RunRecord>>,
    deps: XllmDeps,
    waist_deps: LLMContextDeps,
    llm: Arc<TimeoutLlmClient>,
    manager: Arc<XllmToolManager>,
    ctx: Option<LLMContext>,
    /// A snapshot taken over at a context-limit suspension: compacted before
    /// the run continues.
    limit_snapshot: Option<LLMContextSnapshot>,
    interrupter: XllmInterrupter,
    file_stage: Option<FileStagePlan>,
    initial_messages: Vec<AiMessage>,
    main_user_parts: Vec<AiContent>,
    _run_lock: Option<FileLock>,
    _workdir_lock: Option<FileLock>,
}

impl XllmRun {
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn store(&self) -> &RunStore {
        &self.store
    }

    pub fn record(&self) -> RunRecord {
        self.record.lock().expect("record lock").clone()
    }

    pub fn interrupter(&self) -> XllmInterrupter {
        self.interrupter.clone()
    }

    fn update<F: FnOnce(&mut RunRecord)>(&self, f: F) -> Result<(), XllmError> {
        let mut rec = self.record.lock().expect("record lock");
        f(&mut rec);
        rec.updated_at_ms = now_ms();
        // The manager only knows this segment's writes; earlier segments'
        // stay in the record.
        for a in self.manager.artifacts() {
            if !rec.artifacts.contains(&a) {
                rec.artifacts.push(a);
            }
        }
        rec.hints_once = self
            .manager
            .hint_ledger()
            .keys(crate::hints::HINT_NS_ONCE);
        self.store.write_record(&rec)
    }

    fn emit(&self, event: RunEvent) {
        self.deps.observer.on_event(&self.run_id, event);
    }

    async fn acquire_locks(
        store: &RunStore,
        run_id: &str,
        workdir: &Path,
        tools_enabled: bool,
        deps: &XllmDeps,
    ) -> Result<(Option<FileLock>, Option<FileLock>), XllmError> {
        let run_lock = match store.run_dir(run_id) {
            Some(dir) => match FileLock::try_acquire(&dir.join(".lock"))? {
                Some(l) => Some(l),
                None => {
                    return Err(XllmError::RunBusy {
                        run_id: run_id.to_string(),
                    })
                }
            },
            None => None,
        };
        let workdir_lock = if tools_enabled && !deps.skip_workdir_lock {
            let path = workdir_lock_path(&deps.effective_lock_dir(), workdir);
            match FileLock::try_acquire(&path)? {
                Some(l) => {
                    let _ = std::fs::write(&l.path, format!("{run_id}\n"));
                    Some(l)
                }
                None => {
                    return Err(XllmError::WorkdirBusy {
                        workdir: workdir.display().to_string(),
                        run_id: read_lock_owner(&path).unwrap_or_else(|| "unknown".into()),
                    })
                }
            }
        } else {
            None
        };
        Ok((run_lock, workdir_lock))
    }

    fn build_waist_deps(
        store: &RunStore,
        record: &Arc<Mutex<RunRecord>>,
        run_id: &str,
        llm: Arc<TimeoutLlmClient>,
        manager: Arc<XllmToolManager>,
        loop_model: LoopModel,
        tools: &EffectiveTools,
        deps: &XllmDeps,
    ) -> LLMContextDeps {
        let hook: Arc<dyn CheckpointHook> = Arc::new(SnapshotHook {
            store: store.clone(),
            record: record.clone(),
        });
        let worklog: Arc<dyn WorklogSink> = Arc::new(ObserverWorklog {
            run_id: run_id.to_string(),
            observer: deps.observer.clone(),
            llm_started_at: Mutex::new(None),
            tool_commands: Mutex::new(HashMap::new()),
        });
        let tools_dyn: Arc<dyn ToolManager> = manager;
        let llm_dyn: Arc<dyn LlmClient> = llm;
        // A hosted run keeps the renderer its host assembled it with: the
        // rendered history stays byte-identical across executors.
        let hosted = record.lock().map(|r| r.host.is_some()).unwrap_or(false);
        let mut d = LLMContextDeps::new(llm_dyn, tools_dyn)
            .with_worklog(worklog)
            .with_checkpoint_hook(hook);
        if loop_model == LoopModel::Behavior {
            d = d
                .with_result_parser(Arc::new(XllmActionParser::new(&tools.actions)))
                .with_step_renderer(Arc::new(step_renderer(hosted)));
        }
        d
    }

    /// 建立 Run：分配编号、加锁、创建 Provider 客户端、在首次模型请求前保存记录。
    pub async fn start(prepared: PreparedTask, deps: XllmDeps) -> Result<XllmRun, XllmError> {
        let PreparedTask {
            workdir,
            store,
            config,
            merged: _,
            prompt,
            input,
            summary,
            initial_messages,
            file_stage,
            main_user_parts,
            tools,
            mut manager,
        } = prepared;
        store.ensure_writable()?;
        let run_id = store.create_run()?;
        manager.bind_run_dir(&run_id, store.run_dir(&run_id));
        let (run_lock, workdir_lock) = Self::acquire_locks(
            &store,
            &run_id,
            Path::new(&config.runtime_descriptor.workdir),
            tools.enabled && !config.runtime.is_remote(),
            &deps,
        )
        .await?;
        let inner = deps.llm_factory.create(&config.provider).await?;
        let llm = Arc::new(TimeoutLlmClient::new(
            inner,
            Duration::from_secs(config.limits.llm_timeout_secs.max(1)),
        ));
        let now = now_ms();
        let record = RunRecord {
            version: RUN_RECORD_VERSION,
            run_id: run_id.clone(),
            status: RunStatus::Running,
            workdir: workdir.display().to_string(),
            runs_dir: store.runs_dir().map(|p| p.display().to_string()),
            created_at_ms: now,
            updated_at_ms: now,
            summary,
            input,
            config: config.clone(),
            prompt,
            file_model_stage: None,
            pending_input: Some(PendingInput {
                initial_messages: initial_messages.clone(),
                main_user_parts: main_user_parts.clone(),
                file_stage: file_stage.clone(),
            }),
            latest_snapshot_idx: None,
            last_error: None,
            result: None,
            artifacts: Vec::new(),
            usage: UsageRecord::default(),
            limit_reason: None,
            interrupt_reason: None,
            compactions: 0,
            pid: std::process::id(),
            host: None,
            host_commit_pending: None,
            handover: None,
            hints_once: Vec::new(),
        };
        store.write_record(&record)?;
        let record = Arc::new(Mutex::new(record));
        let manager = Arc::new(manager);
        let waist_deps = Self::build_waist_deps(
            &store,
            &record,
            &run_id,
            llm.clone(),
            manager.clone(),
            config.loop_model,
            &tools,
            &deps,
        );
        Ok(XllmRun {
            run_id,
            store,
            record,
            deps,
            waist_deps,
            llm,
            manager,
            ctx: None,
            limit_snapshot: None,
            interrupter: XllmInterrupter {
                requested: Arc::new(Mutex::new(None)),
                handle: Arc::new(Mutex::new(None)),
            },
            file_stage,
            initial_messages,
            main_user_parts,
            _run_lock: run_lock,
            _workdir_lock: workdir_lock,
        })
    }

    /// Give a resumed run a new input (the manual form of what a session
    /// injects): appended to the saved history at the boundary the run
    /// stopped at, committed before the run continues.
    pub fn inject_input(&mut self, text: &str) -> Result<(), XllmError> {
        let ctx = self.ctx.as_mut().ok_or_else(|| {
            XllmError::Input(
                "this run has not reached the model yet; it cannot take a message".into(),
            )
        })?;
        let placed = ctx.inject(Injection {
            messages: vec![AiMessage::text(AiRole::User, text.to_string())],
            host: None,
        });
        if placed == llm_context::deps::InjectionPosition::None {
            return Err(XllmError::Input(
                "the run stopped in the middle of a tool batch; resume it without a message first"
                    .into(),
            ));
        }
        let snapshot = ctx.snapshot();
        SnapshotHook {
            store: self.store.clone(),
            record: self.record.clone(),
        }
        .commit(&snapshot)?;
        Ok(())
    }

    /// 恢复：按编号或当前工作目录最近的未完成任务。终态只返回记录。
    pub async fn resume(
        store: &RunStore,
        run_id: Option<&str>,
        workdir_filter: Option<&Path>,
        limits: ResumeLimits,
        deps: XllmDeps,
    ) -> Result<ResumeStart, XllmError> {
        let record = match run_id {
            Some(id) => store.read_record(id)?,
            None => {
                let wd = workdir_filter.ok_or_else(|| {
                    XllmError::Input("resume without --run needs a working directory".into())
                })?;
                latest_run(store, Some(wd), true)?.ok_or_else(|| XllmError::NotResumable {
                    run_id: "(latest)".into(),
                    reason: format!(
                        "no unfinished run for working directory {} under {}",
                        wd.display(),
                        store
                            .runs_dir()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "(memory)".into())
                    ),
                })?
            }
        };
        if record.status.is_terminal() {
            if !limits.is_empty() {
                return Err(XllmError::RunTerminal {
                    run_id: record.run_id.clone(),
                    status: record.status,
                    hint:
                        "execution limits do not apply to a terminal run; start a new task instead"
                            .into(),
                });
            }
            return Ok(ResumeStart::Terminal(record));
        }
        if record.status == RunStatus::Running && store.is_run_live(&record.run_id) {
            return Err(XllmError::RunBusy {
                run_id: record.run_id.clone(),
            });
        }
        if record.version != RUN_RECORD_VERSION {
            return Err(XllmError::NotResumable {
                run_id: record.run_id.clone(),
                reason: format!(
                    "run record version {} is not supported by this executor (only {})",
                    record.version, RUN_RECORD_VERSION
                ),
            });
        }
        ensure_workspace_host_runner(&record)?;
        ensure_host_report_not_pending(&record)?;
        ensure_host_final_step_not_pending(&record, store)?;
        if let Some(seq) = record.host_commit_pending {
            return Err(XllmError::NotResumable {
                run_id: record.run_id.clone(),
                reason: format!(
                    "host input batch {seq} is not committed yet; drive the session with its host runner first"
                ),
            });
        }
        if let Some(h) = &record.handover {
            return Err(XllmError::NotResumable {
                run_id: record.run_id.clone(),
                reason: format!(
                    "the run handed over to behavior `{}`; its host session commits the transfer, drive the session with its host runner",
                    h.next_behavior
                ),
            });
        }
        if record.prompt.protocol_version != RUNTIME_PROTOCOL_VERSION {
            return Err(XllmError::NotResumable {
                run_id: record.run_id.clone(),
                reason: format!(
                    "saved runtime protocol `{}` is not supported by this executor (`{}`)",
                    record.prompt.protocol_version, RUNTIME_PROTOCOL_VERSION
                ),
            });
        }
        let workdir = PathBuf::from(&record.workdir);
        if !workdir.is_dir() {
            return Err(XllmError::NotResumable {
                run_id: record.run_id.clone(),
                reason: format!(
                    "original working directory {} no longer exists",
                    workdir.display()
                ),
            });
        }
        let run_id_s = record.run_id.clone();
        let (run_lock, workdir_lock) = Self::acquire_locks(
            store,
            &run_id_s,
            Path::new(&record.config.runtime_descriptor.workdir),
            record.config.tools.enabled && !record.config.runtime.is_remote(),
            &deps,
        )
        .await?;
        // Holding the run lock: re-read.
        let record = store.read_record(&run_id_s)?;
        ensure_workspace_host_runner(&record)?;
        ensure_host_report_not_pending(&record)?;
        ensure_host_final_step_not_pending(&record, store)?;
        if record.host_commit_pending.is_some() {
            return Err(XllmError::NotResumable {
                run_id: run_id_s.clone(),
                reason: "host input batch is not committed yet".into(),
            });
        }
        if let Some(h) = &record.handover {
            return Err(XllmError::NotResumable {
                run_id: run_id_s.clone(),
                reason: format!(
                    "the run handed over to behavior `{}`; its host session commits the transfer",
                    h.next_behavior
                ),
            });
        }
        let runtime = match &deps.runtime {
            Some(r) => r.clone(),
            None => crate::runtime::RuntimeRegistry::from_config_with(&record.config.runtime, &deps)?,
        };
        let mut runtime_deps = deps.clone();
        runtime_deps.runtime = Some(runtime.clone());
        let mut manager = rebuild_toolset(&record, &runtime_deps).await?;

        let mut record = record;
        if let Some(v) = limits.max_tokens {
            record.config.limits.max_tokens = Some(v);
        }
        if let Some(v) = limits.timeout_secs {
            record.config.limits.timeout_secs = v;
        }
        if let Some(v) = limits.llm_timeout_secs {
            record.config.limits.llm_timeout_secs = v;
        }
        let old_max_tool_iterations = record.config.limits.max_tool_iterations;
        if let Some(v) = limits.max_tool_iterations {
            record.config.limits.max_tool_iterations = v;
        }
        let inner = deps.llm_factory.create(&record.config.provider).await?;
        let llm = Arc::new(TimeoutLlmClient::new(
            inner,
            Duration::from_secs(record.config.limits.llm_timeout_secs.max(1)),
        ));
        let tools = record.config.tools.clone();
        let loop_model = record.config.loop_model;

        // 装回快照（若已进入主模型阶段）。The first call without a result
        // in it may have been started by the previous executor: the manager
        // answers it by call id instead of running it blindly again.
        let snapshot = match record.latest_snapshot_idx {
            Some(idx) => Some(store.get_snapshot(&run_id_s, idx)?),
            None => None,
        };
        if let Some(call) = snapshot
            .as_ref()
            .and_then(crate::exec_tracking::in_flight_call)
        {
            let binding = RunBinding {
                run_id: run_id_s.clone(),
                run_dir: store.run_dir(&run_id_s),
            };
            let reason = runtime.describe_interrupted(&binding, &call).await;
            manager.set_recovering(&call.call_id, reason);
        }
        record.status = RunStatus::Running;
        record.pid = std::process::id();
        record.updated_at_ms = now_ms();
        store.write_record(&record)?;
        if deps.hint_ledger.is_none() && !record.hints_once.is_empty() {
            manager.set_hint_ledger(MemoryHintLedger::seeded(
                crate::hints::HINT_NS_ONCE,
                record.hints_once.iter().cloned(),
            ));
        }
        let record = Arc::new(Mutex::new(record));
        let manager = Arc::new(manager);
        let waist_deps = Self::build_waist_deps(
            store,
            &record,
            &run_id_s,
            llm.clone(),
            manager.clone(),
            loop_model,
            &tools,
            &deps,
        );
        let mut ctx = None;
        let mut limit_snapshot = None;
        if let Some(mut snap) = snapshot {
            // 本次命令的执行时长从恢复启动重新计算；工具迭代额度沿用已消耗值。
            let limits_now = record.lock().expect("record lock").config.limits.clone();
            snap.state.started_at_ms = now_ms();
            snap.request.budget.max_wallclock_ms = Some(limits_now.timeout_secs * 1000);
            snap.request.model_policy.max_completion_tokens = limits_now.max_tokens;
            if limits_now.max_tool_iterations != old_max_tool_iterations {
                let consumed =
                    old_max_tool_iterations.saturating_sub(snap.state.tool_iterations_left);
                snap.state.tool_iterations_left =
                    limits_now.max_tool_iterations.saturating_sub(consumed);
                snap.request.tool_policy.max_tool_iterations = limits_now.max_tool_iterations;
            }
            match snap.state.suspended {
                None => {
                    let resumed =
                        LLMContext::resume(snap, ResumeFill::ResumeFromMidRun, waist_deps.clone())
                            .map_err(|e| XllmError::NotResumable {
                                run_id: run_id_s.clone(),
                                reason: format!("saved progress cannot be loaded: {e}"),
                            })?;
                    ctx = Some(resumed);
                }
                // Saved at the context limit: compacted before continuing.
                Some(_) => limit_snapshot = Some(snap),
            }
        }
        let interrupter = XllmInterrupter {
            requested: Arc::new(Mutex::new(None)),
            handle: Arc::new(Mutex::new(None)),
        };
        if let Some(c) = &ctx {
            *interrupter.handle.lock().expect("lock") = Some(c.interrupt_handle());
        }
        let (file_stage, main_user_parts, initial_messages) = {
            let rec = record.lock().expect("record lock");
            if rec.latest_snapshot_idx.is_none() {
                let pending = rec
                    .pending_input
                    .clone()
                    .ok_or_else(|| XllmError::NotResumable {
                        run_id: run_id_s.clone(),
                        reason: "the run has neither a saved snapshot nor its initial input".into(),
                    })?;
                (
                    pending.file_stage,
                    pending.main_user_parts,
                    pending.initial_messages,
                )
            } else {
                (None, Vec::new(), Vec::new())
            }
        };
        Ok(ResumeStart::Run(Box::new(XllmRun {
            run_id: run_id_s,
            store: store.clone(),
            record,
            deps,
            waist_deps,
            llm,
            manager,
            ctx,
            limit_snapshot,
            interrupter,
            file_stage,
            initial_messages,
            main_user_parts,
            _run_lock: run_lock,
            _workdir_lock: workdir_lock,
        })))
    }

    fn classify_error(err: &LLMComputeError, provider: &ProviderConfig) -> RunErrorRecord {
        let at_ms = now_ms();
        let (recoverable, kind, condition): (bool, &str, Option<String>) = match err {
            LLMComputeError::Timeout => (
                true,
                "provider_timeout",
                Some("the model request timed out; resume to retry it".into()),
            ),
            LLMComputeError::Cancelled => (true, "cancelled", Some("resume to retry".into())),
            LLMComputeError::Provider { failure, .. } => match failure {
                ProviderFailure::Transient => (
                    true,
                    "provider_transient",
                    Some("wait for the model service to recover, then resume".into()),
                ),
                ProviderFailure::Permanent => (false, "provider_permanent", None),
                ProviderFailure::Unknown => (false, "provider_error", None),
                ProviderFailure::ContextLimit => (false, "context_capacity", None),
                ProviderFailure::Refused { code } if code == REFUSED_CREDENTIALS => {
                    let src = provider
                        .session_token
                        .as_ref()
                        .or(provider.api_key.as_ref())
                        .map(|r| r.describe())
                        .unwrap_or_else(|| "the current identity".into());
                    (
                        true,
                        REFUSED_CREDENTIALS,
                        Some(format!(
                            "fix the credential referenced by {src}, then resume"
                        )),
                    )
                }
                ProviderFailure::Refused { code } => (
                    false,
                    code.as_str(),
                    Some(match code.as_str() {
                        REFUSED_QUOTA_EXHAUSTED => {
                            "an AI usage limit of this user is used up; wait for its window to reset or ask an administrator; do not retry right away".into()
                        }
                        REFUSED_CREDIT_INSUFFICIENT => {
                            "the user's AI Credit balance is used up; ask an administrator to recharge it, or use a free model; do not retry right away".into()
                        }
                        REFUSED_RESOURCE_NOT_PERMITTED => {
                            "the model is not permitted to this user; choose a permitted model or ask an administrator".into()
                        }
                        REFUSED_ATTRIBUTION_UNAVAILABLE => {
                            "the user whose AI resources this run uses cannot be determined".into()
                        }
                        REFUSED_NO_CANDIDATE_MODEL => {
                            "no configured model can serve this request; check the Provider model inventory and the capabilities the request requires".into()
                        }
                        REFUSED_UNSUPPORTED_OPERATION => {
                            "the model does not support the requested operation or parameters; change the parameters, or explicitly choose another model".into()
                        }
                        REFUSED_POLICY_DENIED => {
                            "the AI service denied this caller; check the caller's permission or API token, or ask an administrator".into()
                        }
                        _ => "the AI service refused this call under its policy; do not retry right away".into(),
                    }),
                ),
            },
            LLMComputeError::Checkpoint { .. } => (
                true,
                "storage",
                Some("fix the runs directory (permissions / disk space), then resume".into()),
            ),
            LLMComputeError::ToolRuntime { effect_unknown, .. } => (
                true,
                "tool_runtime",
                Some(if *effect_unknown {
                    "the tool infrastructure failed and the last action's effect is unknown; check the working directory, then resume".into()
                } else {
                    "the tool infrastructure failed before the action ran; fix it, then resume"
                        .into()
                }),
            ),
            LLMComputeError::OutputParse(_) => (false, "llm_output", None),
            LLMComputeError::PolicyRejected(_) | LLMComputeError::ToolFailed { .. } => {
                (false, "tool_errors_exhausted", None)
            }
            LLMComputeError::SnapshotCorrupted(_) => (false, "snapshot", None),
            LLMComputeError::Internal(_) => (false, "internal", None),
        };
        RunErrorRecord {
            phase: "model".into(),
            kind: kind.into(),
            message: err.to_string(),
            recoverable,
            condition,
            at_ms,
        }
    }

    async fn run_file_stage(
        &mut self,
        plan: &FileStagePlan,
    ) -> Result<Option<RunOutcome>, XllmError> {
        self.emit(RunEvent::Phase {
            phase: RunPhase::FileModel,
            detail: format!("{} image(s) via {}", plan.images.len(), plan.model),
        });
        let provider = self.record().config.provider.clone();
        let inner = self.deps.llm_factory.create(&provider).await?;
        let llm_timeout = self.record().config.limits.llm_timeout_secs.max(1);
        let client = TimeoutLlmClient::new(inner, Duration::from_secs(llm_timeout));
        let mut parts = vec![AiContent::text(format!(
            "Analyze the attached image(s) for the following task. Describe everything relevant to the task in detail, keep the image order and labels, and when several images are given, describe the relationships and differences between them explicitly. Do not answer the task itself; produce a faithful analysis that another model will use.\n\nTask: {}",
            plan.request_text
        ))];
        for (label, src) in &plan.images {
            parts.push(AiContent::text(format!("[{label}]")));
            parts.push(AiContent::image(src.clone()));
        }
        let req = LlmInferenceRequest {
            trace_id: None,
            messages: vec![
                AiMessage::text(
                    AiRole::System,
                    "You are an image analysis assistant. You receive real images; describe their actual content precisely.",
                ),
                AiMessage::new(AiRole::User, parts),
            ],
            model_alias: plan.model.clone(),
            fallbacks: Vec::new(),
            temperature: None,
            max_completion_tokens: self.record().config.limits.max_tokens,
            force_json: false,
            json_schema: None,
            provider_options: None,
            disable_capabilities: Vec::new(),
            tool_specs: Vec::new(),
            allow_tool_calls: false,
            route_group: None,
            abort: llm_context::InferenceAbortToken::noop(),
        };
        self.emit(RunEvent::LlmStarted {
            model: plan.model.clone(),
        });
        let started = now_ms();
        let result = client.infer(req).await;
        self.emit(RunEvent::LlmFinished {
            ok: result.is_ok(),
            elapsed_ms: now_ms().saturating_sub(started),
        });
        match result {
            Ok(resp) => {
                let analysis = resp.message.text_content();
                if analysis.trim().is_empty() {
                    let err = RunErrorRecord {
                        phase: "file_model".into(),
                        kind: "empty_analysis".into(),
                        message: format!("file model `{}` returned no analysis", plan.model),
                        recoverable: false,
                        condition: None,
                        at_ms: now_ms(),
                    };
                    self.update(|r| {
                        r.status = RunStatus::Failed;
                        r.last_error = Some(err);
                        r.usage.llm_requests += 1;
                    })?;
                    return Ok(Some(RunOutcome::Failed(self.record())));
                }
                let usage = resp.usage.clone();
                self.update(|r| {
                    r.file_model_stage = Some(FileModelStageRecord {
                        model: plan.model.clone(),
                        analysis: analysis.clone(),
                        usage: usage.clone(),
                        response_model: client.last_model(),
                        completed_at_ms: now_ms(),
                    });
                    if let Some(u) = &usage {
                        add_usage(&mut r.usage.file_model, u);
                    }
                    r.usage.llm_requests += 1;
                })?;
                Ok(None)
            }
            Err(e) => {
                let mut err = Self::classify_error(&e, &provider);
                err.phase = "file_model".into();
                let status = if err.recoverable {
                    RunStatus::Paused
                } else {
                    RunStatus::Failed
                };
                self.update(|r| {
                    r.status = status;
                    r.last_error = Some(err);
                    r.usage.llm_requests += 1;
                })?;
                Ok(Some(RunOutcome::from_record(self.record())))
            }
        }
    }

    fn build_initial_context(&mut self) -> Result<(), XllmError> {
        let rec = self.record();
        if let Some(warning) = unused_context_yield_ratio(&rec.config) {
            self.emit(RunEvent::Warning(warning));
        }
        let mut messages = self.initial_messages.clone();
        if let Some(stage) = &rec.file_model_stage {
            // 主模型收到带来源的分析结果，不再直接收到图片。
            let mut parts = self.main_user_parts.clone();
            parts.push(AiContent::text(format!(
                "<image_analysis model=\"{}\">\n{}\n</image_analysis>",
                xml_escape(&stage.model),
                stage.analysis.trim_end()
            )));
            messages = vec![
                AiMessage::text(AiRole::System, rec.prompt.system_prompt.clone()),
                AiMessage::new(AiRole::User, parts),
            ];
        }
        let cfg = &rec.config;
        let native_names: Vec<String> = cfg.tools.native.iter().map(|t| t.name.clone()).collect();
        let action_names: Vec<String> = cfg.tools.actions.iter().map(|t| t.name.clone()).collect();
        let tool_policy = ToolPolicy {
            mode: if native_names.is_empty() {
                ToolMode::None
            } else {
                ToolMode::Whitelist
            },
            whitelist: native_names,
            action_mode: if action_names.is_empty() {
                ToolMode::None
            } else {
                ToolMode::Whitelist
            },
            action_whitelist: action_names,
            max_tool_iterations: if cfg.tools.enabled {
                cfg.limits.max_tool_iterations
            } else {
                0
            },
            max_calls_per_round: 16,
            disable_capabilities: cfg.disable_capabilities.clone(),
            finish_grace_ms: 30_000,
            wrap_up_tools: Vec::new(),
            wrap_up_rounds: DEFAULT_WRAP_UP_ROUNDS,
        };
        let output = if cfg.json && cfg.loop_model == LoopModel::FunctionCall {
            OutputSpec::Json {
                schema: cfg.json_schema.clone(),
                strict: false,
                max_repairs: None,
            }
        } else {
            OutputSpec::Text
        };
        let request = LLMContextRequest {
            owner: json!({"kind": "one_shot", "id": self.run_id}),
            trace: Some(self.run_id.clone()),
            objective: rec.summary.clone(),
            behavior_name: if cfg.loop_model == LoopModel::Behavior {
                "xllm".to_string()
            } else {
                String::new()
            },
            input: messages,
            model_policy: ModelPolicy {
                preferred: cfg.model.clone(),
                fallbacks: Vec::new(),
                temperature: None,
                max_completion_tokens: cfg.limits.max_tokens,
                provider_options: web_search_options(cfg),
            },
            tool_policy,
            output,
            budget: BudgetSpec {
                max_total_tokens: None,
                max_completion_tokens: cfg.limits.max_tokens,
                max_wallclock_ms: Some(cfg.limits.timeout_secs * 1000),
                max_cost_units: None,
                on_exhausted: llm_context::request::BudgetAction::Fail,
                context_yield_threshold: context_yield_threshold(&cfg.limits),
                context_window_tokens: cfg.limits.context_window_tokens,
            },
                error_policy: ErrorPolicy {
                max_consecutive_errors: cfg.limits.max_consecutive_errors.unwrap_or(DEFAULT_MAX_CONSECUTIVE_ERRORS),
            },
            forbid_next_behavior: false,
        };
        let ctx = LLMContext::new(request, self.waist_deps.clone());
        *self.interrupter.handle.lock().expect("lock") = Some(ctx.interrupt_handle());
        // 首次 Provider 请求前的快照。
        let hook = SnapshotHook {
            store: self.store.clone(),
            record: self.record.clone(),
        };
        hook.commit(&ctx.snapshot())?;
        self.ctx = Some(ctx);
        self.update(|r| {
            r.pending_input = None;
        })?;
        Ok(())
    }

    fn finish_with_response(
        &mut self,
        raw: String,
        usage: AiUsage,
    ) -> Result<RunOutcome, XllmError> {
        self.emit(RunEvent::Phase {
            phase: RunPhase::SavingResult,
            detail: String::new(),
        });
        let cfg = self.record().config.clone();
        let (extracted, extract_error) = match extract_result(&raw, &cfg.result_format) {
            Ok(v) => (Some(v), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let (json_valid, json_error) = if cfg.json {
            match extracted.as_ref().map(|v| v.as_json()) {
                Some(Ok(_)) => (Some(true), None),
                Some(Err(e)) => (Some(false), Some(e)),
                None => (Some(false), Some("extraction failed".to_string())),
            }
        } else {
            (None, None)
        };
        let response_model = self.llm.last_model();
        let calls = self.llm.calls();
        self.update(|r| {
            r.status = RunStatus::Completed;
            r.last_error = None;
            r.usage.main = Some(usage);
            r.usage.llm_requests += calls;
            r.result = Some(RunResultRecord {
                raw,
                extracted,
                extract_error,
                json_valid,
                json_error,
                response_model,
            });
        })?;
        Ok(RunOutcome::Completed(self.record()))
    }

    /// 驱动到本次命令的停止点：完成 / 暂停 / 中断 / 失败 / 达到限制。
    pub async fn execute(&mut self) -> Result<RunOutcome, XllmError> {
        self.emit(RunEvent::Phase {
            phase: RunPhase::PreparingInput,
            detail: String::new(),
        });
        if let Some(reason) = self.interrupter.requested() {
            self.update(|r| {
                r.status = RunStatus::Interrupted;
                r.interrupt_reason = Some(reason);
            })?;
            return Ok(RunOutcome::Interrupted(self.record()));
        }
        if let Some(snapshot) = self.limit_snapshot.take() {
            let history = LLMContext::rewritable_history(&snapshot, &self.waist_deps);
            let usage = snapshot.state.usage.clone();
            if let Some(outcome) = self.compact_context(snapshot, history, usage).await? {
                return Ok(outcome);
            }
        }
        if self.ctx.is_none() {
            if let Some(plan) = self.file_stage.clone() {
                if self.record().file_model_stage.is_none() {
                    if let Some(outcome) = self.run_file_stage(&plan).await? {
                        return Ok(outcome);
                    }
                }
            }
            self.build_initial_context()?;
        }
        let provider = self.record().config.provider.clone();
        let model = self.record().config.model.clone();
        loop {
            if let Some(reason) = self.interrupter.requested() {
                self.update(|r| {
                    r.status = RunStatus::Interrupted;
                    r.interrupt_reason = Some(reason);
                })?;
                return Ok(RunOutcome::Interrupted(self.record()));
            }
            self.emit(RunEvent::Phase {
                phase: RunPhase::WaitingModel,
                detail: model.clone(),
            });
            let mut ctx = self
                .ctx
                .take()
                .ok_or_else(|| XllmError::Other("no active context (already finished?)".into()))?;
            let outcome = ctx.run().await;
            // outcome 边界快照。
            let hook = SnapshotHook {
                store: self.store.clone(),
                record: self.record.clone(),
            };
            let snapshot = ctx.snapshot();
            if let Err(e) = hook.commit(&snapshot) {
                self.ctx = Some(ctx);
                let err = RunErrorRecord {
                    phase: "storage".into(),
                    kind: "storage".into(),
                    message: e.to_string(),
                    recoverable: true,
                    condition: Some("fix the runs directory, then resume".into()),
                    at_ms: now_ms(),
                };
                let _ = self.update(|r| {
                    r.status = RunStatus::Paused;
                    r.last_error = Some(err);
                });
                return Ok(RunOutcome::Paused(self.record()));
            }
            // Tasks of this run still running when a function call reply
            // ended it (a behavior step never waits on them here).
            let running: Vec<String> = match &outcome {
                LLMContextOutcome::Done {
                    behavior_result: None,
                    ..
                } => self
                    .manager
                    .resolver()
                    .active()
                    .await
                    .into_iter()
                    .filter(|t| t.status == "running")
                    .map(|t| t.task_id)
                    .collect(),
                _ => Vec::new(),
            };
            let step = run_step(
                outcome,
                self.record().host.is_some(),
                &running,
                &self.record().config.limits,
                &provider,
            );
            let status = step.status();
            match step {
                RunStep::Complete { raw, usage } => return self.finish_with_response(raw, usage),
                RunStep::HostReport { usage } => {
                    let calls = self.llm.calls();
                    self.update(|record| {
                        record.status = status;
                        record.last_error = None;
                        record.usage.main = Some(usage);
                        record.usage.llm_requests += calls;
                    })?;
                }
                RunStep::Handover { target, usage } => {
                    let calls = self.llm.calls();
                    self.update(|r| {
                        r.status = status;
                        r.last_error = None;
                        r.usage.main = Some(usage);
                        r.usage.llm_requests += calls;
                        r.handover = Some(RunHandover {
                            next_behavior: target,
                            at_ms: now_ms(),
                        });
                    })?;
                }
                RunStep::Wait {
                    kind,
                    message,
                    condition,
                    usage,
                } => {
                    // The run waits for them: they outlive this process.
                    self.manager.tasks().release_running().await;
                    self.ctx = Some(ctx);
                    let calls = self.llm.calls();
                    self.update(|r| {
                        r.status = status;
                        r.usage.main = Some(usage);
                        r.usage.llm_requests += calls;
                        r.last_error = Some(RunErrorRecord {
                            phase: "model".into(),
                            kind: kind.into(),
                            message,
                            recoverable: true,
                            condition: Some(condition),
                            at_ms: now_ms(),
                        });
                    })?;
                }
                RunStep::LimitReached { reason, usage } => {
                    let calls = self.llm.calls();
                    self.update(|r| {
                        r.status = status;
                        r.usage.main = Some(usage);
                        r.usage.llm_requests += calls;
                        r.limit_reason = Some(reason);
                    })?;
                }
                RunStep::Error {
                    error,
                    keep_context,
                    usage,
                } => {
                    let calls = self.llm.calls();
                    if keep_context {
                        // 上下文仍有效；本进程不再继续，交给 resume。
                        self.ctx = Some(ctx);
                    }
                    self.update(|r| {
                        r.status = status;
                        r.usage.main = Some(usage);
                        r.usage.llm_requests += calls;
                        r.last_error = Some(error);
                    })?;
                }
                RunStep::Interrupted { reason, usage } => {
                    let calls = self.llm.calls();
                    self.update(|r| {
                        r.status = status;
                        r.usage.main = Some(usage);
                        r.usage.llm_requests += calls;
                        r.interrupt_reason = Some(reason);
                    })?;
                }
                RunStep::Compact {
                    snapshot,
                    accumulated,
                    usage,
                } => {
                    if let Some(outcome) =
                        self.compact_context(snapshot, accumulated, usage).await?
                    {
                        return Ok(outcome);
                    }
                    continue;
                }
            }
            return Ok(RunOutcome::from_record(self.record()));
        }
    }

    /// Compact a context suspended at the context limit and resume it
    /// (at most 3 compactions per run). The compacted context is committed
    /// before it runs. `Some(outcome)` ends this command.
    async fn compact_context(
        &mut self,
        snapshot: LLMContextSnapshot,
        history: Vec<AiMessage>,
        usage: AiUsage,
    ) -> Result<Option<RunOutcome>, XllmError> {
        self.emit(RunEvent::Phase {
            phase: RunPhase::CompactingContext,
            detail: format!("{} messages", history.len()),
        });
        let fail = |this: &mut Self,
                    kind: &str,
                    message: String|
         -> Result<Option<RunOutcome>, XllmError> {
            let calls = this.llm.calls();
            this.update(|r| {
                r.status = RunStatus::Failed;
                r.usage.main = Some(usage.clone());
                r.usage.llm_requests += calls;
                r.last_error = Some(RunErrorRecord {
                    phase: "model".into(),
                    kind: kind.into(),
                    message,
                    recoverable: false,
                    condition: None,
                    at_ms: now_ms(),
                });
            })?;
            Ok(Some(RunOutcome::Failed(this.record())))
        };
        if self.record().compactions >= 3 {
            let (kind, message) = CONTEXT_CAPACITY_EXHAUSTED;
            return fail(self, kind, message.into());
        }
        let compressor = LlmSummarizeCompressor::new(
            self.waist_deps.clone().into_traditional(),
            self.record().config.summary_model(),
            compaction_target_tokens(&self.record().config.limits),
        );
        let rewritten = match compressor
            .compress(history, Path::new(&self.record().workdir))
            .await
        {
            Ok(r) => r,
            Err(e) => return fail(self, "context_compaction", e.to_string()),
        };
        // Behavior runs fold the materialized history into the input; the
        // inner transcript of the step in progress is kept by the waist.
        let fill = if self.waist_deps.result_parser.is_some() {
            ResumeFill::RewrittenSteps {
                input: rewritten,
                history_summaries: Vec::new(),
                steps: Vec::new(),
                last_step: None,
            }
        } else {
            ResumeFill::RewrittenHistory { history: rewritten }
        };
        // Results shown before are no longer in the history.
        self.manager.clear_dedup();
        let resumed = LLMContext::resume(snapshot, fill, self.waist_deps.clone())
            .map_err(|e| XllmError::Other(format!("resume after compaction failed: {e}")))?;
        let hook = SnapshotHook {
            store: self.store.clone(),
            record: self.record.clone(),
        };
        hook.commit(&resumed.snapshot())?;
        *self.interrupter.handle.lock().expect("lock") = Some(resumed.interrupt_handle());
        self.ctx = Some(resumed);
        self.update(|r| {
            r.compactions += 1;
        })?;
        Ok(None)
    }
}

impl XllmToolManager {
    /// Bind the manager to a run: trace / session context of tool calls and
    /// the run directory the `shell` execution directories live under.
    pub fn bind_run_dir(&mut self, run_id: &str, run_dir: Option<PathBuf>) {
        self.session_template.trace_id = run_id.to_string();
        self.session_template.session_id = run_id.to_string();
        *self.run.lock().expect("run binding") = Some(RunBinding {
            run_id: run_id.to_string(),
            run_dir,
        });
    }
}

// =========================================================================
// 查询（F06）与结构化结果（F07）
// =========================================================================

fn same_workdir(a: &str, b: &Path) -> bool {
    let pa = Path::new(a);
    let ca = pa.canonicalize().unwrap_or_else(|_| pa.to_path_buf());
    let cb = b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
    ca == cb
}

/// 最近的多次任务，按更新时间倒序。
pub fn list_runs(
    store: &RunStore,
    workdir: Option<&Path>,
    limit: usize,
) -> Result<Vec<RunSummary>, XllmError> {
    let mut records = store.list_records()?;
    if let Some(wd) = workdir {
        records.retain(|r| same_workdir(&r.workdir, wd));
    }
    records.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    Ok(records
        .iter()
        .take(limit)
        .map(|r| store.summarize(r))
        .collect())
}

/// 当前工作目录最新任务（可选只看未完成）。
pub fn latest_run(
    store: &RunStore,
    workdir: Option<&Path>,
    only_unfinished: bool,
) -> Result<Option<RunRecord>, XllmError> {
    let mut records = store.list_records()?;
    if let Some(wd) = workdir {
        records.retain(|r| same_workdir(&r.workdir, wd));
    }
    if only_unfinished {
        records.retain(|r| !r.status.is_terminal());
    }
    records.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    Ok(records.into_iter().next())
}

/// 读取一条记录及其用户可见状态。
pub fn load_run(store: &RunStore, run_id: &str) -> Result<(RunRecord, RunSummary), XllmError> {
    let rec = store.read_record(run_id)?;
    let summary = store.summarize(&rec);
    Ok((rec, summary))
}

/// 结构化执行结果（`--format json` 的载体）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XllmResult {
    pub run_id: String,
    pub status: RunStatus,
    pub status_label: String,
    pub is_terminal: bool,
    pub resumable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_error: Option<String>,
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<AiUsage>,
    pub usage_detail: UsageRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RunErrorRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupt_reason: Option<String>,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_model: Option<String>,
    pub loop_model: LoopModel,
    pub result_format: String,
    pub workdir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_command: Option<String>,
    #[serde(default)]
    pub config_files: Vec<String>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

/// 从记录构造结构化结果。`fmt` 可临时更换提取方式（`xllm result`）。
pub fn build_result_view(
    record: &RunRecord,
    summary: &RunSummary,
    fmt: Option<&ResultFormat>,
) -> XllmResult {
    let (answer, answer_kind, extract_error, json_error) = match &record.result {
        Some(res) => {
            let extracted = match fmt {
                Some(f) => extract_result(&res.raw, f).map(Some).unwrap_or_else(|e| {
                    let _ = e;
                    None
                }),
                None => res.extracted.clone(),
            };
            let extract_error = match fmt {
                Some(f) => extract_result(&res.raw, f).err().map(|e| e.to_string()),
                None => res.extract_error.clone(),
            };
            let (answer, kind) = match &extracted {
                Some(v) => {
                    let value = if record.config.json {
                        v.as_json()
                            .ok()
                            .unwrap_or_else(|| Value::String(v.to_output_text()))
                    } else {
                        match v {
                            ExtractedValue::Json { value } => value.clone(),
                            other => Value::String(other.to_output_text()),
                        }
                    };
                    (Some(value), Some(v.kind().to_string()))
                }
                None => (None, None),
            };
            (answer, kind, extract_error, res.json_error.clone())
        }
        None => (None, None, None, None),
    };
    XllmResult {
        run_id: record.run_id.clone(),
        status: summary.status,
        status_label: summary.status_label.clone(),
        is_terminal: summary.is_terminal,
        resumable: summary.resumable,
        answer,
        answer_kind,
        extract_error,
        json_error,
        artifacts: record.artifacts.clone(),
        usage: record.usage.total(),
        usage_detail: record.usage.clone(),
        error: record.last_error.clone(),
        limit_reason: record.limit_reason.clone(),
        interrupt_reason: record.interrupt_reason.clone(),
        provider: record.config.provider.effective_kind().as_str().to_string(),
        model: record.config.model.clone(),
        file_model: record.config.file_model.clone(),
        response_model: record
            .result
            .as_ref()
            .and_then(|r| r.response_model.clone()),
        loop_model: record.config.loop_model,
        result_format: fmt
            .map(|f| f.as_string())
            .unwrap_or_else(|| record.config.result_format.as_string()),
        workdir: record.workdir.clone(),
        runs_dir: record.runs_dir.clone(),
        resume_command: if summary.resumable {
            Some(record.resume_command())
        } else {
            None
        },
        config_files: record.config.config_files.clone(),
        created_at_ms: record.created_at_ms,
        updated_at_ms: record.updated_at_ms,
    }
}

// =========================================================================
// 测试
// =========================================================================

#[cfg(test)]
#[path = "xllm_vectors.rs"]
mod vectors;

#[cfg(test)]
mod behavior_protocol_tests {
    use super::*;

    fn tool(name: &str) -> ResolvedTool {
        ResolvedTool {
            name: name.into(),
            description: String::new(),
            args_schema: serde_json::json!({"type": "object"}),
            source: "t".into(),
        }
    }

    fn protocol(native: &[&str], actions: &[&str]) -> String {
        let tools = EffectiveTools {
            enabled: true,
            native: native.iter().map(|n| tool(n)).collect(),
            actions: actions.iter().map(|n| tool(n)).collect(),
            ..Default::default()
        };
        build_runtime_protocol_for(
            &HostProtocolFlavor::Session { intro: "intro".into() },
            LoopModel::Behavior,
            &tools,
            false,
        )
    }

    /// Native tools without XML actions: the run is told to act with them,
    /// never that nothing is available.
    #[test]
    fn native_tools_only_are_the_way_to_act() {
        let p = protocol(&["shell", "read_file"], &[]);
        assert!(!p.contains("No actions"), "{p}");
        assert!(p.contains("call one or more of the native function-call tools"), "{p}");
        assert!(p.contains("without tool calls"), "{p}");
        assert!(!p.contains("<actions>\n"), "{p}");
    }

    #[test]
    fn actions_and_native_tools_both_described() {
        let p = protocol(&["read_file"], &["shell"]);
        assert!(p.contains("put one or more actions inside <actions>"), "{p}");
        assert!(p.contains("Native function-call tools are also declared"), "{p}");
        assert!(!p.contains("No actions"), "{p}");
        let p = protocol(&[], &["shell"]);
        assert!(!p.contains("Native function-call tools"), "{p}");
    }

    #[test]
    fn without_actions_or_tools_the_reply_is_the_result() {
        let p = protocol(&[], &[]);
        assert!(p.contains("No actions or tools are available"), "{p}");
        assert!(!p.contains("native function-call tools"), "{p}");
    }

    /// Every behavior run explains the yield; only a session says what it
    /// waits for.
    #[test]
    fn a_progress_report_alone_yields() {
        let p = protocol(&[], &["shell"]);
        assert!(p.contains("yields: this context stops and waits for new input"), "{p}");
        assert!(p.contains("Yielding is how you wait for work this session started"), "{p}");
        let tools = EffectiveTools {
            enabled: true,
            actions: vec![tool("shell")],
            ..Default::default()
        };
        let one_shot =
            build_runtime_protocol_for(&HostProtocolFlavor::OneShot, LoopModel::Behavior, &tools, false);
        assert!(one_shot.contains("yields: this context stops"), "{one_shot}");
        assert!(!one_shot.contains("Yielding is how you wait"), "{one_shot}");
    }
}

#[cfg(test)]
mod job_usage_tests {
    use super::*;
    use buckyos_api::AiUsage;

    fn answer(usage: Option<AiUsage>, extra: Option<Value>) -> AiResponse {
        AiResponse { usage, extra, ..Default::default() }
    }

    #[test]
    fn a_call_is_recorded_with_its_run_and_the_model_that_answered() {
        let usage = AiUsage { input_tokens: Some(30), output_tokens: Some(12), ..Default::default() };
        let r = usage_record("llm.chat", &answer(Some(usage.clone()), Some(json!({ "model": "m-1" }))), Some("run-1")).unwrap();
        assert_eq!((r["model"].as_str(), r["run_id"].as_str()), (Some("m-1"), Some("run-1")));
        assert_eq!((r["input_tokens"].as_u64(), r["output_tokens"].as_u64(), r["total_tokens"].as_u64()), (Some(30), Some(12), Some(42)));
        let r = usage_record("llm.chat", &answer(Some(usage), None), None).unwrap();
        assert_eq!((r["model"].as_str(), r["run_id"].is_null()), (Some("llm.chat"), true));
        assert!(usage_record("llm.chat", &answer(None, None), None).is_none());
        assert!(usage_record("llm.chat", &answer(Some(AiUsage::default()), None), None).is_none());
    }

    #[test]
    fn the_budget_counts_the_records_of_the_own_run() {
        let log = "{\"run_id\":\"a\",\"total_tokens\":60}\nnot json\n{\"run_id\":\"b\",\"total_tokens\":900}\n{\"run_id\":\"a\",\"total_tokens\":39}\n";
        assert_eq!(budget_spent("100", Some("a"), log), None);
        assert!(budget_spent("99", Some("a"), log).unwrap().contains("99 of 99"));
        assert!(budget_spent("0", None, "").is_some(), "0: none at all");
        assert_eq!(budget_spent("", Some("a"), log), None, "no budget given");
        assert_eq!(budget_spent("5", None, log), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::kRPC::RPCContext;
    use buckyos_api::{AiRole, AiccHandler, CancelResponse, LlmChatInvokeResponse};
    use llm_context::deps::LlmInferenceRequest;
    use std::sync::Mutex as StdMutex;

    struct RecordingAicc {
        calls: Arc<StdMutex<Vec<(&'static str, Value)>>>,
        response: LlmChatInvokeResponse,
        route: Option<buckyos_api::RouteResolveResponse>,
    }

    #[async_trait]
    impl AiccHandler for RecordingAicc {
        async fn handle_cancel(
            &self,
            _task_id: &str,
            _ctx: RPCContext,
        ) -> Result<CancelResponse, RPCErrors> {
            panic!("unexpected cancellation")
        }

        async fn handle_route_resolve(
            &self,
            request: RouteResolveRequest,
            _ctx: RPCContext,
        ) -> Result<buckyos_api::RouteResolveResponse, RPCErrors> {
            self.calls.lock().unwrap().push((
                ai_methods::ROUTE_RESOLVE,
                serde_json::to_value(request).unwrap(),
            ));
            self.route
                .clone()
                .ok_or_else(|| RPCErrors::UnknownMethod(ai_methods::ROUTE_RESOLVE.into()))
        }

        async fn handle_chat_completions_create(
            &self,
            request: LlmChatInvokeRequest,
            _ctx: RPCContext,
        ) -> Result<LlmChatInvokeResponse, RPCErrors> {
            self.calls.lock().unwrap().push((
                ai_methods::CHAT_COMPLETIONS_CREATE,
                serde_json::to_value(request).unwrap(),
            ));
            Ok(self.response.clone())
        }

        async fn handle_helper_llm_chat(
            &self,
            request: LlmChatHelperRequest,
            _ctx: RPCContext,
        ) -> Result<LlmChatInvokeResponse, RPCErrors> {
            self.calls.lock().unwrap().push((
                ai_methods::HELPER_LLM_CHAT,
                serde_json::to_value(request).unwrap(),
            ));
            Ok(self.response.clone())
        }
    }

    fn aicc_inference_request(model: &str) -> LlmInferenceRequest {
        LlmInferenceRequest {
            trace_id: Some("xllm-trace".into()),
            messages: vec![AiMessage::text(AiRole::User, "hello")],
            model_alias: model.into(),
            fallbacks: vec!["llm.fallback".into()],
            temperature: Some(0.5),
            max_completion_tokens: Some(1234),
            force_json: true,
            json_schema: Some(json!({"type": "object"})),
            provider_options: None,
            disable_capabilities: vec!["web_search".into()],
            tool_specs: vec![ToolSpecLite {
                name: "read_file".into(),
                description: "Read a file".into(),
                args_schema: json!({"type": "object"}),
            }],
            allow_tool_calls: true,
            route_group: None,
            abort: llm_context::interrupt::InferenceAbortToken::noop(),
        }
    }

    fn aicc_success_response() -> LlmChatInvokeResponse {
        serde_json::from_value(json!({
            "task_id": "aicc-task",
            "status": "succeeded",
            "message": AiMessage::text(AiRole::Assistant, "done"),
            "usage": {"input_tokens": 4, "output_tokens": 2, "total_tokens": 6},
            "cost": {"amount": 0.01, "currency": "USD"},
            "finish_reason": "stop",
            "provider_task_ref": "provider-task"
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn aicc_token_override_does_not_replace_the_runtime_token_pair() {
        let mut runtime = buckyos_api::BuckyOSRuntime::new(
            "app2", Some("alice".into()), BuckyOSRuntimeType::AppClient,
        );
        runtime.zone_id = name_lib::DID::new("web", "test.invalid");
        let session = json!({ "iss": "verify-hub", "exp": u64::MAX }).to_string();
        *runtime.session_token.write().await = session.clone();
        *runtime.refresh_token.write().await = "rotated-refresh-token".into();
        let llm = AiccLlmClient::with_session_token(Some("provider-only-token".into()));
        llm.client(&runtime).await.unwrap();
        assert_eq!(*runtime.session_token.read().await, session);
        assert_eq!(*runtime.refresh_token.read().await, "rotated-refresh-token");
        AiccLlmClient::new().client(&runtime).await.unwrap();
        assert_eq!(*runtime.session_token.read().await, session);
        assert_eq!(*runtime.refresh_token.read().await, "rotated-refresh-token");
    }

    #[tokio::test]
    async fn aicc_model_selectors_preserve_inference_contract() {
        for (model, method, model_field) in [
            ("llm.chat", ai_methods::HELPER_LLM_CHAT, "logical_model"),
            (
                "gpt-5.6-sol@openai-main",
                ai_methods::CHAT_COMPLETIONS_CREATE,
                "exact_model",
            ),
            (
                "gpt-5.6-sol:reasoning-medium@openai-main",
                ai_methods::CHAT_COMPLETIONS_CREATE,
                "exact_model",
            ),
        ] {
            for mode in ["text", "any_json", "json_schema"] {
                let calls = Arc::new(StdMutex::new(Vec::new()));
                let response = aicc_success_response();
                let client = AiccClient::new_in_process(Box::new(RecordingAicc {
                    calls: calls.clone(),
                    response: response.clone(),
                    route: None,
                }));
                let mut request = aicc_inference_request(model);
                request.allow_tool_calls = mode == "json_schema";
                request.force_json = mode != "text";
                request.route_group = Some("grp-1".into());
                if mode == "any_json" {
                    request.json_schema = None;
                }
                let result = AiccLlmClient::infer_with_client(&client, request)
                    .await
                    .unwrap();
                assert_eq!(result.route_trace, None);
                let result = result.response;
                assert_eq!(result.message, response.message.unwrap());
                assert_eq!(result.usage, response.usage);
                assert_eq!(result.cost, response.cost);
                assert_eq!(result.finish_reason, response.finish_reason);
                assert_eq!(result.provider_task_ref, response.provider_task_ref);

                let calls = calls.lock().unwrap();
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].0, method);
                let mut expected = json!({
                    "trace_id": "xllm-trace",
                    "execution_mode": "immediate",
                    "messages": [AiMessage::text(AiRole::User, "hello")],
                    "temperature": 0.5,
                    "max_output_tokens": 1234
                });
                expected[model_field] = json!(model);
                if mode == "json_schema" {
                    expected["tools"] = json!([{
                        "type": "function", "name": "read_file", "description": "Read a file",
                        "args_json_schema": {"type": "object"}
                    }]);
                    expected["response_format"] = json!({
                        "type": "json_schema",
                        "json_schema": {"name": "llm_response", "schema": {"type": "object"}}
                    });
                } else if mode == "any_json" {
                    expected["response_format"] = json!({
                        "type": "json_schema",
                        "json_schema": {
                            "name": "llm_response",
                            "schema": {"type": "object", "additionalProperties": true},
                            "strict": false
                        }
                    });
                }
                if model_field == "logical_model" {
                    // Only a logical request is routed by a group.
                    expected["route_group"] = json!("grp-1");
                    expected["requirements"] = json!({});
                    if mode == "json_schema" {
                        expected["requirements"]["tool_call"] = json!(true);
                    }
                    if mode != "text" {
                        expected["requirements"]["json_schema"] = json!(true);
                    }
                    expected["disable"] = json!({"web_search": true});
                }
                assert_eq!(calls[0].1, expected);
            }
        }
    }

    fn web_search_request(model: &str) -> LlmInferenceRequest {
        let mut request = aicc_inference_request(model);
        request.disable_capabilities = Vec::new();
        request.provider_options = Some(json!({"web_search": true}));
        request.route_group = Some("grp-1".into());
        request
    }

    fn resolved_route(enabled: &[&str], disabled: &[&str]) -> buckyos_api::RouteResolveResponse {
        serde_json::from_value(json!({
            "selected_exact_model": "gpt-5.6@sn",
            "selected_model_uid": "uid",
            "provider_instance_name": "sn",
            "provider_profile_id": "sn",
            "protocol_adapter_id": "openai-responses",
            "model_driver_id": "openai",
            "origin_model_id": "gpt-5.6",
            "provider_model_id": "gpt-5.6",
            "operation": "responses.create",
            "enabled_capabilities": enabled,
            "disabled_capabilities": disabled,
            "inventory_revision": "1"
        }))
        .unwrap()
    }

    /// `--web-search` asks the model the route already uses: AICC resolves
    /// the request as it is, and a model that cannot search fails the call
    /// instead of AICC routing to one that can.
    #[tokio::test]
    async fn aicc_web_search_asks_the_routed_model_and_never_another() {
        for (enabled, disabled) in [
            (&["tool_call", "web_search"][..], &[][..]),
            (&["tool_call"][..], &[][..]),
            (&["tool_call"][..], &["web_search"][..]),
        ] {
            let calls = Arc::new(StdMutex::new(Vec::new()));
            let client = AiccClient::new_in_process(Box::new(RecordingAicc {
                calls: calls.clone(),
                response: aicc_success_response(),
                route: Some(resolved_route(enabled, disabled)),
            }));
            let result =
                AiccLlmClient::infer_with_client(&client, web_search_request("llm.chat")).await;
            let calls = calls.lock().unwrap();
            assert_eq!(calls[0].0, ai_methods::ROUTE_RESOLVE);
            assert_eq!(calls[0].1["logical_model"], "llm.chat");
            assert_eq!(calls[0].1["route_group"], "grp-1");
            assert_eq!(
                calls[0].1["requirements"],
                json!({"tool_call": true, "json_schema": true}),
                "resolved as the call would be without web search"
            );
            if enabled.contains(&"web_search") {
                result.unwrap();
                assert_eq!(calls.len(), 2);
                assert_eq!(calls[1].0, ai_methods::HELPER_LLM_CHAT);
                assert_eq!(
                    calls[1].1["requirements"],
                    json!({"tool_call": true, "json_schema": true, "web_search": true})
                );
                assert!(calls[1].1.get("disable").is_none());
            } else {
                let error = result.unwrap_err();
                assert!(
                    matches!(
                        &error,
                        LLMComputeError::Provider {
                            failure: ProviderFailure::Refused { code },
                            ..
                        } if code == REFUSED_UNSUPPORTED_OPERATION
                    ),
                    "{error:?}"
                );
                let text = error.to_string();
                assert!(text.contains("web search unavailable"), "{text}");
                assert!(text.contains("`llm.chat` uses `gpt-5.6@sn`"), "{text}");
                assert_eq!(text.contains("turned off on `llm.chat`"), !disabled.is_empty(), "{text}");
                assert_eq!(calls.len(), 1, "no inference without web search");
            }
        }
    }

    #[tokio::test]
    async fn aicc_web_search_on_an_exact_model_is_its_own_requirement() {
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let client = AiccClient::new_in_process(Box::new(RecordingAicc {
            calls: calls.clone(),
            response: aicc_success_response(),
            route: None,
        }));
        AiccLlmClient::infer_with_client(&client, web_search_request("gpt-5.6-sol@openai-main"))
            .await
            .unwrap();
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "an exact model is not resolved");
        assert_eq!(calls[0].0, ai_methods::CHAT_COMPLETIONS_CREATE);
        assert_eq!(calls[0].1["web_search"], true);
        drop(calls);

        let mut response = aicc_success_response();
        response.status = AiMethodStatus::Failed;
        let client = AiccClient::new_in_process(Box::new(RecordingAicc {
            calls: Arc::new(StdMutex::new(Vec::new())),
            response,
            route: None,
        }));
        let error =
            AiccLlmClient::infer_with_client(&client, web_search_request("gpt-5.6-sol@openai-main"))
                .await
                .unwrap_err();
        assert!(
            error.to_string().contains("chat.completions.create with web search failed"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn aicc_route_trace_reaches_the_caller() {
        let mut response = aicc_success_response();
        response.route_trace = Some(serde_json::from_value(json!({
            "attempts": [],
            "final_model": "qwen3-8b@local",
            "fallback": {"kind": "coverage", "from": "llm.plan", "to": "llm.fallback"}
        })).unwrap());
        let client = AiccClient::new_in_process(Box::new(RecordingAicc {
            calls: Arc::new(StdMutex::new(Vec::new())),
            response,
            route: None,
        }));
        let result = AiccLlmClient::infer_with_client(&client, aicc_inference_request("llm.plan"))
            .await
            .unwrap();
        let trace = result.route_trace.unwrap();
        let fallback = trace.fallback.unwrap();
        assert_eq!(fallback.kind, buckyos_api::RouteFallbackKind::Coverage);
        assert_eq!(fallback.from, "llm.plan");
        assert_eq!(result.response.extra, Some(json!({"model": "qwen3-8b@local"})));
    }

    #[tokio::test]
    async fn aicc_invalid_exact_selectors_never_reach_routing() {
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let client = AiccClient::new_in_process(Box::new(RecordingAicc {
            calls: calls.clone(),
            response: aicc_success_response(),
            route: None,
        }));
        for model in ["@provider", "model@", "model@provider@other"] {
            let error = AiccLlmClient::infer_with_client(&client, aicc_inference_request(model))
                .await
                .unwrap_err();
            assert!(error.to_string().contains("chat.completions.create"));
            assert!(error.to_string().contains("exact_model"));
        }
        assert!(calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn aicc_unsuccessful_calls_report_selected_method_without_fallback() {
        for (model, method) in [
            ("llm.chat", ai_methods::HELPER_LLM_CHAT),
            (
                "gpt-5.6-sol@openai-main",
                ai_methods::CHAT_COMPLETIONS_CREATE,
            ),
        ] {
            for status in [
                AiMethodStatus::Succeeded,
                AiMethodStatus::Failed,
                AiMethodStatus::Running,
            ] {
                let calls = Arc::new(StdMutex::new(Vec::new()));
                let mut response = aicc_success_response();
                response.status = status;
                response.message = None;
                let client = AiccClient::new_in_process(Box::new(RecordingAicc {
                    calls: calls.clone(),
                    response,
                    route: None,
                }));
                let error =
                    AiccLlmClient::infer_with_client(&client, aicc_inference_request(model))
                        .await
                        .unwrap_err();
                assert!(error.to_string().contains(method));
                assert_eq!(calls.lock().unwrap().len(), 1);
            }
        }
    }

    /// 记录每次推理请求的关键信息。
    #[derive(Clone, Debug)]
    struct SeenRequest {
        model: String,
        messages: Vec<AiMessage>,
        tool_names: Vec<String>,
        tool_specs: Vec<ToolSpecLite>,
        allow_tool_calls: bool,
        force_json: bool,
        provider_options: Option<Value>,
    }

    struct ScriptedLlm {
        script: StdMutex<Vec<Result<AiResponse, LLMComputeError>>>,
        seen: StdMutex<Vec<SeenRequest>>,
    }

    impl ScriptedLlm {
        fn new(items: Vec<Result<AiResponse, LLMComputeError>>) -> Arc<Self> {
            Arc::new(Self {
                script: StdMutex::new(items.into_iter().rev().collect()),
                seen: StdMutex::new(Vec::new()),
            })
        }

        fn seen(&self) -> Vec<SeenRequest> {
            self.seen.lock().unwrap().clone()
        }

        fn calls(&self) -> usize {
            self.seen.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl LlmClient for ScriptedLlm {
        async fn infer(&self, req: LlmInferenceRequest) -> Result<AiResponse, LLMComputeError> {
            self.seen.lock().unwrap().push(SeenRequest {
                model: req.model_alias.clone(),
                messages: req.messages.clone(),
                tool_names: req.tool_specs.iter().map(|t| t.name.clone()).collect(),
                tool_specs: req.tool_specs.clone(),
                allow_tool_calls: req.allow_tool_calls,
                force_json: req.force_json,
                provider_options: req.provider_options.clone(),
            });
            match self.script.lock().unwrap().pop() {
                Some(r) => r,
                None => Err(LLMComputeError::Internal("script exhausted".into())),
            }
        }
    }

    fn text(s: &str) -> Result<AiResponse, LLMComputeError> {
        Ok(AiResponse::text(s))
    }

    struct ExternalTasks;

    #[async_trait]
    impl RunningTaskResolver for ExternalTasks {
        async fn state(&self, task_id: &str) -> crate::task_model::TaskState {
            assert_eq!(task_id, "bucky:42");
            crate::task_model::TaskState::Finished(crate::task_model::TaskResult {
                success: true,
                output: "external task completed".into(),
                tool_result: None,
            })
        }

        async fn wait(&self, task_id: &str, _: Option<u64>) -> crate::task_model::TaskState {
            self.state(task_id).await
        }

        async fn cancel(
            &self,
            task_id: &str,
        ) -> Result<crate::task_model::TaskState, crate::task_model::CancelUnsupported> {
            Ok(self.state(task_id).await)
        }

        async fn active(&self) -> Vec<crate::task_model::TaskBrief> {
            Vec::new()
        }
    }

    #[tokio::test]
    async fn runtime_preserves_host_task_resolver() {
        let env = Env::new();
        let mut deps = env.deps(ScriptedLlm::new(vec![]));
        deps.buckyos_tasks = Some(Arc::new(ExternalTasks));
        let prepared = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("q"),
            TaskOverrides {
                tools: Some(true),
                ..env.overrides()
            },
            &deps,
        )
        .await
        .unwrap();
        assert!(prepared.manager.resolver().can_resolve("bucky:42"));
        for name in [
            crate::tasks::TOOL_GET_TASK_STATE,
            crate::tasks::TOOL_WAIT_TASK,
            crate::tasks::TOOL_CANCEL_TASK,
        ] {
            let obs = prepared
                .manager
                .call_tool(
                    AiToolCall {
                        name: name.into(),
                        call_id: name.into(),
                        args: HashMap::from([("task_id".into(), json!("bucky:42"))]),
                    },
                    ToolCallCtx::noop(),
                )
                .await
                .unwrap();
            assert!(
                format!("{obs:?}").contains("external task completed"),
                "{obs:?}"
            );
        }
    }

    fn tool_call(name: &str, args: Value, id: &str) -> Result<AiResponse, LLMComputeError> {
        let args: HashMap<String, Value> = args
            .as_object()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        Ok(AiResponse::from_parts(
            None,
            vec![AiToolCall {
                name: name.into(),
                args,
                call_id: id.into(),
            }],
            vec![],
        ))
    }

    struct Env {
        tmp: tempfile::TempDir,
        workdir: PathBuf,
        runs_dir: PathBuf,
    }

    impl Env {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let workdir = tmp.path().join("project").join("src");
            std::fs::create_dir_all(&workdir).unwrap();
            let runs_dir = tmp.path().join("runs");
            Self {
                tmp,
                workdir,
                runs_dir,
            }
        }

        fn project(&self) -> PathBuf {
            self.tmp.path().join("project")
        }

        fn write(&self, rel: &str, content: &str) {
            let p = self.tmp.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        }

        fn deps(&self, llm: Arc<ScriptedLlm>) -> XllmDeps {
            XllmDeps::default()
                .with_llm(llm)
                .with_lock_dir(self.tmp.path().join("locks"))
        }

        fn overrides(&self) -> TaskOverrides {
            TaskOverrides {
                runs_dir: Some(self.runs_dir.clone()),
                ..Default::default()
            }
        }

        fn store(&self) -> RunStore {
            RunStore::disk(self.runs_dir.clone())
        }

        async fn run(
            &self,
            input: TaskInput,
            overrides: TaskOverrides,
            llm: Arc<ScriptedLlm>,
        ) -> Result<RunOutcome, XllmError> {
            let deps = self.deps(llm);
            let prepared = XllmTask::prepare(&self.workdir, input, overrides, &deps).await?;
            let mut run = XllmRun::start(prepared, deps).await?;
            run.execute().await
        }
    }

    fn system_text(req: &SeenRequest) -> String {
        req.messages
            .iter()
            .find(|m| m.role == AiRole::System)
            .map(|m| m.text_content())
            .unwrap_or_default()
    }

    fn user_text(req: &SeenRequest) -> String {
        req.messages
            .iter()
            .filter(|m| m.role == AiRole::User)
            .map(|m| m.text_content())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn pos(hay: &str, needle: &str) -> usize {
        hay.find(needle)
            .unwrap_or_else(|| panic!("`{needle}` not found in:\n{hay}"))
    }

    const PARENT_CONFIG: &str = r#"
model: llm.chat
max_tool_iterations: 3
prompt:
  select: review
  groups:
    checkpr: "./checkpr.yaml"
    review:
      default_user: |
        Review the code in {{runtime.cwd}}.
      sections:
        role:
          text: You are a code reviewer.
        contexts:
          text: "Project: {{env.XLLM_TEST_PROJECT}}. Cwd: {{runtime.cwd}}."
        rules:
          text: Read before judging.
        cmd_manual:
          text: Prefer rg.
        output_format:
          text: Answer in the report field.
      tools:
        enabled: true
        bash_tools:
          - name: rg
            description: search
            command: rg
            usage: "rg -n <pattern>"
    docs:
      sections:
        role:
          text: You are a docs editor.
  sections:
    "50":
      name: delivery_checklist
      text: Check references.
"#;

    const CHILD_CONFIG: &str = r#"
prompt:
  select: review
  sections:
    rules:
      text: Only report grounded findings.
    "25":
      name: project_conventions
      text: Public API changes need caller checks.
    "50":
      text: ""
    "100":
      text: Report file, evidence, suggestion.
"#;

    const CHECKPR_GROUP: &str = r#"
default_user: Check the git diff.
sections:
  role:
    text: You are a change reviewer.
tools:
  enabled: false
"#;

    #[test]
    fn discovery_walks_up_and_orders_ancestor_first() {
        let env = Env::new();
        env.write("project/.llm_context", "model: a\n");
        env.write("project/src/.llm_context", "model: b\n");
        let found = discover_config_files(&env.workdir);
        assert_eq!(found.len(), 2);
        assert!(found[0].starts_with(env.project()));
        assert!(found[1].starts_with(&env.workdir));
        let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
        assert_eq!(merged.model.as_deref(), Some("b"));
        assert_eq!(merged.files.len(), 2);
    }

    #[test]
    fn section_key_errors_are_diagnosable() {
        let path = Path::new("/tmp/x/.llm_context");
        let err =
            parse_llm_context_file(path, "prompt:\n  sections:\n    rules: a\n    \"30\": b\n")
                .unwrap_err();
        assert!(err.to_string().contains("line 30"), "{err}");
        let err = parse_llm_context_file(path, "prompt:\n  sections:\n    bogus: a\n").unwrap_err();
        assert!(err.to_string().contains("unknown section alias"), "{err}");
        let err = parse_llm_context_file(
            path,
            "prompt:\n  sections:\n    \"25\":\n      name: rules\n      text: x\n",
        )
        .unwrap_err();
        assert!(err.to_string().contains("bound to line 30"), "{err}");
        let err = parse_llm_context_file(path, "prompt:\n  sections:\n    \"0\": a\n").unwrap_err();
        assert!(err.to_string().contains("positive"), "{err}");
        let err = parse_llm_context_file(path, "unknown_field: 1\n").unwrap_err();
        assert!(err.to_string().contains("unknown field"), "{err}");
        let err = parse_llm_context_file(
            path,
            "prompt:\n  mode: custom\n  system: x\n  select: review\n",
        )
        .unwrap_err();
        assert!(err.to_string().contains("custom"), "{err}");
        let err = parse_llm_context_file(
            path,
            "tools:\n  tools:\n    - groupname: bash\n      mcp: x\n",
        )
        .unwrap_err();
        assert!(err.to_string().contains("exactly one"), "{err}");
        assert_eq!(
            parse_llm_context_file(path, "runs_dir: none\n")
                .unwrap()
                .runs_dir,
            Some(RunsDirSetting::Disabled)
        );
    }

    #[tokio::test]
    async fn sections_assemble_by_line_with_inheritance_and_clearing() {
        let env = Env::new();
        env.write("project/.llm_context", PARENT_CONFIG);
        env.write("project/src/.llm_context", CHILD_CONFIG);
        env.write("project/checkpr.yaml", CHECKPR_GROUP);
        std::env::set_var("XLLM_TEST_PROJECT", "demo");
        let llm = ScriptedLlm::new(vec![text("fine")]);
        let outcome = env
            .run(TaskInput::default(), env.overrides(), llm.clone())
            .await
            .unwrap();
        let record = outcome.record().clone();
        assert_eq!(record.status, RunStatus::Completed);
        assert_eq!(record.prompt.group.as_deref(), Some("review"));
        let sys = system_text(&llm.seen()[0]);
        let p_role = pos(&sys, "## role");
        let p_ctx = pos(&sys, "## contexts");
        let p_25 = pos(&sys, "## project_conventions");
        let p_rules = pos(&sys, "## rules");
        let p_cmd = pos(&sys, "## cmd_manual");
        let p_out = pos(&sys, "## output_format");
        let p_proto = pos(&sys, "## runtime_protocol");
        assert!(
            p_role < p_ctx
                && p_ctx < p_25
                && p_25 < p_rules
                && p_rules < p_cmd
                && p_cmd < p_out
                && p_out < p_proto
        );
        assert!(
            !sys.contains("delivery_checklist"),
            "cleared section must vanish"
        );
        assert!(!sys.contains("Check references"));
        assert!(sys.contains("Only report grounded findings"));
        assert!(
            !sys.contains("Read before judging"),
            "child replaces parent text"
        );
        assert!(sys.contains("Report file, evidence, suggestion"));
        assert!(
            !sys.contains("Answer in the report field"),
            "100 == output_format"
        );
        assert!(sys.contains("Project: demo."));
        assert!(sys.contains(&format!("Cwd: {}", record.workdir)));
        // contexts 的 cwd 已由模板呈现，系统不重复追加；时间仍追加。
        assert!(!sys.contains("Working directory:"));
        assert!(sys.contains("Current time:"));
        // exec 启用：命令手册出现；rules 列出工具。
        assert!(sys.contains("rg -n <pattern>"));
        assert!(sys.contains("Native tools available"));
        assert!(sys.contains(TOOL_SHELL));
        // 组默认任务进入 user。
        let user = user_text(&llm.seen()[0]);
        assert!(user.contains(&format!("Review the code in {}", record.workdir)));
        assert_eq!(record.input.request_source, "group_default");
        assert_eq!(record.config.limits.max_tool_iterations, 3);
        assert!(record
            .prompt
            .template_vars
            .contains_key("env.XLLM_TEST_PROJECT"));
        assert!(record.config.tools.enabled);
        assert_eq!(record.config.tools.native.len(), 7);
    }

    #[tokio::test]
    async fn web_search_reaches_the_provider_and_the_prompt() {
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![text("ok"), text("ok")]);
        let rec = env
            .run(
                TaskInput::question("q"),
                TaskOverrides {
                    web_search: true,
                    ..env.overrides()
                },
                llm.clone(),
            )
            .await
            .unwrap()
            .record()
            .clone();
        assert!(rec.config.web_search);
        assert_eq!(rec.config.sources.get("web_search").map(String::as_str), Some("cli"));
        assert_eq!(llm.seen()[0].provider_options, Some(json!({"web_search": true})));
        assert!(system_text(&llm.seen()[0]).contains(WEB_SEARCH_CAPABILITY));
        // A custom system prompt keeps the capabilities line.
        let rec = env
            .run(
                TaskInput::question("q"),
                TaskOverrides {
                    web_search: true,
                    system: Some("Answer briefly.".into()),
                    ..env.overrides()
                },
                llm.clone(),
            )
            .await
            .unwrap()
            .record()
            .clone();
        assert!(rec.config.web_search);
        assert!(system_text(&llm.seen()[1]).contains(WEB_SEARCH_CAPABILITY));

        let off = ScriptedLlm::new(vec![text("ok")]);
        env.run(TaskInput::question("q"), env.overrides(), off.clone())
            .await
            .unwrap();
        assert_eq!(off.seen()[0].provider_options, None);
        assert!(!system_text(&off.seen()[0]).contains(WEB_SEARCH_CAPABILITY));

        // Only AICC searches, and a run cannot both enable and disable it.
        let err = env
            .run(
                TaskInput::question("q"),
                TaskOverrides {
                    web_search: true,
                    provider: Some(ProviderKind::Openai),
                    model: Some("gpt-test".into()),
                    ..env.overrides()
                },
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, XllmError::Capability(_)), "{err}");
        let err = env
            .run(
                TaskInput::question("q"),
                TaskOverrides {
                    web_search: true,
                    disable_capabilities: vec!["web_search".into()],
                    ..env.overrides()
                },
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, XllmError::Input(_)), "{err}");
    }

    #[tokio::test]
    async fn select_switches_group_and_external_group_is_expanded() {
        let env = Env::new();
        env.write("project/.llm_context", PARENT_CONFIG);
        env.write("project/src/.llm_context", CHILD_CONFIG);
        env.write("project/checkpr.yaml", CHECKPR_GROUP);
        std::env::set_var("XLLM_TEST_PROJECT", "demo");
        let llm = ScriptedLlm::new(vec![text("ok")]);
        let overrides = TaskOverrides {
            select: Some("checkpr".into()),
            ..env.overrides()
        };
        let outcome = env
            .run(TaskInput::default(), overrides, llm.clone())
            .await
            .unwrap();
        let rec = outcome.record();
        assert_eq!(rec.prompt.group.as_deref(), Some("checkpr"));
        let sys = system_text(&llm.seen()[0]);
        assert!(sys.contains("You are a change reviewer"));
        assert!(
            !sys.contains("You are a code reviewer"),
            "no text from unselected group"
        );
        assert!(
            sys.contains("Only report grounded findings"),
            "directory-level sections still apply"
        );
        assert!(!rec.config.tools.enabled, "external group disables tools");
        assert!(sys.contains("no tools or actions can be called"));
        assert!(!sys.contains("## cmd_manual"));
        assert!(user_text(&llm.seen()[0]).contains("Check the git diff"));

        // 不存在的组
        let err = XllmTask::prepare(
            &env.workdir,
            TaskInput::default(),
            TaskOverrides {
                select: Some("nope".into()),
                ..env.overrides()
            },
            &env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("does not exist"), "{err}");
        assert!(err.to_string().contains("checkpr"), "{err}");
    }

    #[tokio::test]
    async fn custom_system_overrides_groups_but_keeps_protocol_and_capabilities() {
        let env = Env::new();
        env.write("project/.llm_context", PARENT_CONFIG);
        env.write("project/checkpr.yaml", CHECKPR_GROUP);
        std::env::set_var("XLLM_TEST_PROJECT", "demo");
        let llm = ScriptedLlm::new(vec![text("ok")]);
        let overrides = TaskOverrides {
            system: Some("You are a log analyst in {{runtime.cwd}}.".into()),
            tools: Some(false),
            ..env.overrides()
        };
        let outcome = env
            .run(TaskInput::question("explain"), overrides, llm.clone())
            .await
            .unwrap();
        let rec = outcome.record();
        assert_eq!(rec.prompt.mode, PromptMode::Custom);
        assert!(rec.prompt.group.is_none());
        let sys = system_text(&llm.seen()[0]);
        assert!(sys.starts_with("You are a log analyst in"));
        assert!(!sys.contains("## role"));
        assert!(sys.contains("## runtime_protocol"));
        assert!(sys.contains("no tools or actions"));
        assert!(!rec.config.tools.enabled, "--no-tools beats group enabled");
    }

    #[tokio::test]
    async fn template_errors_are_reported_before_any_model_call() {
        let env = Env::new();
        env.write(
            "project/.llm_context",
            "prompt:\n  sections:\n    role:\n      text: \"{{env.XLLM_DEFINITELY_MISSING}}\"\n",
        );
        std::env::remove_var("XLLM_DEFINITELY_MISSING");
        let llm = ScriptedLlm::new(vec![text("ok")]);
        let err = env
            .run(TaskInput::question("q"), env.overrides(), llm.clone())
            .await
            .unwrap_err();
        assert!(matches!(err, XllmError::Template { .. }), "{err}");
        assert!(err.to_string().contains("XLLM_DEFINITELY_MISSING"));
        assert_eq!(llm.calls(), 0);
        assert!(
            list_runs(&env.store(), None, 10).unwrap().is_empty(),
            "no run created"
        );

        let tenv = TemplateEnv::for_new_run(&RuntimeInfo {
            cwd: "/w".into(),
            ..Default::default()
        });
        assert_eq!(tenv.render("a \\{{b}} c", "t").unwrap(), "a {{b}} c");
        assert_eq!(tenv.render("cwd={{ runtime.cwd }}", "t").unwrap(), "cwd=/w");
        assert!(tenv.render("{{runtime.nope}}", "t").is_err());
        assert!(tenv.render("{{bad", "t").is_err());
    }

    #[tokio::test]
    async fn tools_priority_group_then_prompt_tools_then_cli() {
        let env = Env::new();
        env.write("project/.llm_context", PARENT_CONFIG);
        env.write("project/checkpr.yaml", CHECKPR_GROUP);
        env.write(
            "project/src/.llm_context",
            "prompt:\n  select: review\n  tools:\n    tools: []\n",
        );
        std::env::set_var("XLLM_TEST_PROJECT", "demo");
        // 显式空列表：启用但没有工具。
        let llm = ScriptedLlm::new(vec![text("ok")]);
        let rec = env
            .run(TaskInput::question("q"), env.overrides(), llm.clone())
            .await
            .unwrap()
            .record()
            .clone();
        assert!(rec.config.tools.enabled);
        assert!(rec.config.tools.native.is_empty());
        assert!(!rec.config.tools.exec_enabled);
        assert_eq!(
            rec.config.tools.sources.get("tools").map(String::as_str),
            Some(rec.config.config_files[1].as_str())
        );
        assert!(!llm.seen()[0].allow_tool_calls);

        // 默认关闭：没有任何配置时不主动调用工具。
        let env2 = Env::new();
        let llm2 = ScriptedLlm::new(vec![text("ok")]);
        let rec2 = env2
            .run(TaskInput::question("q"), env2.overrides(), llm2.clone())
            .await
            .unwrap()
            .record()
            .clone();
        assert!(!rec2.config.tools.enabled);
        assert!(llm2.seen()[0].tool_names.is_empty());

        // --tools 且未配置列表 → 默认 bash 组。
        let llm3 = ScriptedLlm::new(vec![text("ok")]);
        let rec3 = env2
            .run(
                TaskInput::question("q"),
                TaskOverrides {
                    tools: Some(true),
                    ..env2.overrides()
                },
                llm3.clone(),
            )
            .await
            .unwrap()
            .record()
            .clone();
        let mut names = rec3.config.tools.all_names();
        names.sort();
        assert_eq!(
            names,
            vec![
                "cancel_task",
                "edit_file",
                "get_task_state",
                "read_file",
                "shell",
                "wait_task",
                "write_file"
            ]
        );
        assert_eq!(llm3.seen()[0].tool_names.len(), 7);
        assert!(llm3.seen()[0].allow_tool_calls);

        // function_call + tools2actions → 配置不匹配。
        let env3 = Env::new();
        env3.write(
            "project/.llm_context",
            "tools:\n  enabled: true\n  tools2actions: true\n",
        );
        let err = env3
            .run(
                TaskInput::question("q"),
                env3.overrides(),
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, XllmError::Capability(_)), "{err}");
        // 未知工具组 / 未知具名工具
        let env4 = Env::new();
        env4.write(
            "project/.llm_context",
            "tools:\n  enabled: true\n  tools:\n    - groupname: nope\n",
        );
        let err = env4
            .run(
                TaskInput::question("q"),
                env4.overrides(),
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("unknown builtin tool group `nope`"),
            "{err}"
        );
        env4.write(
            "project/.llm_context",
            "tools:\n  enabled: true\n  tools:\n    - name: sendmsg\n",
        );
        let err = env4
            .run(
                TaskInput::question("q"),
                env4.overrides(),
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("sendmsg"), "{err}");
    }

    #[test]
    fn action_parser_handles_dynamic_tags_and_terminal_report() {
        let tools = vec![
            ResolvedTool {
                name: TOOL_SHELL.into(),
                description: "".into(),
                args_schema: json!({"type":"object","properties":{"command":{"type":"string"}},"required":["command"]}),
                source: "t".into(),
            },
            ResolvedTool {
                name: "write_file".into(),
                description: "".into(),
                args_schema: json!({"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]}),
                source: "t".into(),
            },
            ResolvedTool {
                name: "edit_file".into(),
                description: "".into(),
                args_schema: json!({"type":"object","properties":{"path":{"type":"string"},"old_string":{"type":"string"},"new_string":{"type":"string"}},"required":["path","old_string","new_string"]}),
                source: "t".into(),
            },
            ResolvedTool {
                name: "mytool".into(),
                description: "".into(),
                args_schema: json!({"type":"object","properties":{"foo":{"type":"integer"},"bar":{"type":"string"},"opts":{"type":"object"}}}),
                source: "t".into(),
            },
        ];
        let parser = XllmActionParser::new(&tools);
        let xml = r#"```xml
<response>
  <intent>plan</intent>
  <actions>
    <shell><![CDATA[ls -la && echo "<done>"]]></shell>
    <write_file path="a.txt"><![CDATA[hi
there]]></write_file>
    <edit_file path="x.rs"><old_string><![CDATA[a]]></old_string><new_string>b &amp; c</new_string></edit_file>
    <mytool foo="7" bar="x"><![CDATA[{"opts":{"k":1}}]]></mytool>
    <mytool foo="8"><opts><![CDATA[{"k":2}]]></opts></mytool>
  </actions>
</response>
```"#;
        let r = parser.parse(&AiResponse::text(xml)).unwrap();
        assert_eq!(r.do_actions.len(), 5);
        assert_eq!(r.do_actions[0].name, TOOL_SHELL);
        assert_eq!(
            r.do_actions[0].args["command"],
            json!("ls -la && echo \"<done>\"")
        );
        assert_eq!(r.do_actions[1].args["path"], json!("a.txt"));
        assert_eq!(r.do_actions[1].args["content"], json!("hi\nthere"));
        assert_eq!(r.do_actions[2].args["old_string"], json!("a"));
        assert_eq!(r.do_actions[2].args["new_string"], json!("b & c"));
        assert_eq!(r.do_actions[3].args["foo"], json!(7));
        assert_eq!(r.do_actions[3].args["opts"], json!({"k":1}));
        assert_eq!(r.do_actions[4].args["opts"], json!({"k":2}));
        assert_eq!(r.thought.as_deref(), Some("plan"));
        assert!(r.next_behavior.is_none());
        assert!(r.self_report.is_none());
        // Legacy alias: `<thinking>` still parses as the step intent.
        let legacy = parser
            .parse(&AiResponse::text(
                "<response><thinking>old</thinking><actions><shell>ls</shell></actions></response>",
            ))
            .unwrap();
        assert_eq!(legacy.thought.as_deref(), Some("old"));

        let done = parser
            .parse(&AiResponse::text(
                r#"<response><report end="true"><![CDATA[final <answer>]]></report></response>"#,
            ))
            .unwrap();
        assert!(done.do_actions.is_empty());
        assert_eq!(done.self_report.as_deref(), Some("final <answer>"));
        assert!(done.next_behavior.is_none());
        assert!(done.report_end);

        // 未知标签仍生成调用（由 ToolManager 报 not available）。
        let unk = parser
            .parse(&AiResponse::text(
                "<response><actions><nope x=\"1\"/></actions></response>",
            ))
            .unwrap();
        assert_eq!(unk.do_actions[0].name, "nope");
        assert!(parser.parse(&AiResponse::text("   ")).is_err());
    }

    #[test]
    fn host_final_report_requires_host_recovery() {
        let mut record = RunRecord::synthetic("report-run", Path::new("/tmp"), RunStatus::Paused);
        assert!(ensure_host_report_not_pending(&record).is_ok());
        record.host = Some(HostRunInfo {
            assembled_by: "libopendan".into(),
            session_id: Some("session".into()),
            runtime_kind: None,
            runtime_id: None,
            env_check: Value::Null,
            extra: json!({"reports": [{"id": "first", "is_end": false}]}),
        });
        assert!(ensure_host_report_not_pending(&record).is_ok());
        record.host.as_mut().unwrap().extra["reports"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "final", "is_end": true}));
        assert!(matches!(
            ensure_host_report_not_pending(&record),
            Err(XllmError::NotResumable { .. })
        ));
    }

    #[test]
    fn a_node_runtime_session_without_path_layers_recovers() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join(".runtime").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let manifest = json!({"entries": {}, "tool_plan": null});
        std::fs::write(bin.join(".manifest.json"), manifest.to_string()).unwrap();
        let mut record = RunRecord::synthetic("node-run", tmp.path(), RunStatus::Paused);
        let check = |path_prefix: Vec<PathBuf>| {
            json!({
                "runtime": record.config.runtime_descriptor,
                "env": {},
                "env_refs": [],
                "path_prefix": path_prefix,
                "bin_dir": bin,
                "bin_manifest": manifest,
            })
        };
        let host = |env_check: Value| HostRunInfo {
            assembled_by: "libopendan".into(),
            session_id: Some("session".into()),
            runtime_kind: Some("remote_node".into()),
            runtime_id: Some("host".into()),
            env_check,
            extra: Value::Null,
        };
        let open = || RuntimeOpenCtx::new(tmp.path(), "node-run", LoopModel::FunctionCall);

        record.host = Some(host(check(Vec::new())));
        let mut opened = open();
        restore_host_environment(&record, &mut opened).unwrap();
        assert!(opened.path_prefix.is_empty());

        // With PATH layers the overlay must still come first.
        let other = tmp.path().join("tools");
        std::fs::create_dir_all(&other).unwrap();
        record.host = Some(host(check(vec![other.clone(), bin.clone()])));
        assert!(matches!(
            restore_host_environment(&record, &mut open()),
            Err(XllmError::RecoveryBlocked(_))
        ));
        record.host = Some(host(check(vec![bin.clone(), other])));
        restore_host_environment(&record, &mut open()).unwrap();

        // A program entry is held to its recorded length and mtime.
        std::fs::write(bin.join("agent-session.exe"), b"program").unwrap();
        let stamp = session_program_stamp(&bin.join("agent-session.exe")).unwrap();
        let manifest = json!({"entries": {}, "programs": {"agent-session.exe": stamp}, "tool_plan": null});
        std::fs::write(bin.join(".manifest.json"), manifest.to_string()).unwrap();
        let mut env_check = check(Vec::new());
        env_check["bin_manifest"] = manifest;
        record.host = Some(host(env_check));
        restore_host_environment(&record, &mut open()).unwrap();
        std::fs::write(bin.join("agent-session.exe"), b"another program").unwrap();
        assert!(matches!(
            restore_host_environment(&record, &mut open()),
            Err(XllmError::RecoveryBlocked(_))
        ));
    }

    #[tokio::test]
    async fn hosted_sections_can_be_disabled() {
        let env = Env::new();
        let cfg = json!({"tools": {"enabled": true}});
        for bits in 0..8u8 {
            let sections = HostPromptSections {
                capabilities: bits & 1 != 0,
                cmd_manual: bits & 2 != 0,
                runtime_protocol: bits & 4 != 0,
            };
            let mut deps = env.deps(ScriptedLlm::new(vec![]));
            deps.host_prompt_sections = sections;
            let hosted =
                XllmTask::prepare_hosted(&env.workdir, &cfg, "session.json", "HOST TEXT", &deps)
                    .await
                    .unwrap();
            let system = &hosted.prompt.system_prompt;
            assert!(system.starts_with("HOST TEXT"), "{system}");
            assert_eq!(system.contains("## capabilities"), sections.capabilities, "{system}");
            assert_eq!(system.contains("## cmd_manual"), sections.cmd_manual, "{system}");
            assert_eq!(
                system.contains("## runtime_protocol"),
                sections.runtime_protocol,
                "{system}"
            );
            // Recorded for diagnosis either way.
            assert!(!hosted.prompt.runtime_protocol.is_empty());
            if bits == 0 {
                assert_eq!(system, "HOST TEXT\n");
            }
        }
        // The behavior loop's reply shape lives in the runtime protocol.
        let mut deps = env.deps(ScriptedLlm::new(vec![]));
        deps.host_prompt_sections = HostPromptSections::NONE;
        let err = XllmTask::prepare_hosted(
            &env.workdir,
            &json!({"loop_model": "behavior"}),
            "session.json",
            "",
            &deps,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, XllmError::Capability(_)), "{err}");
    }

    #[tokio::test]
    async fn a_hosted_json_schema_is_a_reply_contract() {
        let env = Env::new();
        let deps = env.deps(ScriptedLlm::new(vec![]));
        let schema = json!({"type": "object", "required": ["reply"], "properties": {"reply": {"type": "string"}}});
        let hosted = XllmTask::prepare_hosted(
            &env.workdir,
            &json!({"tools": {"enabled": true}, "json_schema": schema}),
            "session.json",
            "",
            &deps,
        )
        .await
        .unwrap();
        assert!(hosted.config.json);
        assert_eq!(hosted.config.json_schema.as_ref(), Some(&schema));
        assert!(hosted.prompt.runtime_protocol.contains("exactly one valid JSON value"));
        let req = hosted.build_request(
            json!({"kind": "one_shot", "id": "t"}),
            "trace",
            "objective",
            "",
            Vec::new(),
        );
        assert_eq!(
            req.output,
            OutputSpec::Json {
                schema: Some(schema),
                strict: true,
                max_repairs: Some(1)
            }
        );
        // A plain hosted run stays text; a behavior loop cannot take JSON.
        let plain = XllmTask::prepare_hosted(&env.workdir, &json!({}), "s.json", "", &deps)
            .await
            .unwrap();
        assert!(!plain.config.json);
        assert!(XllmTask::prepare_hosted(
            &env.workdir,
            &json!({"loop_model": "behavior", "json": true}),
            "s.json",
            "",
            &deps
        )
        .await
        .is_err());
        // The `.llm_context` file keys are validated.
        assert!(XllmTask::prepare_hosted(
            &env.workdir,
            &json!({"json_schema": "not a schema"}),
            "s.json",
            "",
            &deps
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn hosted_report_placeholder_preserves_schema_and_rejects_submission() {
        let env = Env::new();
        let deps = env.deps(ScriptedLlm::new(vec![]));
        let mut record = RunRecord::synthetic("host-report", &env.workdir, RunStatus::Paused);
        let schema = json!({"type":"object", "properties":{"report":{"type":"string"}}});
        record.config.tools.native.push(ResolvedTool {
            name: "report".into(),
            description: "Submit to the Session host".into(),
            args_schema: schema.clone(),
            source: "name:report".into(),
        });
        assert!(!restore_host_report_tool(&record, &deps)
            .host_tools
            .contains_key("report"));
        record.host = Some(HostRunInfo {
            assembled_by: "libopendan".into(),
            session_id: Some("session".into()),
            runtime_kind: None,
            runtime_id: None,
            env_check: Value::Null,
            extra: Value::Null,
        });
        let restored = restore_host_report_tool(&record, &deps);
        let tool = restored.host_tools.get("report").unwrap();
        assert_eq!(tool.spec().args_schema, schema);
        let ctx = SessionRuntimeContext {
            trace_id: "test".into(),
            agent_name: "test".into(),
            behavior: "test".into(),
            tool_call_index: 0,
            wakeup_id: "test".into(),
            session_id: "session".into(),
            read_token_limit: 0,
        };
        let error = tool
            .call(&ctx, json!({"report":"final", "is_end":true}))
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("requires the Session host executor"));
        assert!(record.host.as_ref().unwrap().extra.is_null());
        assert!(deps.host_tools.is_empty());
    }

    #[test]
    fn behavior_report_end_protocol_rejects_ambiguous_decisions() {
        let parser = XllmActionParser::default();
        for xml in [
            r#"<response><report>progress</report></response>"#,
            r#"<response><report end="false">progress</report></response>"#,
            r#"<response><report end="false">progress</report><next_behavior>CHECK</next_behavior></response>"#,
            r#"<response><report>progress</report><next_behavior>WAIT_USER_MSG</next_behavior></response>"#,
        ] {
            let parsed = parser.parse(&AiResponse::text(xml)).unwrap();
            assert!(!parsed.report_end, "{xml}");
            assert_eq!(parsed.self_report.as_deref(), Some("progress"));
        }
        let parsed = parser.parse(&AiResponse::text(
            r#"<response><actions/><report end="true">final</report><artifacts>["out.txt"]</artifacts><result>{"ok":true}</result></response>"#,
        )).unwrap();
        assert!(parsed.report_end);
        assert!(parsed.next_behavior.is_none());
        assert_eq!(
            parsed.report_result,
            Some(json!({"ok": true, "artifacts": ["out.txt"]}))
        );
        assert_eq!(report_artifacts(parsed.report_result.as_ref()), vec!["out.txt"]);
        for xml in [
            r#"<response><report end="true">final</report><actions><shell>echo side-effect</shell></actions></response>"#,
            r#"<response><report end="true">final</report><next_behavior>CHECK</next_behavior></response>"#,
            r#"<response><report end="true">final</report><next_behavior>WAIT_USER_MSG</next_behavior></response>"#,
            r#"<response><report end="true"> </report></response>"#,
            r#"<response><report end="TRUE">final</report></response>"#,
            r#"<response><report end=" true ">final</report></response>"#,
            r#"<response><report end="yes">final</report></response>"#,
            r#"<response><report end="false" end="true">final</report></response>"#,
            r#"<response><report>first</report><report>second</report></response>"#,
            r#"<response><report>progress</report><next_behavior>END</next_behavior></response>"#,
            r#"<response><report>progress</report><next_behavior>done</next_behavior></response>"#,
            r#"<response><artifacts>[]</artifacts></response>"#,
            r#"<response><result>null</result></response>"#,
            r#"<response><report>progress</report><artifacts>{}</artifacts></response>"#,
            r#"<response><report>progress</report><result>invalid</result></response>"#,
            r#"<response><report>progress</report><result>1</result><result>2</result></response>"#,
        ] {
            assert!(parser.parse(&AiResponse::text(xml)).is_err(), "{xml}");
        }
        let native = AiToolCall {
            name: "shell".into(),
            args: HashMap::from([("command".into(), json!("echo side-effect"))]),
            call_id: "native-1".into(),
        };
        let conflict = AiResponse::from_parts(
            Some(r#"<response><report end="true">final</report></response>"#.into()),
            vec![native.clone()],
            vec![],
        );
        assert!(parser.parse(&conflict).is_err());
        let native_only = AiResponse::from_parts(None, vec![native], vec![]);
        assert_eq!(parser.parse(&native_only).unwrap().do_actions.len(), 1);
    }

    #[test]
    fn action_usage_and_parser_agree_on_raw_body_values() {
        let tool = ResolvedTool {
            name: "read_file".into(),
            description: "Read a file".into(),
            args_schema: json!({
                "type": "object",
                "properties": {"path": {"type": "string", "description": "File path"}},
                "required": ["path"]
            }),
            source: "test".into(),
        };
        let parser = XllmActionParser::new(&[tool.clone()]);
        for action in [
            r#"<read_file path="fixture.txt"><![CDATA[]]></read_file>"#,
            r#"<read_file path="fixture.txt"><![CDATA[   ]]></read_file>"#,
            r#"<read_file path="fixture.txt"/>"#,
            "<read_file><![CDATA[fixture.txt]]></read_file>",
            "<read_file><path>fixture.txt</path></read_file>",
        ] {
            let response =
                AiResponse::text(format!("<response><actions>{action}</actions></response>"));
            let parsed = parser.parse(&response).unwrap();
            assert_eq!(
                parsed.do_actions[0].args["path"],
                json!("fixture.txt"),
                "{action}"
            );
        }
        let usage = render_action_usage(&tool);
        let example = usage.lines().next().unwrap().strip_prefix("- ").unwrap();
        assert!(example.contains("<![CDATA[<path value>]]>"), "{usage}");
        let response = AiResponse::text(format!(
            "<response><actions>{}</actions></response>",
            example.replace("<path value>", "fixture.txt")
        ));
        assert_eq!(
            parser.parse(&response).unwrap().do_actions[0].args["path"],
            json!("fixture.txt")
        );

        let parser = XllmActionParser::new(&[ResolvedTool {
            name: "write_file".into(),
            args_schema: json!({
                "type": "object",
                "properties": {"path": {"type": "string"}, "content": {"type": "string"}},
                "required": ["path", "content"]
            }),
            ..tool
        }]);
        for content in ["", "   ", "path: fixture.txt"] {
            let response = AiResponse::text(format!(
                r#"<response><actions><write_file path="out.txt"><![CDATA[{content}]]></write_file></actions></response>"#
            ));
            let parsed = parser.parse(&response).unwrap();
            assert_eq!(parsed.do_actions[0].args["content"], json!(content));
        }
    }

    #[test]
    fn result_extraction_json_xml_and_errors() {
        let fmt = ResultFormat::parse("result.report").unwrap();
        let v = extract_result(r#"{"report":"评审结论","n":1}"#, &fmt).unwrap();
        assert_eq!(
            v,
            ExtractedValue::Text {
                text: "评审结论".into()
            }
        );
        let v = extract_result("```json\n{\"report\": {\"a\": [1,2]}}\n```", &fmt).unwrap();
        assert_eq!(
            v,
            ExtractedValue::Json {
                value: json!({"a":[1,2]})
            }
        );
        let err = extract_result(r#"{"other":1}"#, &fmt).unwrap_err();
        assert!(err.to_string().contains("missing"), "{err}");
        let xml =
            "<response><intent>t</intent><report><![CDATA[done & dusted]]></report></response>";
        let v = extract_result(xml, &fmt).unwrap();
        assert_eq!(
            v,
            ExtractedValue::Text {
                text: "done & dusted".into()
            }
        );
        let v = extract_result("<r><report><a>1</a><b>2</b></report></r>", &fmt).unwrap();
        assert!(matches!(v, ExtractedValue::Xml { .. }));
        let err = extract_result("<r><report>1</report><report>2</report></r>", &fmt).unwrap_err();
        assert!(err.to_string().contains("matches 2"), "{err}");
        let err = extract_result("plain text", &fmt).unwrap_err();
        assert!(err.to_string().contains("neither JSON nor XML"), "{err}");
        let nested = ResultFormat::parse("result.a.b").unwrap();
        assert_eq!(
            extract_result(r#"{"a":{"b":"x"}}"#, &nested).unwrap(),
            ExtractedValue::Text { text: "x".into() }
        );
        assert!(ResultFormat::parse("bogus").is_err());
        assert_eq!(
            extract_result("anything", &ResultFormat::Raw).unwrap(),
            ExtractedValue::Text {
                text: "anything".into()
            }
        );
        assert!(ExtractedValue::Text {
            text: "{\"a\":1}".into()
        }
        .as_json()
        .is_ok());
        assert!(ExtractedValue::Text {
            text: "nope".into()
        }
        .as_json()
        .is_err());
    }

    #[tokio::test]
    async fn run_persists_record_and_materials_in_order() {
        let env = Env::new();
        env.write("project/src/notes.txt", "line one\nline two\n");
        let llm = ScriptedLlm::new(vec![text("the answer")]);
        let input = TaskInput {
            user: Some("summarize".into()),
            attachments: vec![Attachment::File {
                path: PathBuf::from("notes.txt"),
            }],
            stdin: Some("piped material".into()),
            structured: None,
            base_dir: Some(env.workdir.clone()),
        };
        let outcome = env.run(input, env.overrides(), llm.clone()).await.unwrap();
        let rec = outcome.record().clone();
        assert_eq!(rec.status, RunStatus::Completed);
        assert_eq!(rec.result.as_ref().unwrap().raw, "the answer");
        assert_eq!(
            rec.result.as_ref().unwrap().extracted,
            Some(ExtractedValue::Text {
                text: "the answer".into()
            })
        );
        assert_eq!(rec.input.request_source, "explicit");
        assert_eq!(rec.input.stdin_role.as_deref(), Some("material"));
        assert_eq!(rec.input.attachments[0].label, "notes.txt");
        assert!(rec.input.attachments[0].sha256.is_some());
        let user = user_text(&llm.seen()[0]);
        let p_req = pos(&user, "summarize");
        let p_mat = pos(&user, "<material name=\"notes.txt\">");
        let p_stdin = pos(&user, "<stdin>");
        assert!(p_req < p_mat && p_mat < p_stdin);
        assert!(user.contains("line two"));
        assert!(user.contains("piped material"));

        // 磁盘记录 + 列表 + 状态
        let store = env.store();
        let on_disk = store.read_record(&rec.run_id).unwrap();
        assert_eq!(on_disk.status, RunStatus::Completed);
        assert!(
            on_disk.pending_input.is_none(),
            "pending input cleared after first snapshot"
        );
        assert!(store.list_snapshots(&rec.run_id).unwrap().len() >= 2);
        let listed = list_runs(&store, Some(&env.workdir), 20).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].is_terminal && !listed[0].resumable);
        assert!(list_runs(&store, Some(&env.project()), 20)
            .unwrap()
            .is_empty());
        let (_, summary) = load_run(&store, &rec.run_id).unwrap();
        let view = build_result_view(&on_disk, &summary, None);
        assert_eq!(view.answer, Some(Value::String("the answer".into())));
        assert!(view.resume_command.is_none());
        assert_eq!(
            export_result(&on_disk, Some(&ResultFormat::Raw))
                .unwrap()
                .to_output_text(),
            "the answer"
        );
        assert!(store.read_record("missing").is_err());
    }

    #[tokio::test]
    async fn stdin_becomes_request_when_nothing_else_and_empty_pipe_fails() {
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![text("ok")]);
        let rec = env
            .run(
                TaskInput {
                    stdin: Some("explain event-driven\n".into()),
                    ..Default::default()
                },
                env.overrides(),
                llm.clone(),
            )
            .await
            .unwrap()
            .record()
            .clone();
        assert_eq!(rec.input.request_source, "stdin");
        assert_eq!(rec.input.request.as_deref(), Some("explain event-driven"));
        assert!(!user_text(&llm.seen()[0]).contains("<stdin>"));

        let err = env
            .run(
                TaskInput {
                    user: Some("q".into()),
                    stdin: Some("   \n".into()),
                    ..Default::default()
                },
                env.overrides(),
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, XllmError::Input(_)), "{err}");
        let err = env
            .run(
                TaskInput::default(),
                env.overrides(),
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("no task request"), "{err}");
        let err = env
            .run(
                TaskInput::default().with_file("nope.txt"),
                env.overrides(),
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("attachments were given without a task request"),
            "{err}"
        );
        let err = env
            .run(
                TaskInput::question("q").with_file("nope.txt"),
                env.overrides(),
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("nope.txt"), "{err}");
    }

    #[tokio::test]
    async fn rpc_http_timeout_pauses_without_retry_and_preserves_details() {
        for (status, reason) in [(504, "Gateway Timeout"), (408, "Request Timeout")] {
            let env = Env::new();
            let upstream_reason = "response head timeout after 60000ms";
            let message = format!("rpc call error: HTTP {status} {reason}: {upstream_reason}");
            let err = provider_error_from_rpc(
                "aicc helper.llm_chat failed",
                RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(
                    "http_error",
                    message.clone(),
                    Some(json!({"status": status})),
                )),
            );
            let llm = ScriptedLlm::new(vec![Err(err), text("must not retry automatically")]);
            let outcome = env
                .run(
                    TaskInput::question("read this PDF"),
                    env.overrides(),
                    llm.clone(),
                )
                .await
                .unwrap();
            assert!(matches!(outcome, RunOutcome::Paused(_)));
            let record = outcome.record().last_error.as_ref().unwrap();
            assert!(record.recoverable);
            assert_eq!(record.kind, "provider_transient");
            assert!(record.message.contains("aicc helper.llm_chat failed"));
            assert!(record.message.contains(&message));
            assert_eq!(llm.calls(), 1);
        }
    }

    #[test]
    fn rpc_http_timeout_does_not_reclassify_unrelated_errors() {
        for (code, data) in [
            ("http_error", Some(json!({"status": 500}))),
            ("http_error", None),
            ("other_error", Some(json!({"status": 504}))),
        ] {
            let err = provider_error_from_rpc(
                "aicc helper.llm_chat failed",
                RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(code, "upstream failed", data)),
            );
            assert!(matches!(
                err,
                LLMComputeError::Provider {
                    failure: ProviderFailure::Unknown,
                    ..
                }
            ));
        }
    }

    /// The same AICC error both as a kRPC error and as a failed response.
    async fn aicc_error_both_ways(error: AiccError) -> [LLMComputeError; 2] {
        let rpc_error =
            provider_error_from_rpc("aicc helper.llm_chat failed", error.to_krpc_error());
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let mut response = aicc_success_response();
        response.status = AiMethodStatus::Failed;
        response.message = None;
        response.error = Some(error);
        let client = AiccClient::new_in_process(Box::new(RecordingAicc {
            calls: calls.clone(),
            response,
            route: None,
        }));
        let response_error =
            AiccLlmClient::infer_with_client(&client, aicc_inference_request("llm.chat"))
                .await
                .unwrap_err();
        assert_eq!(calls.lock().unwrap().len(), 1);
        [rpc_error, response_error]
    }

    #[tokio::test]
    async fn aicc_retriable_flag_decides_recoverable_in_rpc_and_failed_responses() {
        for (code, status, retriable, recoverable) in [
            (AiccErrorCode::Timeout, 504, true, true),
            (AiccErrorCode::Timeout, 504, false, true),
            (AiccErrorCode::ProviderError, 504, true, true),
            (AiccErrorCode::ProviderError, 502, true, true),
            (AiccErrorCode::ProviderError, 503, true, true),
            (AiccErrorCode::ProviderError, 503, false, false),
            (AiccErrorCode::ProviderError, 504, false, false),
        ] {
            let message = format!("OpenAI HTTP {status}: server_is_overloaded");
            let mut error = AiccError::new(code, message.clone());
            error.retriable = retriable;
            error.details = Some(json!({"http_status": status, "retry_after_ms": 60000}));
            for error in aicc_error_both_ways(error).await {
                let record = XllmRun::classify_error(&error, &ProviderConfig::default());
                assert_eq!(
                    record.recoverable, recoverable,
                    "{code:?} {status} {retriable}"
                );
                if recoverable {
                    assert_eq!(record.kind, "provider_transient");
                }
                assert!(record.message.contains(&message));
            }
        }
    }

    #[tokio::test]
    async fn aicc_refusals_stay_refused_even_when_marked_retriable() {
        let mut error = AiccError::new(AiccErrorCode::QuotaExhausted, "a usage limit is used up");
        error.retriable = true;
        for error in aicc_error_both_ways(error).await {
            assert!(
                matches!(
                    &error,
                    LLMComputeError::Provider {
                        failure: ProviderFailure::Refused { code },
                        ..
                    } if code == REFUSED_QUOTA_EXHAUSTED
                ),
                "{error:?}"
            );
            let record = XllmRun::classify_error(&error, &ProviderConfig::default());
            assert!(!record.recoverable);
            assert_eq!(record.kind, REFUSED_QUOTA_EXHAUSTED);
        }
    }

    #[tokio::test]
    async fn aicc_routing_and_access_refusals_keep_distinct_recovery_conditions() {
        for (code, reason, hint) in [
            (
                AiccErrorCode::NoCandidateModel,
                REFUSED_NO_CANDIDATE_MODEL,
                "model inventory",
            ),
            (
                AiccErrorCode::UnsupportedOperation,
                REFUSED_UNSUPPORTED_OPERATION,
                "explicitly choose another model",
            ),
            (
                AiccErrorCode::PolicyDenied,
                REFUSED_POLICY_DENIED,
                "permission",
            ),
        ] {
            let mut refusal = AiccError::new(code, "request cannot be served");
            refusal.retriable = true;
            for error in aicc_error_both_ways(refusal).await {
                assert!(
                    matches!(&error, LLMComputeError::Provider {
                        failure: ProviderFailure::Refused { code }, ..
                    } if code == reason),
                    "{error:?}"
                );
                let record = XllmRun::classify_error(&error, &ProviderConfig::default());
                assert!(!record.recoverable, "{reason}");
                assert_eq!(record.kind, reason);
                let condition = record.condition.unwrap();
                assert!(condition.contains(hint), "{reason}: {condition}");
                // AICC never switches models (design/aicc/aicc_router.md §9).
                assert!(!condition.contains("automatic"), "{reason}: {condition}");
            }
            assert!(!is_user_policy_refusal(reason));
        }
        for code in [
            REFUSED_QUOTA_EXHAUSTED,
            REFUSED_CREDIT_INSUFFICIENT,
            REFUSED_RESOURCE_NOT_PERMITTED,
            REFUSED_ATTRIBUTION_UNAVAILABLE,
        ] {
            assert!(is_user_policy_refusal(code));
        }
        assert!(!is_user_policy_refusal(REFUSED_CREDENTIALS));
    }

    #[tokio::test]
    async fn aicc_context_refusals_are_context_limits() {
        let context = AiccError::new(AiccErrorCode::ContextLengthExceeded, "context is too long");
        // A Provider that rejects the body size (AICC marks it retriable).
        let mut too_large = AiccError::new(AiccErrorCode::ProviderError, "HTTP 413");
        too_large.retriable = true;
        too_large.details = Some(json!({"http_status": 413}));
        for error in [context, too_large] {
            for error in aicc_error_both_ways(error).await {
                assert!(
                    matches!(
                        error,
                        LLMComputeError::Provider {
                            failure: ProviderFailure::ContextLimit,
                            ..
                        }
                    ),
                    "{error:?}"
                );
            }
        }
    }

    fn rpc_payload_too_large() -> LLMComputeError {
        provider_error_from_rpc(
            "aicc helper.llm_chat failed",
            RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(
                "http_error",
                "rpc call error: 413 Payload Too Large",
                Some(json!({"status": 413})),
            )),
        )
    }

    #[tokio::test]
    async fn rpc_payload_too_large_compacts_and_continues_the_same_run() {
        assert!(matches!(
            rpc_payload_too_large(),
            LLMComputeError::Provider {
                failure: ProviderFailure::ContextLimit,
                ..
            }
        ));
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![
            tool_call(TOOL_SHELL, json!({"command":"echo before-limit"}), "c1"),
            Err(rpc_payload_too_large()),
            text("done after compaction"),
        ]);
        let overrides = TaskOverrides {
            tools: Some(true),
            ..env.overrides()
        };
        let o = env
            .run(TaskInput::question("run it"), overrides, llm.clone())
            .await
            .unwrap();
        assert!(
            matches!(o, RunOutcome::Completed(_)),
            "{:?}",
            o.record().last_error
        );
        assert_eq!(o.record().compactions, 1);
        assert_eq!(llm.calls(), 3);
    }

    #[tokio::test]
    async fn aicc_retriable_provider_error_pauses_the_run() {
        let mut error = AiccError::new(
            AiccErrorCode::ProviderError,
            "server_is_overloaded: Please try again later.",
        );
        error.retriable = true;
        error.details = Some(json!({"http_status": 503, "retry_after_ms": 60000}));
        let rpc_error =
            provider_error_from_rpc("aicc helper.llm_chat failed", error.to_krpc_error());
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![Err(rpc_error)]);
        let o = env
            .run(TaskInput::question("hello"), env.overrides(), llm.clone())
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Paused(_)));
        let record = o.record().last_error.as_ref().unwrap();
        assert!(record.recoverable);
        assert_eq!(record.kind, "provider_transient");
        assert_eq!(llm.calls(), 1);

        error.retriable = false;
        let rpc_error =
            provider_error_from_rpc("aicc helper.llm_chat failed", error.to_krpc_error());
        let llm = ScriptedLlm::new(vec![Err(rpc_error)]);
        let o = env
            .run(TaskInput::question("hello"), env.overrides(), llm)
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Failed(_)));
        assert!(!o.record().last_error.as_ref().unwrap().recoverable);
    }

    #[tokio::test]
    async fn transient_provider_error_pauses_and_resume_completes_same_run() {
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
            ProviderFailure::Transient,
            "aicc down",
        ))]);
        let outcome = env
            .run(TaskInput::question("hello"), env.overrides(), llm.clone())
            .await
            .unwrap();
        let rec = outcome.record().clone();
        assert!(matches!(outcome, RunOutcome::Paused(_)));
        assert_eq!(rec.status, RunStatus::Paused);
        let err = rec.last_error.clone().unwrap();
        assert!(err.recoverable);
        assert_eq!(err.kind, "provider_transient");
        assert!(rec.latest_snapshot_idx.is_some());
        let store = env.store();
        let listed = list_runs(&store, Some(&env.workdir), 5).unwrap();
        assert!(listed[0].resumable && !listed[0].is_terminal);

        // 第二次 resume 仍失败：仍可恢复，不因次数变终态。
        let llm2 = ScriptedLlm::new(vec![Err(LLMComputeError::Timeout)]);
        let start = XllmRun::resume(
            &store,
            None,
            Some(&env.workdir),
            ResumeLimits::default(),
            env.deps(llm2),
        )
        .await
        .unwrap();
        let ResumeStart::Run(mut run) = start else {
            panic!("expected run")
        };
        assert_eq!(run.run_id(), rec.run_id);
        let o2 = run.execute().await.unwrap();
        assert!(matches!(o2, RunOutcome::Paused(_)));
        assert_eq!(
            o2.record().last_error.as_ref().unwrap().kind,
            "provider_timeout"
        );
        drop(run);

        // 服务恢复：同一 run_id 完成，原始输入沿用。
        let llm3 = ScriptedLlm::new(vec![text("recovered")]);
        let start = XllmRun::resume(
            &store,
            Some(&rec.run_id),
            None,
            ResumeLimits::default(),
            env.deps(llm3.clone()),
        )
        .await
        .unwrap();
        let ResumeStart::Run(mut run) = start else {
            panic!("expected run")
        };
        let o3 = run.execute().await.unwrap();
        assert!(matches!(o3, RunOutcome::Completed(_)));
        assert_eq!(o3.record().run_id, rec.run_id);
        assert_eq!(o3.record().result.as_ref().unwrap().raw, "recovered");
        assert!(user_text(&llm3.seen()[0]).contains("hello"));
        assert!(llm3.seen()[0]
            .messages
            .iter()
            .any(|m| m.role == AiRole::System));
        drop(run);

        // 终态 resume 只返回记录；带限制参数报错。
        match XllmRun::resume(
            &store,
            Some(&rec.run_id),
            None,
            ResumeLimits::default(),
            env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .unwrap()
        {
            ResumeStart::Terminal(r) => assert_eq!(r.status, RunStatus::Completed),
            ResumeStart::Run(_) => panic!("terminal run must not re-run"),
        }
        let err = XllmRun::resume(
            &store,
            Some(&rec.run_id),
            None,
            ResumeLimits {
                max_tool_iterations: Some(20),
                ..Default::default()
            },
            env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, XllmError::RunTerminal { .. }), "{err}");
        // 没有未完成任务时 resume 明确失败。
        let err = XllmRun::resume(
            &store,
            None,
            Some(&env.workdir),
            ResumeLimits::default(),
            env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, XllmError::NotResumable { .. }), "{err}");
    }

    #[tokio::test]
    async fn permanent_and_credential_errors_are_classified() {
        let env = Env::new();
        for message in ["model xyz not found", "max_tokens exceeds the model limit"] {
            let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
                ProviderFailure::Permanent,
                message,
            ))]);
            let o = env
                .run(TaskInput::question("q"), env.overrides(), llm)
                .await
                .unwrap();
            assert!(matches!(o, RunOutcome::Failed(_)), "{message}");
            let e = o.record().last_error.clone().unwrap();
            assert!(!e.recoverable);
            assert_eq!(e.kind, "provider_permanent");
        }

        for rpc in [
            RPCErrors::TokenExpired("expired".into()),
            RPCErrors::InvalidToken("bad signature".into()),
            RPCErrors::NoPermission("denied".into()),
            RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(
                "http_error",
                "rpc call error: 401 Unauthorized",
                Some(json!({"status": 401})),
            )),
            RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(
                "http_error",
                "rpc call error: 403 Forbidden",
                Some(json!({"status": 403})),
            )),
        ] {
            let error = provider_error_from_rpc("aicc helper.llm_chat failed", rpc);
            assert!(
                matches!(
                    &error,
                    LLMComputeError::Provider {
                        failure: ProviderFailure::Refused { code },
                        ..
                    } if code == REFUSED_CREDENTIALS
                ),
                "{error:?}"
            );
            let llm = ScriptedLlm::new(vec![Err(error)]);
            let o = env
                .run(TaskInput::question("q"), env.overrides(), llm)
                .await
                .unwrap();
            assert!(matches!(o, RunOutcome::Paused(_)));
            let e = o.record().last_error.clone().unwrap();
            assert!(e.recoverable);
            assert_eq!(e.kind, REFUSED_CREDENTIALS);
            assert!(e.condition.unwrap().contains("credential"));
        }

        let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
            ProviderFailure::Unknown,
            "?",
        ))]);
        let o = env
            .run(TaskInput::question("q"), env.overrides(), llm)
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Failed(_)));
    }

    #[tokio::test]
    async fn tool_iteration_limit_ends_in_limit_reached_and_artifacts_are_tracked() {
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![
            tool_call("write_file", json!({"path":"out.txt","content":"x"}), "c1"),
            tool_call(TOOL_SHELL, json!({"command":"echo hi"}), "c2"),
            text("never reached"),
        ]);
        let overrides = TaskOverrides {
            tools: Some(true),
            max_tool_iterations: Some(1),
            ..env.overrides()
        };
        let o = env
            .run(
                TaskInput::question("write then run"),
                overrides,
                llm.clone(),
            )
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::LimitReached(_)), "{:?}", o.status());
        let rec = o.record();
        assert!(rec
            .limit_reason
            .as_ref()
            .unwrap()
            .contains("tool iteration"));
        assert_eq!(rec.artifacts.len(), 1);
        assert!(rec.artifacts[0].ends_with("out.txt"));
        assert_eq!(
            std::fs::read_to_string(env.workdir.join("out.txt")).unwrap(),
            "x"
        );
        assert_eq!(
            llm.calls(),
            2,
            "one tool iteration then the limit stops before the next tool"
        );
        assert!(
            !llm.seen()[1].allow_tool_calls,
            "no tool iterations left => no tools advertised"
        );
        // 终态：resume 只展示。
        match XllmRun::resume(
            &env.store(),
            Some(&rec.run_id),
            None,
            ResumeLimits::default(),
            env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .unwrap()
        {
            ResumeStart::Terminal(r) => assert_eq!(r.status, RunStatus::LimitReached),
            _ => panic!(),
        }
    }

    #[tokio::test]
    async fn function_call_tool_loop_completes_with_observation() {
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![
            tool_call(TOOL_SHELL, json!({"command":"echo tool-output-42"}), "c1"),
            text("saw 42"),
        ]);
        let overrides = TaskOverrides {
            tools: Some(true),
            ..env.overrides()
        };
        let o = env
            .run(TaskInput::question("run it"), overrides, llm.clone())
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)));
        let second = &llm.seen()[1];
        let joined: String = second
            .messages
            .iter()
            .map(|m| serde_json::to_string(m).unwrap())
            .collect();
        assert!(joined.contains("tool-output-42"));
        assert_eq!(o.record().usage.llm_requests, 2);
    }

    #[tokio::test]
    async fn hosted_xml_final_report_waits_for_session_validation() {
        let env = Env::new();
        env.write(
            "project/.llm_context",
            "loop_model: behavior\nresult_format: result.report\n",
        );
        let llm = ScriptedLlm::new(vec![text(
            r#"<response><report end="true">proposed final</report><artifacts>["missing.txt"]</artifacts></response>"#,
        )]);
        let deps = env.deps(llm.clone());
        let prepared = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("finish"),
            env.overrides(),
            &deps,
        )
        .await
        .unwrap();
        let mut run = XllmRun::start(prepared, deps).await.unwrap();
        run.update(|record| {
            record.host = Some(HostRunInfo {
                assembled_by: "libopendan".into(),
                session_id: Some("session".into()),
                runtime_kind: None,
                runtime_id: None,
                env_check: Value::Null,
                extra: Value::Null,
            })
        })
        .unwrap();
        let outcome = run.execute().await.unwrap();
        assert!(matches!(outcome, RunOutcome::Paused(_)));
        let record = outcome.record();
        assert!(record.result.is_none());
        assert!(record.handover.is_none());
        let snapshot = env
            .store()
            .get_snapshot(&record.run_id, record.latest_snapshot_idx.unwrap())
            .unwrap();
        assert!(snapshot.state.report_end);
        assert_eq!(
            report_artifacts(snapshot.state.steps.last().unwrap().report_result.as_ref()),
            vec!["missing.txt"]
        );
        assert_eq!(llm.calls(), 1);
        drop(run);
        let takeover = ScriptedLlm::new(vec![]);
        for _ in 0..2 {
            let result = XllmRun::resume(
                &env.store(),
                Some(&record.run_id),
                None,
                ResumeLimits::default(),
                env.deps(takeover.clone()),
            )
            .await;
            match result {
                Err(XllmError::NotResumable { reason, .. }) => {
                    assert!(reason.contains("Session host validation"))
                }
                _ => panic!("hosted final report must return to the Session host"),
            }
        }
        assert_eq!(takeover.calls(), 0);
    }

    #[tokio::test]
    async fn behavior_progress_report_continues_until_explicit_final_report() {
        let env = Env::new();
        env.write(
            "project/.llm_context",
            "loop_model: behavior\nresult_format: result.report\n",
        );
        let llm = ScriptedLlm::new(vec![text(
            "<response><report>intermediate finding</report></response>",
        )]);
        let outcome = env
            .run(
                TaskInput::question("verify it"),
                env.overrides(),
                llm.clone(),
            )
            .await
            .unwrap();
        // A progress report alone yields: the run pauses, it is not done.
        assert!(matches!(outcome, RunOutcome::Paused(_)), "{outcome:?}");
        let paused = outcome.record();
        let pause = paused.last_error.as_ref().unwrap();
        assert_eq!((pause.kind.as_str(), pause.message.as_str()), ("yield", "intermediate finding"));
        let llm = ScriptedLlm::new(vec![text(
            r#"<response><report end="true">verified final finding</report></response>"#,
        )]);
        let ResumeStart::Run(mut run) = XllmRun::resume(
            &env.store(),
            Some(&paused.run_id),
            None,
            ResumeLimits::default(),
            env.deps(llm.clone()),
        )
        .await
        .unwrap() else {
            panic!("a yielded run is resumable")
        };
        run.inject_input("go on and verify").unwrap();
        let outcome = run.execute().await.unwrap();
        drop(run);
        assert!(matches!(outcome, RunOutcome::Completed(_)), "{outcome:?}");
        assert!(format!("{:?}", llm.seen()[0].messages).contains("go on and verify"));
        let record = outcome.record();
        assert_eq!(
            record.result.as_ref().unwrap().extracted,
            Some(ExtractedValue::Text {
                text: "verified final finding".into()
            })
        );
        assert!(record
            .config
            .tools
            .native
            .iter()
            .all(|tool| tool.name != "report"));
        assert!(record
            .config
            .tools
            .actions
            .iter()
            .all(|tool| tool.name != "report"));
        let snapshot = env
            .store()
            .get_snapshot(&record.run_id, record.latest_snapshot_idx.unwrap())
            .unwrap();
        assert!(snapshot.state.report_end);
        assert_eq!(
            snapshot.state.last_report.as_deref(),
            Some("verified final finding")
        );
        assert_eq!(
            snapshot.state.steps.last().unwrap().self_report.as_deref(),
            Some("verified final finding")
        );
        let mut interrupted_record = record.clone();
        interrupted_record.status = RunStatus::Paused;
        interrupted_record.result = None;
        env.store().write_record(&interrupted_record).unwrap();
        let takeover_llm = ScriptedLlm::new(vec![]);
        let mut resumed = match XllmRun::resume(
            &env.store(),
            Some(&record.run_id),
            None,
            ResumeLimits::default(),
            env.deps(takeover_llm.clone()),
        )
        .await
        .unwrap()
        {
            ResumeStart::Run(run) => run,
            _ => panic!("expected resumable run"),
        };
        let recovered = resumed.execute().await.unwrap();
        assert!(matches!(recovered, RunOutcome::Completed(_)));
        assert_eq!(takeover_llm.calls(), 0);
        assert_eq!(recovered.record().result, record.result);
    }

    #[tokio::test]
    async fn behavior_final_report_conflicts_do_not_dispatch_native_or_xml_actions() {
        for native in [false, true] {
            let env = Env::new();
            env.write(
                "project/.llm_context",
                &format!("loop_model: behavior\nresult_format: result.report\ntools:\n  enabled: true\n  tools2actions: {}\n", !native),
            );
            let conflict = if native {
                Ok(AiResponse::from_parts(
                    Some(
                        r#"<response><report end="true">invalid final</report></response>"#.into(),
                    ),
                    vec![AiToolCall {
                        name: "write_file".into(),
                        args: HashMap::from([
                            ("path".into(), json!("must-not-exist.txt")),
                            ("content".into(), json!("side effect")),
                        ]),
                        call_id: "conflict-native".into(),
                    }],
                    vec![],
                ))
            } else {
                text(
                    r#"<response><report end="true">invalid final</report><actions><write_file path="must-not-exist.txt">side effect</write_file></actions></response>"#,
                )
            };
            let llm = ScriptedLlm::new(vec![
                conflict,
                text(r#"<response><report end="true">corrected final</report></response>"#),
            ]);
            let outcome = env
                .run(
                    TaskInput::question("verify protocol"),
                    env.overrides(),
                    llm.clone(),
                )
                .await
                .unwrap();
            assert!(matches!(outcome, RunOutcome::Completed(_)), "{outcome:?}");
            assert_eq!(llm.calls(), 2);
            assert!(!env.workdir.join("must-not-exist.txt").exists());
            assert_eq!(
                outcome.record().result.as_ref().unwrap().extracted,
                Some(ExtractedValue::Text {
                    text: "corrected final".into()
                })
            );
        }
    }

    #[tokio::test]
    async fn behavior_loop_end_to_end_with_tools2actions() {
        let env = Env::new();
        env.write(
            "project/.llm_context",
            "loop_model: behavior\nresult_format: result.report\ntools:\n  enabled: true\n  tools2actions: true\n",
        );
        let llm = ScriptedLlm::new(vec![
            text("<response><intent>run</intent><actions><shell><![CDATA[echo behavior-77]]></shell></actions></response>"),
            text("<response><observation>saw it</observation><report end=\"true\"><![CDATA[{\"report\":\"结论 77\"}]]></report></response>"),
        ]);
        let o = env
            .run(TaskInput::question("do it"), env.overrides(), llm.clone())
            .await
            .unwrap();
        assert!(
            matches!(o, RunOutcome::Completed(_)),
            "{:?}",
            o.record().last_error
        );
        let rec = o.record();
        assert_eq!(rec.config.loop_model, LoopModel::Behavior);
        assert!(rec.config.tools.native.is_empty());
        assert_eq!(rec.config.tools.actions.len(), 7);
        assert!(rec.config.tools.exec_enabled);
        let sys = system_text(&llm.seen()[0]);
        assert!(sys.contains("Available actions:"));
        assert!(sys.contains("<shell"), "{sys}");
        assert!(sys.contains("Behavior actions available in this run"));
        assert!(!llm.seen()[0].allow_tool_calls || llm.seen()[0].tool_names.is_empty());
        let second = user_text(&llm.seen()[1]);
        assert!(
            second.contains("behavior-77"),
            "action result must be rendered back:\n{second}"
        );
        let res = rec.result.as_ref().unwrap();
        assert!(res.raw.starts_with("<response>"));
        assert_eq!(
            res.extracted,
            Some(ExtractedValue::Text {
                text: "{\"report\":\"结论 77\"}".into()
            })
        );
        // 从原文换一种提取方式
        assert_eq!(
            export_result(
                rec,
                Some(&ResultFormat::parse("result.observation").unwrap())
            )
            .unwrap()
            .to_output_text(),
            "saw it"
        );
    }

    #[tokio::test]
    async fn behavior_file_actions_respect_arguments_and_persist_tool_iteration_limit() {
        let env = Env::new();
        env.write(
            "project/.llm_context",
            "loop_model: behavior\nmax_tool_iterations: 2\ntools:\n  enabled: true\n  tools2actions: true\n",
        );
        std::fs::write(env.workdir.join("fixture.txt"), "behavior-fixture-3142").unwrap();
        let llm = ScriptedLlm::new(vec![
            text(r#"<response><actions><read_file path="fixture.txt"><![CDATA[]]></read_file></actions></response>"#),
            text("<response><actions><read_file><![CDATA[missing.txt]]></read_file></actions></response>"),
            text(r#"<response><actions><write_file path="excess.txt"><![CDATA[excess]]></write_file></actions></response>"#),
        ]);
        let outcome = env
            .run(
                TaskInput::question("read fixture"),
                env.overrides(),
                llm.clone(),
            )
            .await
            .unwrap();
        assert!(
            matches!(outcome, RunOutcome::LimitReached(_)),
            "{:?}",
            outcome.status()
        );
        assert_eq!(llm.calls(), 3);
        assert!(user_text(&llm.seen()[1]).contains("behavior-fixture-3142"));
        assert!(!env.workdir.join("excess.txt").exists());
        let record = outcome.record();
        assert!(record
            .limit_reason
            .as_ref()
            .unwrap()
            .contains("tool iteration"));
        let snapshot = env
            .store()
            .get_snapshot(&record.run_id, record.latest_snapshot_idx.unwrap())
            .unwrap();
        assert_eq!(snapshot.state.tool_iterations_left, 0);
        let steps: Vec<_> = snapshot
            .state
            .steps
            .iter()
            .chain(snapshot.state.last_step.iter())
            .collect();
        assert_eq!(steps.len(), 2);
        assert!(matches!(
            steps[0].action_results[0],
            Observation::Success { .. }
        ));
        assert!(matches!(
            steps[1].action_results[0],
            Observation::Error { .. }
        ));
    }

    #[tokio::test]
    async fn json_flag_is_validated_after_extraction() {
        let env = Env::new();
        let o = env
            .run(
                TaskInput::question("q"),
                TaskOverrides {
                    json: true,
                    ..env.overrides()
                },
                ScriptedLlm::new(vec![text("not json")]),
            )
            .await
            .unwrap();
        let res = o.record().result.clone().unwrap();
        assert_eq!(res.json_valid, Some(false));
        assert!(res.json_error.is_some());
        let o = env
            .run(
                TaskInput::question("q"),
                TaskOverrides {
                    json: true,
                    ..env.overrides()
                },
                ScriptedLlm::new(vec![text("{\"a\": 1}")]),
            )
            .await
            .unwrap();
        assert_eq!(o.record().result.as_ref().unwrap().json_valid, Some(true));
        let err = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("q"),
            TaskOverrides {
                json: true,
                loop_model: Some(LoopModel::Behavior),
                ..env.overrides()
            },
            &env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, XllmError::Capability(_)), "{err}");
    }

    #[tokio::test]
    async fn runs_dir_none_uses_memory_store() {
        let env = Env::new();
        env.write("project/.llm_context", "runs_dir: none\n");
        let deps = env.deps(ScriptedLlm::new(vec![text("ok")]));
        let prepared = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("q"),
            TaskOverrides::default(),
            &deps,
        )
        .await
        .unwrap();
        assert!(!prepared.store.is_persistent());
        let mut run = XllmRun::start(prepared, deps).await.unwrap();
        let o = run.execute().await.unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)));
        assert!(!env.runs_dir.exists());
    }

    #[tokio::test]
    async fn tool_enabled_runs_are_exclusive_per_workdir() {
        let env = Env::new();
        let deps_a = env.deps(ScriptedLlm::new(vec![]));
        let prepared = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("a"),
            TaskOverrides {
                tools: Some(true),
                ..env.overrides()
            },
            &deps_a,
        )
        .await
        .unwrap();
        let run_a = XllmRun::start(prepared, deps_a).await.unwrap();

        let deps_b = env.deps(ScriptedLlm::new(vec![]));
        let prepared_b = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("b"),
            TaskOverrides {
                tools: Some(true),
                ..env.overrides()
            },
            &deps_b,
        )
        .await
        .unwrap();
        let err = XllmRun::start(prepared_b, deps_b).await.unwrap_err();
        match err {
            XllmError::WorkdirBusy { run_id, .. } => {
                if cfg!(windows) {
                    assert_eq!(run_id, "unknown");
                } else {
                    assert_eq!(run_id, run_a.run_id());
                }
            }
            other => panic!("unexpected: {other}"),
        }
        // 无工具任务可并行。
        let deps_c = env.deps(ScriptedLlm::new(vec![text("c")]));
        let prepared_c = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("c"),
            env.overrides(),
            &deps_c,
        )
        .await
        .unwrap();
        let mut run_c = XllmRun::start(prepared_c, deps_c).await.unwrap();
        assert!(matches!(
            run_c.execute().await.unwrap(),
            RunOutcome::Completed(_)
        ));
        // 同一 Run 不能被另一个进程/句柄重复推进。
        let err = XllmRun::resume(
            &env.store(),
            Some(run_a.run_id()),
            None,
            ResumeLimits::default(),
            env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, XllmError::RunBusy { .. }), "{err}");
        // 记录仍是 running 且进程活着 → 列表显示执行中。
        let listed = list_runs(&env.store(), Some(&env.workdir), 10).unwrap();
        let a = listed.iter().find(|s| s.run_id == run_a.run_id()).unwrap();
        assert_eq!(a.status, RunStatus::Running);
        assert!(!a.stale_running);
        drop(run_a);
        // 锁释放后：残留的 running 记录被识别为已中断、可恢复。
        let listed = list_runs(&env.store(), Some(&env.workdir), 10).unwrap();
        let a = listed.iter().find(|s| s.run_id != run_c.run_id()).unwrap();
        assert_eq!(a.status, RunStatus::Interrupted);
        assert!(a.stale_running && a.resumable);
        drop(run_c);
        // 从 pending_input 恢复（尚无快照）。
        let llm = ScriptedLlm::new(vec![text("resumed a")]);
        let ResumeStart::Run(mut run) = XllmRun::resume(
            &env.store(),
            Some(&a.run_id),
            None,
            ResumeLimits::default(),
            env.deps(llm.clone()),
        )
        .await
        .unwrap() else {
            panic!()
        };
        let o = run.execute().await.unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)));
        assert!(user_text(&llm.seen()[0]).contains('a'));
    }

    #[tokio::test]
    async fn interrupt_is_saved_and_resumable() {
        let env = Env::new();
        let deps = env.deps(ScriptedLlm::new(vec![text("late")]));
        let prepared = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("q"),
            env.overrides(),
            &deps,
        )
        .await
        .unwrap();
        let mut run = XllmRun::start(prepared, deps).await.unwrap();
        run.interrupter().interrupt("user interrupt (test)");
        let o = run.execute().await.unwrap();
        assert!(matches!(o, RunOutcome::Interrupted(_)));
        assert_eq!(
            o.record().interrupt_reason.as_deref(),
            Some("user interrupt (test)")
        );
        drop(run);
        let llm = ScriptedLlm::new(vec![text("after")]);
        let ResumeStart::Run(mut run) = XllmRun::resume(
            &env.store(),
            None,
            Some(&env.workdir),
            ResumeLimits::default(),
            env.deps(llm),
        )
        .await
        .unwrap() else {
            panic!()
        };
        let o = run.execute().await.unwrap();
        assert_eq!(o.record().result.as_ref().unwrap().raw, "after");
    }

    #[tokio::test]
    async fn file_model_stage_feeds_analysis_to_main_model() {
        let env = Env::new();
        env.write("project/.llm_context", "file_model: llm.vision\n");
        let png = env.workdir.join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nfake").unwrap();
        let llm = ScriptedLlm::new(vec![text("a red button"), text("it is red")]);
        let input = TaskInput::question("what colour?").with_image(png.display().to_string());
        let o = env.run(input, env.overrides(), llm.clone()).await.unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)));
        let rec = o.record();
        let seen = llm.seen();
        assert_eq!(seen[0].model, "llm.vision");
        assert!(seen[0].messages.iter().any(|m| m
            .content
            .iter()
            .any(|c| matches!(c, AiContent::Image { .. }))));
        assert!(user_text(&seen[0]).contains("what colour?"));
        assert_eq!(seen[1].model, "llm.chat");
        assert!(!seen[1].messages.iter().any(|m| m
            .content
            .iter()
            .any(|c| matches!(c, AiContent::Image { .. }))));
        assert!(user_text(&seen[1]).contains("<image_analysis model=\"llm.vision\">"));
        assert!(user_text(&seen[1]).contains("a red button"));
        assert_eq!(
            rec.file_model_stage.as_ref().unwrap().analysis,
            "a red button"
        );
        assert_eq!(rec.usage.llm_requests, 2);
        assert_eq!(rec.input.attachments[0].mime.as_deref(), Some("image/png"));

        // 未配置 file_model：主模型直接收到图片。
        let env2 = Env::new();
        let png2 = env2.workdir.join("s.jpg");
        std::fs::write(&png2, b"\xff\xd8\xff").unwrap();
        let llm2 = ScriptedLlm::new(vec![text("ok")]);
        env2.run(
            TaskInput::question("q").with_image(png2.display().to_string()),
            env2.overrides(),
            llm2.clone(),
        )
        .await
        .unwrap();
        assert!(llm2.seen()[0].messages.iter().any(|m| m
            .content
            .iter()
            .any(|c| matches!(c, AiContent::Image { .. }))));
        // 不支持的格式 / 不存在的图片
        let err = env2
            .run(
                TaskInput::question("q").with_image("x.gif"),
                env2.overrides(),
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("unsupported image format"),
            "{err}"
        );

        // 文件阶段失败（可恢复）→ 暂停；resume 重做文件阶段。
        let env3 = Env::new();
        env3.write("project/.llm_context", "file_model: llm.vision\n");
        let png3 = env3.workdir.join("shot.png");
        std::fs::write(&png3, b"\x89PNG\r\n\x1a\nfake").unwrap();
        let llm3 = ScriptedLlm::new(vec![Err(LLMComputeError::Timeout)]);
        let o = env3
            .run(
                TaskInput::question("q").with_image(png3.display().to_string()),
                env3.overrides(),
                llm3,
            )
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Paused(_)));
        assert_eq!(o.record().last_error.as_ref().unwrap().phase, "file_model");
        std::fs::remove_file(&png3).unwrap(); // 原图消失也不影响恢复
        let llm4 = ScriptedLlm::new(vec![text("analysis"), text("final")]);
        let ResumeStart::Run(mut run) = XllmRun::resume(
            &env3.store(),
            None,
            Some(&env3.workdir),
            ResumeLimits::default(),
            env3.deps(llm4.clone()),
        )
        .await
        .unwrap() else {
            panic!()
        };
        let o = run.execute().await.unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)));
        assert_eq!(llm4.seen()[0].model, "llm.vision");
        assert_eq!(o.record().result.as_ref().unwrap().raw, "final");
    }

    #[tokio::test]
    async fn structured_input_gets_protocol_and_skips_group_defaults() {
        let env = Env::new();
        env.write("project/.llm_context", PARENT_CONFIG);
        env.write("project/checkpr.yaml", CHECKPR_GROUP);
        let llm = ScriptedLlm::new(vec![text("{\"x\":1}")]);
        let input = TaskInput::structured(vec![
            AiMessage::text(AiRole::System, "custom sys"),
            AiMessage::text(AiRole::User, "custom user"),
        ]);
        let o = env
            .run(
                input,
                TaskOverrides {
                    json: true,
                    ..env.overrides()
                },
                llm.clone(),
            )
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)));
        let seen = llm.seen();
        assert!(seen[0].force_json);
        assert_eq!(seen[0].messages.len(), 3);
        assert!(seen[0].messages[0]
            .text_content()
            .contains("## runtime_protocol"));
        assert_eq!(seen[0].messages[1].text_content(), "custom sys");
        assert!(!seen[0].messages[0]
            .text_content()
            .contains("You are a code reviewer"));
        assert!(
            !o.record().config.tools.enabled,
            "unselected group tools do not apply"
        );
        assert_eq!(o.record().input.request_source, "structured");
        let err = env
            .run(
                TaskInput {
                    structured: Some(vec![]),
                    user: Some("x".into()),
                    ..Default::default()
                },
                env.overrides(),
                ScriptedLlm::new(vec![]),
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("mutually exclusive"), "{err}");
    }

    #[tokio::test]
    async fn resume_limits_raise_tool_iterations_without_resetting_consumed() {
        for behavior in [false, true] {
            let env = Env::new();
            if behavior {
                env.write(
                    "project/.llm_context",
                    "loop_model: behavior\ntools:\n  tools2actions: true\n",
                );
            }
            let llm = ScriptedLlm::new(vec![
                if behavior {
                    text(
                        "<response><actions><shell><![CDATA[echo one]]></shell></actions></response>",
                    )
                } else {
                    tool_call(TOOL_SHELL, json!({"command":"echo one"}), "c1")
                },
                Err(LLMComputeError::provider(ProviderFailure::Transient, "x")),
            ]);
            let o = env
                .run(
                    TaskInput::question("q"),
                    TaskOverrides {
                        tools: Some(true),
                        max_tool_iterations: Some(2),
                        ..env.overrides()
                    },
                    llm,
                )
                .await
                .unwrap();
            assert!(matches!(o, RunOutcome::Paused(_)));
            let run_id = o.record().run_id.clone();
            let snap = env
                .store()
                .get_snapshot(&run_id, o.record().latest_snapshot_idx.unwrap())
                .unwrap();
            assert_eq!(snap.state.tool_iterations_left, 1);
            let ResumeStart::Run(run) = XllmRun::resume(
                &env.store(),
                Some(&run_id),
                None,
                ResumeLimits {
                    max_tool_iterations: Some(5),
                    timeout_secs: Some(42),
                    ..Default::default()
                },
                env.deps(ScriptedLlm::new(vec![])),
            )
            .await
            .unwrap() else {
                panic!()
            };
            let rec = run.record();
            assert_eq!(rec.config.limits.max_tool_iterations, 5);
            assert_eq!(rec.config.limits.timeout_secs, 42);
            // 新快照会在下一次推理前提交；这里直接检查内存中的上下文状态。
            let s = run.ctx.as_ref().unwrap().snapshot();
            assert_eq!(
                s.state.tool_iterations_left, 4,
                "consumed tool iteration is not refunded"
            );
            assert_eq!(s.request.budget.max_wallclock_ms, Some(42_000));
        }
    }

    /// Resume (freeze TODO F6): the model is shown the tool specs saved
    /// in run.json, not the re-expanded ones; a saved tool the executor
    /// cannot dispatch makes the run not resumable.
    #[tokio::test]
    async fn resume_advertises_the_saved_tool_specs() {
        let description = |req: &SeenRequest| {
            req.tool_specs
                .iter()
                .find(|s| s.name == "read_file")
                .map(|s| s.description.clone())
                .expect("read_file advertised")
        };
        async fn paused(env: &Env) -> (RunRecord, SeenRequest) {
            let overrides = TaskOverrides {
                tools: Some(true),
                ..env.overrides()
            };
            let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
                ProviderFailure::Transient,
                "down",
            ))]);
            let o = env
                .run(TaskInput::question("q"), overrides, llm.clone())
                .await
                .unwrap();
            assert!(matches!(o, RunOutcome::Paused(_)));
            (o.record().clone(), llm.seen()[0].clone())
        }

        let env = Env::new();
        let (mut record, first) = paused(&env).await;
        let store = env.store();
        record
            .config
            .tools
            .native
            .iter_mut()
            .find(|t| t.name == "read_file")
            .unwrap()
            .description = "read_file as the run was started".into();
        store.write_record(&record).unwrap();
        let llm = ScriptedLlm::new(vec![text("done")]);
        let ResumeStart::Run(mut run) = XllmRun::resume(
            &store,
            Some(&record.run_id),
            None,
            ResumeLimits::default(),
            env.deps(llm.clone()),
        )
        .await
        .unwrap() else {
            panic!("expected run")
        };
        assert!(matches!(run.execute().await.unwrap(), RunOutcome::Completed(_)));
        assert_ne!(description(&first), "read_file as the run was started");
        assert_eq!(description(&llm.seen()[0]), "read_file as the run was started");
        assert_eq!(llm.seen()[0].tool_names, first.tool_names);
        drop(run);

        let env = Env::new();
        let (mut record, _) = paused(&env).await;
        let store = env.store();
        record
            .config
            .tools
            .native
            .iter_mut()
            .find(|t| t.name == "read_file")
            .unwrap()
            .name = "read_file_v0".into();
        store.write_record(&record).unwrap();
        let err = XllmRun::resume(
            &store,
            Some(&record.run_id),
            None,
            ResumeLimits::default(),
            env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .err()
        .expect("not resumable");
        assert!(
            matches!(&err, XllmError::NotResumable { reason, .. } if reason.contains("read_file_v0")),
            "{err}"
        );
    }

    #[test]
    fn xml_scanner_handles_nesting_cdata_and_self_closing() {
        let els = scan_xml_elements(
            "<a x=\"1\" y='2'><b><![CDATA[<a>not a tag</a>]]></b><a>inner</a><c/></a><d/>",
        );
        assert_eq!(els.len(), 2);
        assert_eq!(els[0].name, "a");
        assert_eq!(els[0].attr("x"), Some("1"));
        assert_eq!(els[0].attr("y"), Some("2"));
        let kids = els[0].children();
        assert_eq!(
            kids.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(),
            vec!["b", "a", "c"]
        );
        assert_eq!(kids[0].text(), "<a>not a tag</a>");
        assert!(kids[2].self_closing);
        assert_eq!(els[1].name, "d");
        // 缺失闭合标签容忍
        let els = scan_xml_elements("<report>unterminated");
        assert_eq!(els[0].text(), "unterminated");
        assert_eq!(strip_code_fences("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(element_text("a &lt;b&gt; <![CDATA[c<]]> d"), "a <b> c< d");
    }

    #[test]
    fn config_path_resolution_and_run_ids() {
        let base = Path::new("/base/dir");
        assert_eq!(
            resolve_config_path("./x/../y", base),
            PathBuf::from("/base/dir/y")
        );
        assert_eq!(resolve_config_path("/abs", base), PathBuf::from("/abs"));
        let home = home_dir().unwrap();
        assert_eq!(
            resolve_config_path("~/.xllm/runs", base),
            home.join(".xllm/runs")
        );
        let a = generate_run_id();
        let b = generate_run_id();
        assert_ne!(a, b);
        assert_eq!(a.len(), "20260101-000000-abcdef".len());
        assert_eq!(section_default_name(20), "contexts");
        assert_eq!(resolve_section_key("env").unwrap(), 20);
        assert_eq!(resolve_section_key("110").unwrap(), 110);
    }

    #[tokio::test]
    async fn cli_overrides_beat_files_and_untouched_fields_inherit() {
        let env = Env::new();
        env.write(
            "project/.llm_context",
            "model: file-model\nmax_tool_iterations: 4\nllm_timeout: 7\nresult_format: result.report\nrun_logs: warn\n",
        );
        let llm = ScriptedLlm::new(vec![text("{\"report\":\"r\"}")]);
        let o = env
            .run(
                TaskInput::question("q"),
                TaskOverrides {
                    model: Some("cli-model".into()),
                    ..env.overrides()
                },
                llm.clone(),
            )
            .await
            .unwrap();
        let rec = o.record();
        assert_eq!(rec.config.model, "cli-model");
        assert_eq!(
            rec.config.sources.get("model").map(String::as_str),
            Some("cli")
        );
        assert_eq!(rec.config.limits.max_tool_iterations, 4);
        assert_eq!(rec.config.limits.llm_timeout_secs, 7);
        assert_eq!(rec.config.limits.timeout_secs, DEFAULT_TIMEOUT_SECS);
        assert_eq!(rec.config.run_logs, RunLogLevel::Warn);
        assert_eq!(rec.config.result_format.as_string(), "result.report");
        assert_eq!(llm.seen()[0].model, "cli-model");
        assert_eq!(
            rec.result.as_ref().unwrap().extracted,
            Some(ExtractedValue::Text { text: "r".into() })
        );
        assert!(rec
            .config
            .sources
            .get("max_tool_iterations")
            .unwrap()
            .ends_with(".llm_context"));
    }

    #[test]
    fn provider_on_behalf_of_survives_the_merge() {
        let env = Env::new();
        env.write(
            "project/src/.llm_context",
            r#"{"provider":{"type":"buckyos","on_behalf_of":{"user_id":"alice","operator_id":"bob","mode":"workspace_owner","run_ref":{"workspace_id":"ws1","run_id":"run1"}}}}"#,
        );
        let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
        let o = merged.provider.on_behalf_of.as_ref().expect("on_behalf_of merged");
        assert_eq!(o.user_id, "alice");
        assert_eq!(o.operator_id.as_deref(), Some("bob"));
        assert_eq!(o.mode, buckyos_api::AiccAttributionMode::WorkspaceOwner);
        assert_eq!(o.run_ref.as_ref().unwrap().run_id.as_deref(), Some("run1"));
        assert!(merged.sources["provider.on_behalf_of"]
            .replace('\\', "/")
            .ends_with("src/.llm_context"));

        // a child layer switching the provider type drops the delegation with the other fields
        env.write(
            "project/.llm_context",
            r#"{"provider":{"type":"buckyos","on_behalf_of":{"user_id":"alice","mode":"current_user"}}}"#,
        );
        env.write(
            "project/src/.llm_context",
            "provider:\n  type: openai\n  api_key_env: K\n",
        );
        let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
        assert_eq!(merged.provider.kind, Some(ProviderKind::Openai));
        assert!(merged.provider.on_behalf_of.is_none());
    }

    #[test]
    fn filesystem_policy_config_precedence_and_validation() {
        let env = Env::new();
        env.write(
            "project/.llm_context",
            "tools:\n  filesystem_policy: unrestricted\nprompt:\n  groups:\n    general:\n      tools:\n        filesystem_policy: workspace\n",
        );
        env.write("project/src/.llm_context", "tools:\n  enabled: true\n");
        let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
        let group = merged.prompt.groups.get("general");
        let (top, sources) = compute_tools_config(&merged, None, None, true);
        assert_eq!(top.filesystem_policy, Some(FilesystemPolicy::Unrestricted));
        assert_eq!(top.enabled, Some(true));
        assert_eq!(
            sources["filesystem_policy"],
            env.project().join(".llm_context").to_str().unwrap()
        );
        let (selected, sources) = compute_tools_config(&merged, group, None, true);
        assert_eq!(
            selected.filesystem_policy,
            Some(FilesystemPolicy::Workspace)
        );
        assert_eq!(sources["filesystem_policy"], "selected group");
        env.write(
            "project/src/.llm_context",
            "prompt:\n  tools:\n    filesystem_policy: unrestricted\n",
        );
        let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
        let (cfg, sources) = compute_tools_config(
            &merged,
            merged.prompt.groups.get("general"),
            Some(false),
            true,
        );
        assert_eq!(cfg.filesystem_policy, Some(FilesystemPolicy::Unrestricted));
        assert_eq!(cfg.enabled, Some(false));
        assert!(sources["filesystem_policy"]
            .replace('\\', "/")
            .ends_with("src/.llm_context"));
        for raw in [
            "tools:\n  filesystem_policy: invalid\n",
            "prompt:\n  tools:\n    filesystem_policy: false\n",
            "prompt:\n  groups:\n    general:\n      tools:\n        filesystem_policy: invalid\n",
        ] {
            let err = parse_llm_context_file(Path::new(".llm_context"), raw).unwrap_err();
            assert!(matches!(err, XllmError::Config { .. }), "{err}");
            assert!(err.to_string().contains("filesystem_policy"), "{err}");
        }
    }

    #[tokio::test]
    async fn filesystem_policy_controls_builtin_paths() {
        for loop_model in [LoopModel::FunctionCall, LoopModel::Behavior] {
            for policy in [None, Some(FilesystemPolicy::Unrestricted)] {
                let env = Env::new();
                env.write("project/fixture.txt", "outside-original");
                let cfg = ToolsConfig {
                    enabled: Some(true),
                    filesystem_policy: policy,
                    tools2actions: Some(loop_model == LoopModel::Behavior),
                    ..Default::default()
                };
                let (effective, manager) = build_toolset(
                    &cfg,
                    BTreeMap::new(),
                    loop_model,
                    &env.workdir,
                    "test-policy",
                    &env.deps(ScriptedLlm::new(vec![])),
                )
                .await
                .unwrap();
                assert_eq!(effective.filesystem_policy, policy.unwrap_or_default());
                let unrestricted = policy == Some(FilesystemPolicy::Unrestricted);
                let outside = env.project();
                let calls = [
                    ("read_file", json!({"path": outside.join("fixture.txt")})),
                    ("read_file", json!({"path": "../fixture.txt"})),
                    (
                        "write_file",
                        json!({"path": outside.join("created.txt"), "content": "created"}),
                    ),
                    (
                        "edit_file",
                        json!({"path": "../fixture.txt", "old_string": "outside-original", "new_string": "outside-edited"}),
                    ),
                    (
                        TOOL_SHELL,
                        json!({"command": if cfg!(windows) { "[Console]::Write((Get-Location).ProviderPath)" } else { "pwd" }, "cwd": outside}),
                    ),
                    (
                        TOOL_SHELL,
                        json!({"command": if cfg!(windows) { "[Console]::Write((Get-Location).ProviderPath)" } else { "pwd" }, "cwd": ".."}),
                    ),
                ];
                for (i, (name, args)) in calls.into_iter().enumerate() {
                    let obs = manager
                        .call_tool_t(AiToolCall {
                            name: name.into(),
                            args: serde_json::from_value(args).unwrap(),
                            call_id: "test-call".into(),
                        })
                        .await
                        .unwrap();
                    if unrestricted {
                        let Observation::Success { content, .. } = obs else {
                            panic!("{name}: {obs:?}");
                        };
                        let content = content.as_str().expect("text observation");
                        if name == "read_file" && i == 0 {
                            assert!(content.contains("outside-original"), "{content}");
                        }
                        if name == "read_file" && i == 1 {
                            // The same file spelled another way: one line.
                            assert_eq!(
                                content,
                                "`../fixture.txt` is unchanged; same as the result of call test-call above."
                            );
                        }
                        if name == TOOL_SHELL {
                            assert!(
                                content
                                    .replace('\\', "/")
                                    .contains(&outside.to_string_lossy().replace('\\', "/")),
                                "{content}"
                            );
                        }
                    } else {
                        let Observation::Error { message, .. } = obs else {
                            panic!("{name} escaped workspace: {obs:?}");
                        };
                        assert!(
                            message.contains("policy") || message.contains("workspace scope"),
                            "{message}"
                        );
                    }
                }
                assert_eq!(outside.join("created.txt").exists(), unrestricted);
                assert_eq!(
                    std::fs::read_to_string(outside.join("fixture.txt")).unwrap(),
                    if unrestricted {
                        "outside-edited"
                    } else {
                        "outside-original"
                    },
                );
                let obs = manager
                    .call_tool_t(AiToolCall {
                        name: "write_file".into(),
                        args: serde_json::from_value(
                            json!({"path": "local.txt", "content": "local"}),
                        )
                        .unwrap(),
                        call_id: "local-call".into(),
                    })
                    .await
                    .unwrap();
                assert!(matches!(obs, Observation::Success { .. }), "{obs:?}");
                assert_eq!(
                    std::fs::read_to_string(env.workdir.join("local.txt")).unwrap(),
                    "local"
                );
                let obs = manager
                    .call_tool(
                        exec_call(if cfg!(windows) {
                            "[Console]::Write((Get-Location).ProviderPath)"
                        } else {
                            "pwd"
                        }),
                        ToolCallCtx::noop(),
                    )
                    .await
                    .unwrap();
                let Observation::Success { content, .. } = obs else {
                    panic!("{obs:?}")
                };
                let content = content.as_str().expect("text observation");
                assert!(
                    content
                        .replace('\\', "/")
                        .contains(&env.workdir.to_string_lossy().replace('\\', "/")),
                    "{content}"
                );
            }
        }
    }

    #[tokio::test]
    async fn documented_filesystem_policy_survives_resume() {
        let env = Env::new();
        let doc = include_str!("../../../../product/xllm/PRD.md").replace("\r\n", "\n");
        let template = doc
            .split("#### 4.9.1 ")
            .nth(1)
            .unwrap()
            .split("```yaml\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        env.write("project/.llm_context", template);
        let disabled = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("q"),
            TaskOverrides {
                tools: Some(false),
                ..env.overrides()
            },
            &env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .unwrap();
        assert!(!disabled.tools.enabled);
        assert!(disabled.tools.native.is_empty());
        assert!(disabled.manager.tools.is_empty());
        let llm = ScriptedLlm::new(vec![
            tool_call(
                "write_file",
                json!({"path": "../shared.txt", "content": "before-resume"}),
                "write",
            ),
            Err(LLMComputeError::provider(
                ProviderFailure::Transient,
                "temporary outage",
            )),
        ]);
        let outcome = env
            .run(
                TaskInput::question("edit shared file"),
                env.overrides(),
                llm.clone(),
            )
            .await
            .unwrap();
        assert!(matches!(outcome, RunOutcome::Paused(_)), "{outcome:?}");
        let record = outcome.record();
        assert_eq!(
            record.config.tools.filesystem_policy,
            FilesystemPolicy::Unrestricted
        );
        assert!(system_text(&llm.seen()[0]).contains("may access paths outside"));
        assert_eq!(
            std::fs::read_to_string(env.project().join("shared.txt")).unwrap(),
            "before-resume"
        );
        env.write(
            "project/.llm_context",
            "tools:\n  enabled: true\n  filesystem_policy: workspace\n",
        );
        let llm = ScriptedLlm::new(vec![
            tool_call(
                "edit_file",
                json!({"path": "../shared.txt", "old_string": "before-resume", "new_string": "after-resume"}),
                "edit",
            ),
            tool_call(
                TOOL_SHELL,
                json!({"command": if cfg!(windows) { "[IO.File]::WriteAllText((Join-Path (Get-Location).ProviderPath 'resumed-cwd.txt'), (Get-Location).ProviderPath)" } else { "pwd > resumed-cwd.txt" }, "cwd": ".."}),
                "exec",
            ),
            text("done"),
        ]);
        let ResumeStart::Run(mut run) = XllmRun::resume(
            &env.store(),
            Some(&record.run_id),
            None,
            ResumeLimits::default(),
            env.deps(llm.clone()),
        )
        .await
        .unwrap() else {
            panic!("expected resumable run")
        };
        let outcome = run.execute().await.unwrap();
        assert!(matches!(outcome, RunOutcome::Completed(_)), "{outcome:?}");
        assert_eq!(
            outcome.record().config.tools.filesystem_policy,
            FilesystemPolicy::Unrestricted
        );
        assert_eq!(
            std::fs::read_to_string(env.project().join("shared.txt")).unwrap(),
            "after-resume"
        );
        let cwd = std::fs::read_to_string(env.project().join("resumed-cwd.txt")).unwrap();
        assert_eq!(
            Path::new(cwd.trim()).canonicalize().unwrap(),
            env.project().canonicalize().unwrap()
        );
    }

    fn exec_manager(workdir: &Path) -> XllmToolManager {
        let mut manager =
            XllmToolManager::new(workdir.to_path_buf(), "run-test", LoopModel::FunctionCall);
        // A budget beyond the timeout: `shell` waits for its command.
        let shell = ShellSettings {
            wait_ms: u64::MAX,
            ..Default::default()
        };
        for t in builtin_bash_group(
            workdir,
            FilesystemPolicy::Workspace,
            None,
            Arc::new(LocalFileBackend),
            &shell,
            ShellRuntimeNote::native(),
            manager.tasks(),
            false,
            ShellExtras::default(),
        ) {
            manager.register(t, "groupname:bash").expect("register");
        }
        manager
    }

    trait CallT {
        async fn call_tool_t(&self, call: AiToolCall) -> Result<Observation, ToolDispatchError>;
    }
    impl CallT for XllmToolManager {
        async fn call_tool_t(&self, call: AiToolCall) -> Result<Observation, ToolDispatchError> {
            self.call_tool(call, ToolCallCtx::noop()).await
        }
    }

    fn exec_call(command: &str) -> AiToolCall {
        AiToolCall {
            name: TOOL_SHELL.to_string(),
            args: HashMap::from([("command".to_string(), Value::String(command.to_string()))]),
            call_id: "c1".to_string(),
        }
    }

    /// Resume (F12): the call a previous executor may have started is
    /// looked up by call id — a `shell` command that recorded its exit
    /// answers with that result and does not run again; a tool that is not
    /// idempotent answers "result unknown"; an idempotent one runs.
    #[tokio::test]
    async fn a_recovering_call_is_found_by_call_id_not_replayed() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = exec_manager(dir.path());
        let run_dir = dir.path().join("runs").join("run-test");
        manager.bind_run_dir("run-test", Some(run_dir.clone()));
        let exec = run_dir.join("exec").join("c1");
        std::fs::create_dir_all(&exec).unwrap();
        std::fs::write(exec.join("command"), "echo done").unwrap();
        std::fs::write(exec.join("stdout"), "done\n").unwrap();
        std::fs::write(exec.join("exit"), "0").unwrap();
        let marker = dir.path().join("ran-again");
        manager.set_recovering("c1", "unknown".into());
        let obs = manager
            .call_tool_t(exec_call(&format!("touch {}", marker.display())))
            .await
            .unwrap();
        let Observation::Success { content, .. } = obs else {
            panic!("{obs:?}")
        };
        assert!(content.as_str().unwrap().contains("exited with code 0"), "{content}");
        assert!(!marker.exists(), "a found call is not run again");

        std::fs::write(dir.path().join("a.txt"), "old").unwrap();
        let edit = AiToolCall {
            name: TOOL_EDIT_FILE.into(),
            args: HashMap::from([
                ("path".to_string(), json!("a.txt")),
                ("old_string".to_string(), json!("old")),
                ("new_string".to_string(), json!("new")),
            ]),
            call_id: "c2".into(),
        };
        manager.set_recovering("c2", "edit_file effect unknown".into());
        let obs = manager.call_tool_t(edit.clone()).await.unwrap();
        assert!(
            matches!(&obs, Observation::Unresolved { effect_unknown: true, reason, .. } if reason == "edit_file effect unknown"),
            "{obs:?}"
        );
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "old");
        // Only that one dispatch is answered so; the next is a new call.
        let obs = manager.call_tool_t(edit).await.unwrap();
        assert!(matches!(obs, Observation::Success { .. }), "{obs:?}");

        let read = AiToolCall {
            name: "read_file".into(),
            args: HashMap::from([("path".to_string(), json!("a.txt"))]),
            call_id: "c3".into(),
        };
        manager.set_recovering("c3", "unknown".into());
        let obs = manager.call_tool_t(read).await.unwrap();
        assert!(matches!(obs, Observation::Success { .. }), "idempotent: {obs:?}");
    }

    struct WaitDeadlines(StdMutex<Vec<u64>>);

    #[async_trait]
    impl RunningTaskResolver for WaitDeadlines {
        async fn state(&self, _: &str) -> TaskState {
            TaskState::Running {
                brief: "remote job".into(),
                elapsed_ms: 0,
                output_tail: String::new(),
                cancellable: false,
            }
        }

        async fn wait(&self, task_id: &str, until_ms: Option<u64>) -> TaskState {
            self.0.lock().unwrap().push(until_ms.expect("wait deadline"));
            self.state(task_id).await
        }

        async fn cancel(
            &self,
            task_id: &str,
        ) -> Result<TaskState, crate::task_model::CancelUnsupported> {
            Err(crate::task_model::CancelUnsupported {
                task_id: task_id.into(),
            })
        }

        async fn active(&self) -> Vec<crate::task_model::TaskBrief> {
            Vec::new()
        }
    }

    struct PendingTool;

    #[async_trait]
    impl AgentTool for PendingTool {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "pending_tool".into(),
                description: "hands its work to a task".into(),
                args_schema: json!({"type": "object"}),
                output_schema: json!({"type": "object"}),
                usage: None,
            }
        }

        fn calling(&self) -> crate::CallingConventions {
            crate::CallingConventions::ALL
        }

        async fn call(
            &self,
            _: &SessionRuntimeContext,
            args: Value,
        ) -> Result<AgentToolResult, AgentToolError> {
            let mut res = AgentToolResult::from_details(json!({}))
                .with_status(AgentToolStatus::Pending)
                .with_task_id("t-remote");
            if let Some(secs) = args.get("check_after").and_then(Value::as_u64) {
                res = res.with_check_after(secs);
            }
            Ok(res)
        }
    }

    /// `check_after` only shortens the in-call wait: the budget caps a
    /// larger one, a smaller one takes effect, none waits the budget.
    #[tokio::test]
    async fn check_after_takes_the_minimum_with_the_wait_budget() {
        let dir = tempfile::tempdir().unwrap();
        let deadlines = Arc::new(WaitDeadlines(StdMutex::new(Vec::new())));
        let mut manager = XllmToolManager::with_run_binding(
            dir.path().to_path_buf(),
            "run-test",
            LoopModel::FunctionCall,
            new_run_binding_slot(),
            InProcessTaskManager::new(),
            Some(deadlines.clone()),
        );
        manager.set_task_wait_ms(10_000);
        manager
            .register(Arc::new(PendingTool), "name:pending_tool")
            .unwrap();
        for (check_after, expected_ms) in [(Some(60), 10_000), (Some(2), 2_000), (None, 10_000)] {
            let mut args = HashMap::new();
            if let Some(secs) = check_after {
                args.insert("check_after".to_string(), json!(secs));
            }
            let before = crate::now_ms();
            let obs = manager
                .call_tool_t(AiToolCall {
                    name: "pending_tool".into(),
                    args,
                    call_id: "c1".into(),
                })
                .await
                .unwrap();
            let after = crate::now_ms();
            assert!(matches!(obs, Observation::Success { .. }), "{obs:?}");
            let until = deadlines.0.lock().unwrap().pop().unwrap();
            assert!(
                until >= before + expected_ms && until <= after + expected_ms,
                "check_after {check_after:?}: waited {} ms",
                until - before
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_deadline_cancels_running_shell_and_kills_it() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("survived");
        let manager = exec_manager(dir.path());
        let ctx = ToolCallCtx {
            abort: llm_context::InferenceAbortToken::noop(),
            deadline_ms: Some(crate::now_ms() + 1000),
            wrap_up: false,
        };
        let started = std::time::Instant::now();
        let obs = manager
            .call_tool(
                exec_call(&format!("sleep 2; touch {}", marker.display())),
                ctx,
            )
            .await
            .unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
        match obs {
            Observation::Cancelled {
                reason,
                effect_unknown,
                ..
            } => {
                assert!(reason.contains("total time limit"), "{reason}");
                assert!(!effect_unknown);
            }
            other => panic!("unexpected {other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert!(!marker.exists(), "cancelled shell kept running");
    }

    #[tokio::test]
    async fn interrupt_cancels_running_shell() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Arc::new(exec_manager(dir.path()));
        let handle = LLMContextInterruptHandle::standalone();
        let ctx = ToolCallCtx {
            abort: handle.token(),
            deadline_ms: None,
            wrap_up: false,
        };
        let m = manager.clone();
        let call = tokio::spawn(async move { m.call_tool(exec_call("sleep 30"), ctx).await });
        tokio::time::sleep(Duration::from_millis(200)).await;
        handle.interrupt("test");
        let obs = tokio::time::timeout(Duration::from_secs(5), call)
            .await
            .expect("cancel must be prompt")
            .unwrap()
            .unwrap();
        match obs {
            Observation::Cancelled { reason, .. } => {
                assert!(reason.contains("interrupted"), "{reason}")
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn auto_mode_turns_a_long_command_into_a_task() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = XllmToolManager::new(
            dir.path().to_path_buf(),
            "run-test",
            LoopModel::FunctionCall,
        );
        let shell = ShellSettings {
            wait_ms: 200,
            ..Default::default()
        };
        for t in builtin_bash_group(
            dir.path(),
            FilesystemPolicy::Workspace,
            None,
            Arc::new(LocalFileBackend),
            &shell,
            ShellRuntimeNote::native(),
            manager.tasks(),
            false,
            ShellExtras::default(),
        ) {
            manager.register(t, "groupname:bash").expect("register");
        }
        for t in task_tools(manager.resolver()) {
            manager.register(t, "groupname:bash").expect("register");
        }
        let obs = manager
            .call_tool(
                exec_call("echo early; sleep 1; echo late"),
                ToolCallCtx::noop(),
            )
            .await
            .unwrap();
        let Observation::Success { content, host, .. } = obs else {
            panic!("{obs:?}")
        };
        let text = content.as_str().unwrap();
        assert!(text.contains("still running"), "{text}");
        assert!(text.contains("early"), "{text}");
        let task_id = ToolResultView::from_host(&host)
            .unwrap()
            .task_id
            .expect("task id");
        assert_eq!(task_id, "local:shell:c1");
        let obs = manager
            .call_tool(
                AiToolCall {
                    name: crate::tasks::TOOL_WAIT_TASK.into(),
                    args: HashMap::from([
                        ("task_id".to_string(), Value::String(task_id.clone())),
                        ("wait_ms".to_string(), json!(5000)),
                    ]),
                    call_id: "c2".into(),
                },
                ToolCallCtx::noop(),
            )
            .await
            .unwrap();
        let Observation::Success { content, host, .. } = obs else {
            panic!("{obs:?}")
        };
        // The task's end reads like the call had ended within its wait.
        assert_eq!(content.as_str().unwrap(), "early\nlate\n", "{content}");
        assert_eq!(ToolResultView::from_host(&host).unwrap().return_code, Some(0));
        let dir_obs = manager
            .call_tool(
                AiToolCall {
                    name: crate::tasks::TOOL_GET_TASK_STATE.into(),
                    args: HashMap::from([("task_id".to_string(), Value::String(task_id))]),
                    call_id: "c3".into(),
                },
                ToolCallCtx::noop(),
            )
            .await
            .unwrap();
        assert!(matches!(dir_obs, Observation::Success { .. }));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bash_core_follows_tasks_through_the_cli_bridge() {
        let env = Env::new();
        let cfg = json!({
            "tools": {
                "enabled": true,
                "tools": [{"groupname": "bash_core"}],
            },
            "runtime": {"task_wait_ms": 200}
        });
        // Without a task command the group keeps the task tools.
        let deps = env.deps(ScriptedLlm::new(vec![]));
        let hosted = XllmTask::prepare_hosted(&env.workdir, &cfg, "s.json", "", &deps)
            .await
            .unwrap();
        let names: Vec<String> = hosted.config.tools.native.iter().map(|t| t.name.clone()).collect();
        assert_eq!(
            names,
            ["read", "write_file", "edit_file", "shell", "wait_task", "get_task_state", "cancel_task"]
        );
        // With one: four tools, and commands reach the run's tasks.
        let mut deps = env.deps(ScriptedLlm::new(vec![]));
        deps.task_cli = Some("agent-session task".into());
        deps.shell_note = Some("PATH provides `agent-session`.".into());
        let hosted = XllmTask::prepare_hosted(&env.workdir, &cfg, "s.json", "", &deps)
            .await
            .unwrap();
        let names: Vec<String> = hosted.config.tools.native.iter().map(|t| t.name.clone()).collect();
        assert_eq!(names, ["read", "write_file", "edit_file", "shell"]);
        let shell = hosted
            .config
            .tools
            .native
            .iter()
            .find(|t| t.name == "shell")
            .unwrap();
        assert!(shell.description.contains("`agent-session task wait <task_id>`"), "{}", shell.description);
        assert!(shell.description.ends_with("PATH provides `agent-session`."), "{}", shell.description);
        assert!(!shell.description.contains("wait_task"), "{}", shell.description);

        let manager = hosted.manager;
        let call = |command: &str, id: &str| AiToolCall {
            name: TOOL_SHELL.into(),
            args: HashMap::from([("command".to_string(), Value::String(command.into()))]),
            call_id: id.into(),
        };
        let obs = manager
            .call_tool(call(&format!("printf %s \"${}\"", crate::task_bridge::ENV_TASK_ENDPOINT), "c0"), ToolCallCtx::noop())
            .await
            .unwrap();
        let Observation::Success { content, .. } = obs else { panic!("{obs:?}") };
        let endpoint = content.as_str().unwrap().lines().last().unwrap_or_default().trim().to_string();
        assert!(endpoint.starts_with('@') || endpoint.starts_with('/'), "{content}");

        let obs = manager
            .call_tool(call("echo early; sleep 1; echo late", "c1"), ToolCallCtx::noop())
            .await
            .unwrap();
        let Observation::Success { content, host, .. } = obs else { panic!("{obs:?}") };
        let text = content.as_str().unwrap();
        assert!(text.contains("it continues as task local:shell:c1"), "{text}");
        assert!(text.contains("<runtime_hints>\n- A task is followed with `agent-session task wait <task_id>"), "{text}");
        let task_id = ToolResultView::from_host(&host).unwrap().task_id.unwrap();
        let req = |op, wait_ms| crate::task_bridge::TaskBridgeRequest {
            op,
            task_id: task_id.clone(),
            wait_ms,
        };
        let running = crate::task_bridge::call(&endpoint, &req(crate::task_bridge::TaskOp::State, None))
            .await
            .unwrap();
        assert_eq!(running.state, "running", "{running:?}");
        assert!(running.text.contains("agent-session task state"), "{}", running.text);
        let done = crate::task_bridge::call(&endpoint, &req(crate::task_bridge::TaskOp::Wait, Some(5000)))
            .await
            .unwrap();
        assert_eq!(done.state, "finished", "{done:?}");
        assert_eq!(done.exit_code(), 0);
        // The very text the task tools return for the same state.
        let state = manager.resolver().state(&task_id).await;
        let Observation::Success { content, .. } =
            crate::task_model::task_state_observation("", &task_id, &state)
        else {
            panic!()
        };
        assert_eq!(done.text, content.as_str().unwrap());
        assert!(done.text.contains("late"), "{}", done.text);
        let unknown = crate::task_bridge::call(
            &endpoint,
            &crate::task_bridge::TaskBridgeRequest {
                op: crate::task_bridge::TaskOp::Cancel,
                task_id: "local:shell:nope".into(),
                wait_ms: None,
            },
        )
        .await
        .unwrap();
        assert_ne!(unknown.exit_code(), 0, "{unknown:?}");
        // The bridge ends with the run's tools.
        drop(manager);
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(crate::task_bridge::call(&endpoint, &req(crate::task_bridge::TaskOp::State, None))
            .await
            .is_err());
    }

    /// A session host (simple Work Session TODO §3.1 / §3.6 / §3.8): the
    /// wait is the runtime's (no `wait_ms`, no `wait_task`), the standard
    /// tools take an optional intent, the task followup is said once and a
    /// file read again unchanged is one line.
    #[cfg(unix)]
    #[tokio::test]
    async fn session_host_shell_is_followed_by_input() {
        let env = Env::new();
        std::fs::write(env.workdir.join("notes.txt"), "alpha\nbeta\n").unwrap();
        let cfg = json!({
            "tools": { "enabled": true, "tools": [{"groupname": "bash"}] },
            "runtime": {"task_wait_ms": 200}
        });
        let mut deps = env.deps(ScriptedLlm::new(vec![]));
        deps.host_protocol = HostProtocolFlavor::Session {
            intro: "intro".into(),
        };
        let hosted = XllmTask::prepare_hosted(&env.workdir, &cfg, "s.json", "", &deps)
            .await
            .unwrap();
        let names: Vec<String> = hosted.config.tools.native.iter().map(|t| t.name.clone()).collect();
        assert_eq!(
            names,
            ["read_file", "write_file", "edit_file", "shell", "cancel_task"]
        );
        let manager = hosted.manager;
        let specs = manager.list_tool_specs();
        let shell = specs.iter().find(|t| t.name == TOOL_SHELL).unwrap();
        assert!(shell.args_schema["properties"].get("wait_ms").is_none(), "{}", shell.args_schema);
        assert!(!shell.description.contains("wait_ms"), "{}", shell.description);
        assert!(shell.description.contains("comes back to you as input"), "{}", shell.description);
        assert!(shell.args_schema["properties"]["intent"].is_object());
        assert_eq!(shell.args_schema["required"], json!(["command"]));
        let cancel = specs.iter().find(|t| t.name == "cancel_task").unwrap();
        assert!(cancel.args_schema["properties"].get("intent").is_none());

        let call = |command: &str, id: &str, intent: Option<&str>| {
            let mut args = HashMap::from([("command".to_string(), Value::String(command.into()))]);
            if let Some(i) = intent {
                args.insert("intent".to_string(), Value::String(i.into()));
            }
            AiToolCall {
                name: TOOL_SHELL.into(),
                args,
                call_id: id.into(),
            }
        };
        // A model-given wait_ms is not the model's to choose here.
        let mut long = call("sleep 1; echo built", "c1", Some("build it"));
        long.args.insert("wait_ms".into(), json!(5000));
        let obs = manager.call_tool(long, ToolCallCtx::noop()).await.unwrap();
        let Observation::Success { content, host, .. } = obs else { panic!("{obs:?}") };
        let text = content.as_str().unwrap();
        assert!(text.contains("it continues as task local:shell:c1"), "{text}");
        assert!(text.contains("<runtime_hints>") && text.contains("comes back to you as input"), "{text}");
        assert!(!text.contains("wait_task") && !text.contains("task wait"), "{text}");
        assert_eq!(manager.intent_of("c1").as_deref(), Some("build it"));
        assert_eq!(
            ToolResultView::from_host(&host).unwrap().hint_texts().len(),
            1,
            "the hint travels in the envelope too"
        );
        let obs = manager
            .call_tool(call("sleep 1; echo again", "c2", None), ToolCallCtx::noop())
            .await
            .unwrap();
        let Observation::Success { content, .. } = obs else { panic!("{obs:?}") };
        let text = content.as_str().unwrap();
        assert!(text.contains("local:shell:c2") && !text.contains("<runtime_hints>"), "said once: {text}");
        assert!(manager.intent_of("c2").is_none());

        let read = |id: &str| AiToolCall {
            name: crate::TOOL_READ_FILE.into(),
            args: HashMap::from([("path".to_string(), Value::String("notes.txt".into()))]),
            call_id: id.into(),
        };
        let first = manager.call_tool(read("r1"), ToolCallCtx::noop()).await.unwrap();
        let Observation::Success { content, .. } = first else { panic!("{first:?}") };
        assert!(content.as_str().unwrap().contains("beta"), "{content}");
        let again = manager.call_tool(read("r2"), ToolCallCtx::noop()).await.unwrap();
        let Observation::Success { content, .. } = again else { panic!("{again:?}") };
        assert_eq!(
            content.as_str().unwrap(),
            "`notes.txt` is unchanged; same as the result of call r1 above."
        );
        std::fs::write(env.workdir.join("notes.txt"), "alpha\ngamma\n").unwrap();
        let changed = manager.call_tool(read("r3"), ToolCallCtx::noop()).await.unwrap();
        let Observation::Success { content, .. } = changed else { panic!("{changed:?}") };
        assert!(content.as_str().unwrap().contains("gamma"), "{content}");
        // A rewritten history no longer holds the earlier read.
        manager.clear_dedup();
        let after = manager.call_tool(read("r4"), ToolCallCtx::noop()).await.unwrap();
        let Observation::Success { content, .. } = after else { panic!("{after:?}") };
        assert!(content.as_str().unwrap().contains("gamma"), "{content}");
    }

    #[tokio::test]
    async fn failed_exec_observation_carries_output() {
        let dir = tempfile::tempdir().unwrap();
        let manager = exec_manager(dir.path());
        let obs = manager
            .call_tool(
                exec_call(if cfg!(windows) {
                    "[Console]::Error.WriteLine('compile error: missing semicolon'); exit 2"
                } else {
                    "echo compile error: missing semicolon >&2; exit 2"
                }),
                ToolCallCtx::noop(),
            )
            .await
            .unwrap();
        match obs {
            Observation::Error { message, .. } => {
                assert!(message.starts_with("exit=2"), "{message}");
                assert!(message.contains("missing semicolon"), "{message}");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn exec_spec_advertises_xllm_limits() {
        let dir = tempfile::tempdir().unwrap();
        let manager = exec_manager(dir.path());
        let spec = manager.tools.get(TOOL_SHELL).unwrap().spec();
        assert_eq!(
            spec.args_schema["properties"]["timeout_ms"]["maximum"],
            EXEC_MAX_TIMEOUT_MS
        );
        assert!(spec
            .description
            .contains("Default timeout 1800s, max 3600s"));
    }

    fn context_refusal() -> Result<AiResponse, LLMComputeError> {
        Err(LLMComputeError::provider(
            ProviderFailure::ContextLimit,
            "context_length_exceeded",
        ))
    }

    #[tokio::test]
    async fn provider_context_refusal_compacts_and_continues_the_same_run() {
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![
            tool_call(TOOL_SHELL, json!({"command":"echo before-limit"}), "c1"),
            context_refusal(),
            text("done after compaction"),
        ]);
        let overrides = TaskOverrides {
            tools: Some(true),
            ..env.overrides()
        };
        let o = env
            .run(TaskInput::question("run it"), overrides, llm.clone())
            .await
            .unwrap();
        assert!(
            matches!(o, RunOutcome::Completed(_)),
            "{:?}",
            o.record().last_error
        );
        let rec = o.record();
        assert_eq!(rec.compactions, 1);
        let seen = llm.seen();
        assert_eq!(seen.len(), 3);
        // A small history is kept verbatim by the compressor: the retried
        // request carries the same transcript, the tool is not re-run.
        assert_eq!(seen[2].messages, seen[1].messages);
        let snap = env
            .store()
            .get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap())
            .unwrap();
        assert!(snap.state.suspended.is_none());
        assert_eq!(
            snap.request.input, seen[1].messages,
            "the rewrite is the new base"
        );
    }

    #[tokio::test]
    async fn repeated_context_refusals_fail_after_three_compactions() {
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![
            context_refusal(),
            context_refusal(),
            context_refusal(),
            context_refusal(),
        ]);
        let o = env
            .run(TaskInput::question("hello"), env.overrides(), llm.clone())
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Failed(_)));
        let rec = o.record();
        assert_eq!(rec.compactions, 3);
        assert_eq!(rec.last_error.as_ref().unwrap().kind, "context_capacity");
        assert_eq!(llm.calls(), 4);
    }

    #[tokio::test]
    async fn a_known_window_never_sends_a_request_that_cannot_fit() {
        let env = Env::new();
        env.write("project/.llm_context", "context_window: 50\n");
        let llm = ScriptedLlm::new(vec![text("never")]);
        let o = env
            .run(TaskInput::question("hello"), env.overrides(), llm.clone())
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Failed(_)));
        let rec = o.record();
        assert_eq!(rec.config.limits.context_window_tokens, Some(50));
        assert_eq!(rec.compactions, 3);
        assert_eq!(rec.last_error.as_ref().unwrap().kind, "context_capacity");
        assert_eq!(llm.calls(), 0, "nothing over the window is sent");
    }

    #[tokio::test]
    async fn context_yield_ratio_sets_the_compaction_threshold() {
        for (config, ratio, recorded) in [
            ("context_window: 100000\ncontext_yield_ratio: 0.5\n", 0.5, Some(0.5)),
            ("context_window: 100000\n", DEFAULT_CONTEXT_YIELD_RATIO, None),
        ] {
            let env = Env::new();
            env.write("project/.llm_context", config);
            let llm = ScriptedLlm::new(vec![text("done")]);
            let o = env
                .run(TaskInput::question("hello"), env.overrides(), llm)
                .await
                .unwrap();
            assert!(matches!(o, RunOutcome::Completed(_)), "{:?}", o.record().last_error);
            // Read back from run.json.
            let rec = env.store().read_record(&o.record().run_id).unwrap();
            assert_eq!(rec.config.limits.context_yield_ratio, recorded, "{config}");
            let snap = env
                .store()
                .get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap())
                .unwrap();
            assert_eq!(
                snap.request.budget.context_yield_threshold,
                Some(ContextThreshold::Ratio { value: ratio }),
                "{config}"
            );
        }
        assert_eq!(DEFAULT_CONTEXT_YIELD_RATIO, 0.8);
        // A record written before the key existed: the default ratio.
        let old: RunLimits = serde_json::from_value(json!({
            "max_tool_iterations": 4, "timeout_secs": 60, "llm_timeout_secs": 60,
            "context_window_tokens": 1000
        }))
        .unwrap();
        assert_eq!(old.context_yield_ratio, None);
        assert_eq!(
            context_yield_threshold(&old),
            Some(ContextThreshold::Ratio { value: 0.8 })
        );
        assert!(!serde_json::to_value(&old)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("context_yield_ratio"));
    }

    #[test]
    fn compaction_lands_below_the_yield_threshold() {
        let limits = |window: Option<u32>, ratio: Option<f32>| RunLimits {
            max_tokens: None,
            max_tool_iterations: 4,
            timeout_secs: 60,
            llm_timeout_secs: 60,
            context_window_tokens: window,
            context_yield_ratio: ratio,
            max_consecutive_errors: None,
        };
        assert_eq!(compaction_target_tokens(&limits(None, None)), 32_768);
        // 30% of the window, the default cap above it.
        assert_eq!(compaction_target_tokens(&limits(Some(20_000), None)), 6_000);
        assert_eq!(compaction_target_tokens(&limits(Some(400_000), None)), 32_768);
        // Never above half a low yield line.
        assert_eq!(compaction_target_tokens(&limits(Some(20_000), Some(0.5))), 5_000);
        assert_eq!(compaction_target_tokens(&limits(Some(20_000), Some(0.4))), 4_000);
    }

    #[tokio::test]
    async fn max_consecutive_errors_sets_the_error_policy() {
        let path = Path::new(".llm_context");
        let err = parse_llm_context_file(path, "max_consecutive_errors: 0\n").unwrap_err();
        assert!(err.to_string().contains("max_consecutive_errors"), "{err}");
        for (config, cap, recorded) in [("max_consecutive_errors: 6\n", 6, Some(6)), ("model: llm.chat\n", DEFAULT_MAX_CONSECUTIVE_ERRORS, None)] {
            let env = Env::new();
            env.write("project/.llm_context", config);
            let llm = ScriptedLlm::new(vec![text("done")]);
            let o = env.run(TaskInput::question("hello"), env.overrides(), llm).await.unwrap();
            assert!(matches!(o, RunOutcome::Completed(_)), "{:?}", o.record().last_error);
            let rec = env.store().read_record(&o.record().run_id).unwrap();
            assert_eq!(rec.config.limits.max_consecutive_errors, recorded, "{config}");
            let snap = env.store().get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap()).unwrap();
            assert_eq!(snap.request.error_policy.max_consecutive_errors, cap, "{config}");
        }
    }

    #[test]
    fn context_yield_ratio_must_be_in_zero_one() {
        let path = Path::new(".llm_context");
        for raw in [
            "context_yield_ratio: 1.5\n",
            "context_yield_ratio: 0\n",
            "context_yield_ratio: -0.2\n",
            "context_yield_ratio: high\n",
        ] {
            let err = parse_llm_context_file(path, raw).unwrap_err();
            assert!(matches!(err, XllmError::Config { .. }), "{raw}: {err}");
            assert!(err.to_string().contains("context_yield_ratio"), "{err}");
        }
        for (raw, ratio) in [("context_yield_ratio: 1\n", 1.0), ("context_yield_ratio: 0.25\n", 0.25)] {
            let file = parse_llm_context_file(path, raw).unwrap();
            assert_eq!(file.context_yield_ratio, Some(ratio));
        }
    }

    #[tokio::test]
    async fn context_yield_ratio_without_a_window_only_warns() {
        struct Warnings(StdMutex<Vec<String>>);
        impl RunObserver for Warnings {
            fn on_event(&self, _run_id: &str, event: RunEvent) {
                if let RunEvent::Warning(w) = event {
                    self.0.lock().unwrap().push(w);
                }
            }
        }
        let env = Env::new();
        env.write("project/.llm_context", "context_yield_ratio: 0.5\n");
        let warnings = Arc::new(Warnings(StdMutex::new(Vec::new())));
        let deps = env
            .deps(ScriptedLlm::new(vec![text("done")]))
            .with_observer(warnings.clone());
        let prepared = XllmTask::prepare(
            &env.workdir,
            TaskInput::question("hello"),
            env.overrides(),
            &deps,
        )
        .await
        .unwrap();
        let mut run = XllmRun::start(prepared, deps).await.unwrap();
        let o = run.execute().await.unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)), "{:?}", o.record().last_error);
        let warnings = warnings.0.lock().unwrap().clone();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("context_yield_ratio"), "{}", warnings[0]);
        assert!(warnings[0].contains("project/.llm_context"), "{}", warnings[0]);
        let rec = o.record();
        let snap = env
            .store()
            .get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap())
            .unwrap();
        assert_eq!(snap.request.budget.context_yield_threshold, None);
        assert_eq!(snap.request.budget.context_window_tokens, None);
    }

    #[tokio::test]
    async fn behavior_context_refusal_rewrites_the_materialized_steps() {
        let env = Env::new();
        env.write(
            "project/.llm_context",
            "loop_model: behavior\nresult_format: result.report\ntools:\n  enabled: true\n  tools2actions: true\n",
        );
        let llm = ScriptedLlm::new(vec![
            text("<response><intent>run</intent><actions><shell><![CDATA[echo behavior-88]]></shell></actions></response>"),
            context_refusal(),
            text("<response><report end=\"true\"><![CDATA[{\"report\":\"ok 88\"}]]></report></response>"),
        ]);
        let o = env
            .run(TaskInput::question("do it"), env.overrides(), llm.clone())
            .await
            .unwrap();
        assert!(
            matches!(o, RunOutcome::Completed(_)),
            "{:?}",
            o.record().last_error
        );
        let rec = o.record();
        assert_eq!(rec.compactions, 1);
        let seen = llm.seen();
        assert_eq!(seen.len(), 3);
        assert_eq!(
            seen[2].messages, seen[1].messages,
            "folded into the input verbatim"
        );
        let snap = env
            .store()
            .get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap())
            .unwrap();
        assert!(snap.state.steps.iter().all(|s| s.meta.step_index >= 1));
        assert_eq!(snap.state.next_step_index, 2, "step numbering continues");
    }

    #[tokio::test]
    async fn resume_takes_over_a_context_limit_snapshot() {
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
            ProviderFailure::Transient,
            "aicc down",
        ))]);
        let o = env
            .run(TaskInput::question("hello"), env.overrides(), llm)
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Paused(_)));
        let run_id = o.record().run_id.clone();
        let store = env.store();
        let publish = |snap: &LLMContextSnapshot| {
            let idx = store.put_snapshot(&run_id, snap).unwrap();
            let mut rec = store.read_record(&run_id).unwrap();
            rec.latest_snapshot_idx = Some(idx);
            store.write_record(&rec).unwrap();
        };
        let base = store
            .get_snapshot(&run_id, o.record().latest_snapshot_idx.unwrap())
            .unwrap();

        // Saved at the context limit: compacted, then continued.
        let mut limited = base;
        limited.state.suspended = Some(llm_context::state::Suspension {
            which: llm_context::outcome::ContextLimitKind::ProviderRefused,
            estimated_tokens: None,
            at_ms: now_ms(),
        });
        publish(&limited);
        let llm = ScriptedLlm::new(vec![text("taken over")]);
        let start = XllmRun::resume(
            &store,
            Some(&run_id),
            None,
            ResumeLimits::default(),
            env.deps(llm.clone()),
        )
        .await
        .unwrap();
        let ResumeStart::Run(mut run) = start else {
            panic!("expected run")
        };
        let o = run.execute().await.unwrap();
        assert!(
            matches!(o, RunOutcome::Completed(_)),
            "{:?}",
            o.record().last_error
        );
        assert_eq!(o.record().compactions, 1);
        assert_eq!(llm.calls(), 1);
    }

    #[tokio::test]
    async fn a_failing_compaction_reports_its_error_once() {
        let env = Env::new();
        let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
            ProviderFailure::Transient,
            "aicc down",
        ))]);
        let o = env
            .run(TaskInput::question("hello"), env.overrides(), llm)
            .await
            .unwrap();
        let run_id = o.record().run_id.clone();
        let store = env.store();
        let mut limited = store
            .get_snapshot(&run_id, o.record().latest_snapshot_idx.unwrap())
            .unwrap();
        limited
            .state
            .accumulated
            .push(AiMessage::text(AiRole::User, "material ".repeat(40_000)));
        limited.state.suspended = Some(llm_context::state::Suspension {
            which: llm_context::outcome::ContextLimitKind::ProviderRefused,
            estimated_tokens: None,
            at_ms: now_ms(),
        });
        let idx = store.put_snapshot(&run_id, &limited).unwrap();
        let mut rec = store.read_record(&run_id).unwrap();
        rec.latest_snapshot_idx = Some(idx);
        store.write_record(&rec).unwrap();
        let summarizer = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
            ProviderFailure::Transient,
            "summarizer down",
        ))]);
        let start = XllmRun::resume(
            &store,
            Some(&run_id),
            None,
            ResumeLimits::default(),
            env.deps(summarizer.clone()),
        )
        .await
        .unwrap();
        let ResumeStart::Run(mut run) = start else {
            panic!("expected run")
        };
        let o = run.execute().await.unwrap();
        assert!(matches!(o, RunOutcome::Failed(_)), "{:?}", o.status());
        let err = o.record().last_error.clone().unwrap();
        assert_eq!(err.kind, "context_compaction");
        assert_eq!(
            err.message.matches("context compaction failed").count(),
            1,
            "{}",
            err.message
        );
        assert!(err.message.contains("summarizer down"), "{}", err.message);
        assert_eq!(summarizer.calls(), 1);
    }

    #[tokio::test]
    async fn resume_keeps_the_artifacts_of_earlier_segments() {
        let env = Env::new();
        let overrides = TaskOverrides {
            tools: Some(true),
            ..env.overrides()
        };
        let llm = ScriptedLlm::new(vec![
            tool_call("write_file", json!({"path":"a.txt","content":"a"}), "c1"),
            Err(LLMComputeError::provider(
                ProviderFailure::Transient,
                "aicc down",
            )),
        ]);
        let o = env
            .run(TaskInput::question("write two files"), overrides, llm)
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Paused(_)), "{:?}", o.status());
        assert_eq!(o.record().artifacts.len(), 1);
        let llm = ScriptedLlm::new(vec![
            tool_call("write_file", json!({"path":"b.txt","content":"b"}), "c2"),
            text("both written"),
        ]);
        let start = XllmRun::resume(
            &env.store(),
            Some(&o.record().run_id),
            None,
            ResumeLimits::default(),
            env.deps(llm),
        )
        .await
        .unwrap();
        let ResumeStart::Run(mut run) = start else {
            panic!("expected run")
        };
        let done = run.execute().await.unwrap();
        assert!(
            matches!(done, RunOutcome::Completed(_)),
            "{:?}",
            done.status()
        );
        let names: Vec<&str> = done
            .record()
            .artifacts
            .iter()
            .map(|a| a.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(names, ["a.txt", "b.txt"]);
    }

    #[tokio::test]
    async fn host_wrap_up_tools_round_trip_through_the_run_snapshot() {
        // A host-assembled run whose host set wrap-up tools: the persisted
        // request carries them and xllm, resuming the run, honors them.
        let env = Env::new();
        let deps = env.deps(ScriptedLlm::new(vec![]));
        let hosted = XllmTask::prepare_hosted(
            &env.workdir,
            &json!({"tools": {"enabled": true}}),
            "s.json",
            "HOST",
            &deps,
        )
        .await
        .unwrap();
        let mut req = hosted.build_request(
            json!({"kind": "one_shot", "id": "t"}),
            "trace",
            "objective",
            "",
            vec![
                AiMessage::text(AiRole::System, hosted.prompt.system_prompt.clone()),
                AiMessage::text(AiRole::User, "finish up"),
            ],
        );
        assert!(req.tool_policy.wrap_up_tools.is_empty(), "the host's to set");
        req.tool_policy.wrap_up_tools = vec![TOOL_SHELL.into()];
        let mut snap = LLMContextSnapshot {
            state: llm_context::state::LLMContextState::from_request(&req, now_ms()),
            request: req,
        };
        snap.state.tool_iterations_left = 0;

        let store = env.store();
        store.ensure_writable().unwrap();
        let run_id = store.create_run().unwrap();
        let mut rec = hosted.new_record(
            &run_id,
            Some(&env.runs_dir),
            "finish up",
            HostRunInfo {
                assembled_by: "test-host".into(),
                session_id: None,
                runtime_kind: None,
                runtime_id: None,
                env_check: Value::Null,
                extra: Value::Null,
            },
        );
        rec.status = RunStatus::Paused;
        rec.latest_snapshot_idx = Some(store.put_snapshot(&run_id, &snap).unwrap());
        store.write_record(&rec).unwrap();
        let saved = store.get_snapshot(&run_id, rec.latest_snapshot_idx.unwrap()).unwrap();
        assert_eq!(saved.request.tool_policy.wrap_up_tools, [TOOL_SHELL]);
        assert_eq!(saved.request.tool_policy, snap.request.tool_policy);

        let llm = ScriptedLlm::new(vec![
            tool_call(TOOL_SHELL, json!({"command": "echo wrapped"}), "c1"),
            text("done"),
        ]);
        let start = XllmRun::resume(
            &store,
            Some(&run_id),
            None,
            ResumeLimits::default(),
            env.deps(llm.clone()),
        )
        .await
        .unwrap();
        let ResumeStart::Run(mut run) = start else {
            panic!("expected run")
        };
        let o = run.execute().await.unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)), "{:?}", o.record().last_error);
        let seen = llm.seen();
        assert_eq!(seen.len(), 2);
        for req in &seen {
            assert!(req.allow_tool_calls);
            assert_eq!(req.tool_names, [TOOL_SHELL], "only the wrap-up tool");
        }
        let rec = o.record();
        let last = store.get_snapshot(&run_id, rec.latest_snapshot_idx.unwrap()).unwrap();
        assert_eq!(last.state.tool_iterations_left, 0);
        assert_eq!(last.state.wrap_up_rounds_used, 1);
    }

    /// One-shot HTTP server answering every request with `status` + `body`.
    async fn serve_status(status: u16, body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 65536];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        format!("http://{addr}/v1")
    }

    async fn openai_infer_err(base: String) -> LLMComputeError {
        let client = OpenAiLlmClient::new(Some(base), Some("k".into()), BTreeMap::new()).unwrap();
        client
            .infer(LlmInferenceRequest {
                trace_id: None,
                messages: vec![AiMessage::text(AiRole::User, "hi")],
                model_alias: "m".into(),
                fallbacks: Vec::new(),
                temperature: None,
                max_completion_tokens: None,
                force_json: false,
                json_schema: None,
                provider_options: None,
                disable_capabilities: Vec::new(),
                tool_specs: Vec::new(),
                allow_tool_calls: false,
                route_group: None,
                abort: llm_context::InferenceAbortToken::noop(),
            })
            .await
            .unwrap_err()
    }

    #[tokio::test]
    async fn openai_401_403_are_credential_refusals() {
        for status in [401, 403] {
            let err = openai_infer_err(
                serve_status(status, r#"{"error":{"message":"invalid api key"}}"#).await,
            )
            .await;
            assert!(
                matches!(
                    &err,
                    LLMComputeError::Provider {
                        failure: ProviderFailure::Refused { code },
                        ..
                    } if code == REFUSED_CREDENTIALS
                ),
                "{status}: {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn openai_context_length_code_is_a_structured_context_limit() {
        let infer = openai_infer_err;
        let err = infer(
            serve_status(
                400,
                r#"{"error":{"code":"context_length_exceeded","message":"too long"}}"#,
            )
            .await,
        )
        .await;
        assert!(
            matches!(
                err,
                LLMComputeError::Provider {
                    failure: ProviderFailure::ContextLimit,
                    ..
                }
            ),
            "{err:?}"
        );
        // A 400 whose text merely mentions the context is not guessed.
        let err = infer(
            serve_status(
                400,
                r#"{"error":{"message":"maximum context length exceeded"}}"#,
            )
            .await,
        )
        .await;
        assert!(
            matches!(
                err,
                LLMComputeError::Provider {
                    failure: ProviderFailure::Permanent,
                    ..
                }
            ),
            "{err:?}"
        );
    }

    // ---- prompt mechanics TODO A1, B1–B3, D2, D3 ----------------------

    fn call(name: &str, id: &str, args: Value) -> AiToolCall {
        AiToolCall {
            name: name.into(),
            args: serde_json::from_value(args).unwrap(),
            call_id: id.into(),
        }
    }

    fn text_of(obs: &Observation) -> String {
        match obs {
            Observation::Success { content, .. } => content.as_str().unwrap().to_string(),
            Observation::Error { message, .. } => message.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn envelope(obs: &Observation) -> ToolResultView {
        match obs {
            Observation::Success { host, .. } | Observation::Error { host, .. } => {
                ToolResultView::from_host(host).expect("envelope")
            }
            other => panic!("{other:?}"),
        }
    }

    fn within_budget(text: &str) -> bool {
        llm_context::deps::Tokenizer::count_tokens(&llm_context::deps::ByteHeuristicTokenizer, text)
            <= crate::text_budget::RESULT_BUDGET_TOKENS
    }

    #[derive(Debug)]
    struct BigObject;

    #[async_trait]
    impl crate::read_tool::UrlReader for BigObject {
        async fn read_url(
            &self,
            _ctx: &SessionRuntimeContext,
            url: &str,
            _property: Option<&str>,
        ) -> Result<crate::read_tool::UrlContent, AgentToolError> {
            let text = (1..=20_000)
                .map(|i| format!("row {i}: {}", "v".repeat(40)))
                .collect::<Vec<_>>()
                .join("\n");
            Ok(crate::read_tool::UrlContent {
                text,
                details: json!({"object": url.trim_end_matches('/'), "version": "7"}),
            })
        }
    }

    fn read_manager(workdir: &Path) -> XllmToolManager {
        let mut manager = exec_manager(workdir);
        let read = crate::read_tool::ReadTool::new(crate::FileToolConfig::new(workdir))
            .with_urls(Some(Arc::new(BigObject)));
        manager.register(Arc::new(read), "test").expect("register read");
        let cfg = crate::FileToolConfig::new(workdir);
        manager
            .register(
                Arc::new(TypedToolHandle::new(crate::GlobTool::new(cfg.clone()).with_max_results(5))),
                "test",
            )
            .expect("register glob");
        manager
            .register(Arc::new(TypedToolHandle::new(crate::GrepTool::new(cfg))), "test")
            .expect("register grep");
        manager
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_huge_stdout_stays_within_the_budget_and_names_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager =
            XllmToolManager::new(dir.path().to_path_buf(), "run-test", LoopModel::FunctionCall);
        let shell = ShellSettings {
            wait_ms: u64::MAX,
            ..Default::default()
        };
        let extras = ShellExtras {
            run: Some(manager.run_binding()),
            ..Default::default()
        };
        let runner = Arc::new(
            crate::llm_bash::LocalProcessBashRunner::new().with_run_binding(manager.run_binding()),
        );
        for t in builtin_bash_group(
            dir.path(),
            FilesystemPolicy::Workspace,
            Some(runner),
            Arc::new(LocalFileBackend),
            &shell,
            ShellRuntimeNote::native(),
            manager.tasks(),
            false,
            extras,
        ) {
            manager.register(t, "groupname:bash").expect("register");
        }
        let runs = dir.path().join("runs");
        manager.bind_run_dir("run-test", Some(runs.join("run-test")));
        let obs = manager
            .call_tool_t(call(
                TOOL_SHELL,
                "big",
                json!({"command": "head -c 300000 /dev/zero | tr '\\0' 'x'; echo; echo END"}),
            ))
            .await
            .unwrap();
        let text = text_of(&obs);
        assert!(within_budget(&text), "{} bytes", text.len());
        let stdout = runs.join("run-test/exec/big/stdout");
        assert!(
            text.contains(&format!("bytes omitted; full stdout: {}]…", stdout.display())),
            "{}",
            &text[15000.min(text.len())..15600.min(text.len())]
        );
        assert!(text.trim_end().ends_with("END"), "the tail is kept");
        assert_eq!(std::fs::metadata(&stdout).unwrap().len(), 300_005);
    }

    #[tokio::test]
    async fn a_one_megabyte_line_is_cut_and_says_how_to_read_on() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("min.js"), "x".repeat(1 << 20)).unwrap();
        let manager = exec_manager(dir.path());
        let obs = manager
            .call_tool_t(call(crate::TOOL_READ_FILE, "r1", json!({"path": "min.js"})))
            .await
            .unwrap();
        let text = text_of(&obs);
        assert!(within_budget(&text), "{} bytes", text.len());
        let tail = &text[text.len() - 400..];
        assert!(text.contains("[line 1 has 1048576 bytes, the first "), "{tail}");
        assert!(text.contains("| cut -b "), "{tail}");
        let summary = envelope(&obs).summary;
        assert!(
            summary.contains("shown lines 1–1 of 1") && summary.contains("line 1 cut at"),
            "{summary}"
        );
    }

    #[tokio::test]
    async fn a_big_object_stays_within_the_budget_and_pages_by_range() {
        let dir = tempfile::tempdir().unwrap();
        let manager = read_manager(dir.path());
        let obs = manager
            .call_tool_t(call(
                crate::TOOL_READ,
                "o1",
                json!({"uri": "https://example.com/big", "property": "rows"}),
            ))
            .await
            .unwrap();
        let text = text_of(&obs);
        assert!(within_budget(&text), "{} bytes", text.len());
        let tail = &text[text.len().saturating_sub(700)..];
        assert!(text.contains("not shown: read again with range=201-400]"), "{tail}");
        assert!(text.contains("same uri (and property)"), "{tail}");
    }

    #[tokio::test]
    async fn truncation_markers_say_what_comes_next_and_the_paging_hint_shows_once() {
        let dir = tempfile::tempdir().unwrap();
        let lines = |n: usize| (1..=n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        std::fs::write(dir.path().join("a.txt"), lines(500)).unwrap();
        std::fs::write(dir.path().join("b.txt"), lines(300)).unwrap();
        for i in 0..8 {
            std::fs::write(dir.path().join(format!("f{i}.md")), "needle\n").unwrap();
        }
        let manager = read_manager(dir.path());
        let first = text_of(
            &manager
                .call_tool_t(call(crate::TOOL_READ_FILE, "r1", json!({"path": "a.txt"})))
                .await
                .unwrap(),
        );
        assert!(
            first.contains("[lines 201–500 not shown: read again with range=201-400]"),
            "{first}"
        );
        assert!(
            first.contains("<runtime_hints>") && first.contains("`range` reads any part"),
            "{first}"
        );
        let second = text_of(
            &manager
                .call_tool_t(call(crate::TOOL_READ_FILE, "r2", json!({"path": "b.txt"})))
                .await
                .unwrap(),
        );
        assert!(
            second.contains("[lines 201–300 not shown: read again with range=201-300]"),
            "{second}"
        );
        assert!(!second.contains("<runtime_hints>"), "said once: {second}");
        // A window shown in full that ends before the file does says so.
        let window = text_of(
            &manager
                .call_tool_t(call(crate::TOOL_READ_FILE, "r3", json!({"path": "a.txt", "range": "1-200"})))
                .await
                .unwrap(),
        );
        assert!(
            window.ends_with("\n[shown lines 1–200 of 500; the next lines: range=201-400]"),
            "{}",
            &window[window.len() - 120..]
        );
        let glob = text_of(
            &manager
                .call_tool_t(call(crate::TOOL_GLOB, "g1", json!({"pattern": "*.md"})))
                .await
                .unwrap(),
        );
        assert!(glob.contains("[1–5 of 8 files listed: the next page is offset=5]"), "{glob}");
        let next = text_of(
            &manager
                .call_tool_t(call(crate::TOOL_GLOB, "g2", json!({"pattern": "*.md", "offset": 5})))
                .await
                .unwrap(),
        );
        assert_eq!(next.lines().count(), 3, "{next}");
        if which_rg() {
            let grep = text_of(
                &manager
                    .call_tool_t(call(
                        crate::TOOL_GREP,
                        "s1",
                        json!({"pattern": "needle", "head_limit": 3}),
                    ))
                    .await
                    .unwrap(),
            );
            assert!(
                grep.contains("[1–3 of 8 files shown: the next page is offset=3 head_limit=3]"),
                "{grep}"
            );
        }
    }

    fn which_rg() -> bool {
        std::process::Command::new("rg").arg("--version").output().is_ok()
    }

    #[tokio::test]
    async fn summaries_of_the_builtin_tools_read_on_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let body = (1..=300).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        std::fs::write(dir.path().join("a.txt"), &body).unwrap();
        let manager = read_manager(dir.path());
        let mut calls = vec![
            call(crate::TOOL_READ_FILE, "1", json!({"path": "a.txt"})),
            call(crate::TOOL_READ, "2", json!({"uri": "a.txt", "range": "10-20"})),
            call(
                crate::TOOL_EDIT_FILE,
                "3",
                json!({"path": "a.txt", "old_string": "line 7\n", "new_string": "line seven\n"}),
            ),
            call(crate::TOOL_WRITE_FILE, "4", json!({"path": "b.txt", "content": "x\ny\n"})),
            call(crate::TOOL_GLOB, "5", json!({"pattern": "*.txt"})),
        ];
        if which_rg() {
            calls.push(call(crate::TOOL_GREP, "6", json!({"pattern": "line", "output_mode": "content"})));
            calls.push(call(crate::TOOL_GREP, "7", json!({"pattern": "line", "output_mode": "count"})));
            calls.push(call(crate::TOOL_GREP, "8", json!({"pattern": "line"})));
        }
        for c in calls {
            let name = c.name.clone();
            let obs = manager.call_tool_t(c).await.unwrap();
            let view = envelope(&obs);
            assert!(!view.summary.contains("```"), "{name}: {}", view.summary);
            assert!(view.summary.lines().count() <= 3, "{name}: {}", view.summary);
            assert!(!view.summary.trim().is_empty(), "{name}");
        }
    }

    #[tokio::test]
    async fn four_spellings_of_one_file_are_one_read() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "fn main() {}\n").unwrap();
        let manager = read_manager(dir.path());
        let abs = dir.path().join("a.rs");
        let uris = [
            "a.rs".to_string(),
            "./a.rs".to_string(),
            abs.display().to_string(),
            format!("file://{}", abs.display()),
        ];
        let mut full = 0;
        for (i, uri) in uris.iter().enumerate() {
            let text = text_of(
                &manager
                    .call_tool_t(call(crate::TOOL_READ, &format!("r{i}"), json!({"uri": uri})))
                    .await
                    .unwrap(),
            );
            if text.contains("fn main") {
                full += 1;
            } else {
                assert_eq!(text, format!("`{uri}` is unchanged; same as the result of call r0 above."));
            }
        }
        assert_eq!(full, 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_that_returns_dedup_is_answered_in_one_line_the_second_time() {
        let dir = tempfile::tempdir().unwrap();
        let manager = exec_manager(dir.path());
        let result = json!({
            "agent_tool_protocol": "1",
            "status": "success",
            "summary": "read obj://svc/x",
            "output": "the object",
            "dedup": {"key": "read:obj://svc/x#w::d", "hint": "`obj://svc/x` is unchanged"}
        });
        let command = format!("printf '%s' '{result}'");
        let first = text_of(
            &manager
                .call_tool_t(call(TOOL_SHELL, "s1", json!({"command": command})))
                .await
                .unwrap(),
        );
        assert_eq!(first, "the object");
        let again = text_of(
            &manager
                .call_tool_t(call(TOOL_SHELL, "s2", json!({"command": command})))
                .await
                .unwrap(),
        );
        assert_eq!(again, "`obj://svc/x` is unchanged; same as the result of call s1 above.");
    }

    #[test]
    fn a_result_cut_by_the_budget_is_no_dedup_source() {
        let ledger = MemoryHintLedger::new();
        for id in ["c1", "c2"] {
            let mut r = AgentToolResult::from_details(json!({}))
                .with_output("x".repeat(10_000))
                .with_dedup("read:/a#1-1::d", "`a` is unchanged");
            fit_result_budget(&mut r, 600);
            apply_hints(&mut r, ledger.as_ref(), id);
            let out = r.output.unwrap();
            assert!(out.contains("bytes omitted; narrow the call"), "{id}: {out}");
            assert!(llm_context::deps::Tokenizer::count_tokens(&llm_context::deps::ByteHeuristicTokenizer, &out) <= 600);
        }
        assert!(ledger.keys(HINT_NS_DEDUP).is_empty());
    }
}

impl XllmToolManager {
    pub(crate) fn set_runtime(
        &mut self,
        runner: Arc<dyn BashRunner>,
        descriptor: RuntimeDescriptor,
        info: RuntimeInfo,
    ) {
        self.runner = Some(runner);
        self.descriptor = Some(descriptor);
        self.info = Some(info);
    }

    /// How this run's task resolver reads `shell` tasks a previous executor
    /// left on the runtime (remote runtimes keep no local exec directory).
    pub(crate) fn set_runtime_recovery(&self, reader: Arc<dyn crate::tasks::RuntimeRecoveryReader>) {
        self.resolver.set_recovery(reader);
    }
    pub fn runtime_info(&self) -> Option<&RuntimeInfo> {
        self.info.as_ref()
    }
}

#[async_trait]
impl Sandbox for XllmToolManager {
    fn workdir(&self) -> &str {
        self.descriptor
            .as_ref()
            .map(|d| d.workdir.as_str())
            .unwrap_or("")
    }
    fn env_check(&self) -> Value {
        serde_json::to_value(&self.descriptor).unwrap_or(Value::Null)
    }
    async fn exec(
        &self,
        req: crate::llm_bash::BashRunRequest,
        ctx: &SessionRuntimeContext,
    ) -> Result<crate::llm_bash::BashRunOutput, AgentToolError> {
        self.runner
            .as_ref()
            .ok_or_else(|| AgentToolError::ExecFailed("runtime not opened".into()))?
            .run(ctx, req)
            .await
    }
}


