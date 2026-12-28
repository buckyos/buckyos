//! Session Runner (§8) — the Rust reference implementation. **Not a
//! protocol**: other languages (buckyos-websdk ts-runner) implement the same
//! directory, commit and lock semantics with their own structure. The one
//! protocol piece used here is xllm's run directory (§8.7).

pub mod assembler;
pub mod background;
mod budget;
mod children;
mod consolidation;
mod drive;
pub mod input_view;
mod flush;
mod goal;
pub mod history;
mod hints;
mod hook;
mod inputs;
mod live;
mod live_tasks;
pub mod memory_batch;
mod observe;
mod outbound;
mod outcome;
mod receipts;
mod reports;
mod reconcile;
mod retry;
mod rounds;
mod route;
mod share;
mod shared;
mod ticks;
mod tools;
mod todos;
mod turn_task;
pub mod window;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_tool::xllm::XllmDeps;
use llm_context::deps::LlmClient;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::channel::{InputChannelFactory, NoopNotifier, Notifier, PollWaker, Waker};
use crate::error::RecoveryBlocked;
use crate::protocol::*;
use crate::runtime::AgentRuntime;
use crate::state::AgentStateClient;

pub use assembler::{
    render_template, BehaviorAssembler, DefaultAssembler, InputMaterial, SessionAssembler,
};
pub use children::{SessionTaskResolver, SESSION_TASK_PREFIX};
pub use drive::drive;
pub use live_tasks::answer_session_task;
pub use outcome::{
    AI_QUOTA_ERROR_KIND, CONTEXT_LIMIT_ERROR_KIND, PROVIDER_BALANCE_EXHAUSTED_ERROR_KIND,
};
pub use retry::PROVIDER_UNAVAILABLE;
pub(crate) use retry::exhausted_line;
pub use outbound::{
    compose_reply, has_pending_outbound, OutboundSink, SendResult, TurnReply, AGENT_TASK_META,
};
pub use reports::{ObjectStore, StoredObject};
pub use turn_task::{
    has_pending_turn_tasks, TurnTaskEnd, TurnTaskOpen, TurnTaskSink, TurnTaskStatus,
};
pub use history::{HistoryShape, Summarizer};
pub use window::{AiccContextWindows, CachedContextWindows, ContextWindowSource};
pub use consolidation::{GoalCaps, TOOL_BEGIN as TOOL_MEMORY_CONSOLIDATION_BEGIN, TOOL_COMMIT as TOOL_MEMORY_CONSOLIDATION_COMMIT};
pub use tools::classify_effect;
pub(crate) use inputs::side_effects_from_worklog as side_effects_of;

/// When `drive` returns (a property of this call, not a session end
/// condition).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StopWhen {
    /// Return when there is nothing to do (resident hosting / UI).
    Idle,
    /// Advance a work session until it finishes.
    Finished,
    /// Return after the drive loop handled `n` `LLMContext` outcomes (one
    /// per run segment started or resumed by this drive, whatever its kind:
    /// done, behavior switch, suspension, error). Not a count of Rounds
    /// (inferences), `run()` calls (a context-limit rewrite runs the context
    /// again inside one segment) or Turns. Checked before each segment:
    /// `n = 0` only recovers and applies control inputs. The drive still
    /// returns earlier when the session finishes (`Finished`), stops on an
    /// error (`Error`), or has nothing to run (`OutcomesHandled`, which then
    /// reports the waiting state).
    MaxOutcomes { n: u64 },
    /// Return when a Turn was closed by this drive (its recovery included),
    /// with that Turn's result. A return condition only: what closes a Turn
    /// is unchanged.
    TurnClosed,
}

/// Why `drive` returned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DriveResult {
    /// Nothing more to do right now (idle / waiting for input).
    Idle {
        rev: u64,
        run_state: RunState,
    },
    /// The session is finished (`finished` state).
    Finished {
        rev: u64,
        outcome: Option<Outcome>,
        acceptance: Acceptance,
    },
    /// `StopWhen::MaxOutcomes` reached, or nothing left to run before it.
    OutcomesHandled {
        rev: u64,
        run_state: RunState,
    },
    /// `StopWhen::TurnClosed`: a Turn was closed by this drive (the session
    /// may have finished with it).
    TurnClosed {
        rev: u64,
        turn: u64,
        status: TurnStatus,
        answer: Option<String>,
    },
    /// `StopWhen::TurnClosed`: the open Turn could not be closed by this
    /// drive (it waits for input, its tasks or sub sessions).
    TurnOpen {
        rev: u64,
        turn: u64,
        /// Only someone's input can move it.
        needs_input: bool,
    },
    /// Another holder advances the session (display info).
    Busy {
        holder: Option<Value>,
    },
    /// The run is executed by someone else (e.g. xllm took it over).
    RunBusy {
        run_id: String,
    },
    NotDriver {
        driver: String,
    },
    Unregistered,
    BindFailed {
        error: Value,
    },
    RecoveryBlocked(RecoveryBlocked),
    LeaseLost,
    /// The run stopped on an error; state carries `last_error`.
    Error {
        rev: u64,
        error: Value,
    },
}

impl DriveResult {
    pub fn is_finished(&self) -> bool {
        matches!(self, DriveResult::Finished { .. })
    }
}

/// Tunables of the reference runner.
#[derive(Debug, Clone)]
pub struct RunnerOptions {
    /// Polling fallback when kevent wake-ups are lost.
    pub poll_interval: Duration,
    /// `until = finished`: give up waiting for input after this long.
    pub max_wait: Duration,
    /// History budget (tokens) when `prompt.history_budget_tokens` is unset;
    /// the floor of a mid-run rewrite's history.
    pub history_budget_tokens: u32,
    /// A conversation's history between Turns: compressed past this many
    /// tokens, down to `ui_history_target_tokens`, whatever its model's
    /// window (prompt review TODO P2-3: an old Turn of a long-lived
    /// conversation is worth little, and every reply pays for it); 0: up to
    /// the window. `prompt.history_trigger_tokens` / `_target_tokens` (agent.toml
    /// `[session.ui]`) override them.
    pub ui_history_trigger_tokens: u32,
    pub ui_history_target_tokens: u32,
    pub compact_ratio: f32,
    /// Context window of a run whose model states none (and the session
    /// sets none); `None`: such a run has no window (only the provider's
    /// refusal triggers a rewrite).
    pub default_context_window: Option<u32>,
    /// Upper bound of the window looked up for a run's model (or the
    /// default one); an explicit `context_window` is not bounded. `None`
    /// (default): the model's window as it is.
    pub max_context_window: Option<u32>,
    /// A mid-run rewrite brings the request back to this share of the
    /// window when `prompt.context_target_ratio` is unset.
    pub context_target_ratio: f32,
    /// Backoff of the host's retries of a run that stopped on a retryable
    /// error: `base × 2^(n−1)` before the n-th retry, at most `cap`. Not
    /// the run's own error policy (llm_context
    /// `error_policy.max_consecutive_errors`).
    pub retry_backoff_base: Duration,
    pub retry_backoff_cap: Duration,
    /// The run fails (`provider_unavailable`) when the next retryable error
    /// comes after this many retries in a row, or this long after the first
    /// of them, whichever comes first.
    pub max_retry_attempts: u32,
    pub max_retry_duration: Duration,
    /// A conversation idle for this long has lost the provider's prompt
    /// cache: coming back to one whose prompt changed meanwhile rebuilds its
    /// context. No request asks for a cache of its own (AICC sends no
    /// `cache_control`); what providers keep by themselves is gone after an
    /// hour at most.
    pub prompt_cache_idle: Duration,
    /// Throttle of activity heartbeat commits during a run.
    pub heartbeat_interval: Duration,
    /// Active sessions rendered into a turn.
    pub active_sessions_limit: usize,
    /// Semi-subscription state versions shown per snapshot message; the
    /// rest stays pending.
    pub change_budget: usize,
    /// msg / Input events one `on_input` batch takes (`input.mode = batch`).
    pub input_batch_max: usize,
    pub load_hints: bool,
    /// Snapshots kept per finished run.
    pub keep_snapshots: usize,
    /// How long a Turn answering a message stays open before its
    /// placeholder is sent (a first tool call sends it earlier).
    pub placeholder_delay: Duration,
    /// The clock of a Goal Session's decisions (its gate of events, the
    /// times of its Activations): the host's Goal clock.
    pub goal_clock: crate::host::goals::GoalClock,
}

/// A stop requested by the driving process itself (SIGINT, a host stopping
/// a sub session without a queue): handled like a queued `stop` — the run is
/// interrupted, the Turn closes as stopped and the session finishes.
#[derive(Clone, Default)]
pub struct StopSignal {
    flag: Arc<std::sync::atomic::AtomicBool>,
    notify: Arc<tokio::sync::Notify>,
}

impl StopSignal {
    pub fn request(&self) {
        self.flag.store(true, std::sync::atomic::Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn requested(&self) -> bool {
        self.flag.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Returns once a stop is requested.
    pub async fn wait(&self) {
        loop {
            let notified = self.notify.notified();
            if self.requested() {
                return;
            }
            notified.await;
        }
    }
}

impl Default for RunnerOptions {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(5),
            max_wait: Duration::from_secs(600),
            history_budget_tokens: 24_000,
            ui_history_trigger_tokens: 128_000,
            ui_history_target_tokens: 48_000,
            compact_ratio: 0.75,
            default_context_window: Some(128_000),
            max_context_window: None,
            context_target_ratio: 0.30,
            retry_backoff_base: Duration::from_secs(30),
            retry_backoff_cap: Duration::from_secs(600),
            max_retry_attempts: 6,
            max_retry_duration: Duration::from_secs(1800),
            prompt_cache_idle: Duration::from_secs(3600),
            heartbeat_interval: Duration::from_secs(60),
            active_sessions_limit: 8,
            change_budget: 16,
            input_batch_max: 16,
            load_hints: true,
            keep_snapshots: 2,
            placeholder_delay: Duration::from_secs(3),
            goal_clock: Default::default(),
        }
    }
}

/// Everything a runner needs (§8.1).
#[derive(Clone)]
pub struct RunnerDeps {
    /// Driving identity = the driving process's app principal (Q7 / Q16).
    pub who: String,
    pub runner_id: String,
    pub agent: Arc<dyn AgentStateClient>,
    pub inputs: Arc<dyn InputChannelFactory>,
    pub waker: Arc<dyn Waker>,
    pub runtime: Arc<dyn AgentRuntime>,
    /// xllm deps: LLM client factory (called with the session's provider
    /// config, as `who`), host tools. The bash runner is set per run.
    pub xllm: XllmDeps,
    pub assembler: Arc<dyn SessionAssembler>,
    /// Client of history compression (`None`: the run's own client; after
    /// a run the history is only compacted by ratio when one is set).
    pub summarizer: Option<Arc<dyn LlmClient>>,
    pub notifier: Arc<dyn Notifier>,
    /// Where replies leave the process (`None`: no outbox is kept).
    pub outbound: Option<Arc<dyn OutboundSink>>,
    /// Where report artifacts become objects (`None`: they stay files).
    pub objects: Option<Arc<dyn ObjectStore>>,
    /// The host's task service (`None`: Turns get no task).
    pub turn_tasks: Option<Arc<dyn TurnTaskSink>>,
    /// The host's notification service (`None`: a Work cannot ask its
    /// user).
    pub notify: Option<Arc<dyn crate::notify::NotifyHost>>,
    /// Where a finished user task is shared as the agent's own post
    /// (`None`: nothing is shared).
    pub share: Option<Arc<dyn crate::share::ShareHost>>,
    /// Executable wrapped as `agent-session` in `.runtime/bin`.
    pub session_cli: Option<PathBuf>,
    /// Further commands of the host in `.runtime/bin`
    /// (`llm_understand_media` …).
    pub session_helpers: Vec<crate::runtime::bin_overlay::SessionHelper>,
    /// Tools that only exist in this runner process (`requirement.app_tools`).
    pub app_tools: Vec<String>,
    /// Where the window of a run's model is looked up (`None`: only the
    /// session's `context_window` or `options.default_context_window`).
    pub context_windows: Option<Arc<dyn ContextWindowSource>>,
    pub options: RunnerOptions,
    pub stop: StopSignal,
    /// Set by a host for the drives it starts while it recovers from a
    /// restart: a session found working is not advanced but marked
    /// interrupted (paused, resumed by hand).
    pub recovering: Option<Arc<Recovering>>,
}

/// A host's recovery after its start, as far as one session's serving loop
/// is concerned: the first drive that gets to look at the session's state
/// decides whether the restart interrupted it.
pub struct Recovering {
    pending: std::sync::atomic::AtomicBool,
    /// When the host started (epoch ms): a session created later was never
    /// interrupted by this restart.
    pub since_ms: u64,
}

impl Recovering {
    pub fn new(since_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            pending: std::sync::atomic::AtomicBool::new(true),
            since_ms,
        })
    }

    /// `true` once: the session has not been looked at yet.
    pub fn take(&self) -> bool {
        self.pending.swap(false, std::sync::atomic::Ordering::SeqCst)
    }
}

impl RunnerDeps {
    pub fn new(
        who: &str,
        agent: Arc<dyn AgentStateClient>,
        inputs: Arc<dyn InputChannelFactory>,
        runtime: Arc<dyn AgentRuntime>,
        xllm: XllmDeps,
    ) -> Self {
        Self {
            who: who.to_string(),
            runner_id: crate::ids::new_runner_id(),
            agent,
            inputs,
            waker: Arc::new(PollWaker),
            runtime,
            xllm,
            assembler: Arc::new(DefaultAssembler::default()),
            summarizer: None,
            notifier: Arc::new(NoopNotifier),
            outbound: None,
            objects: None,
            turn_tasks: None,
            notify: None,
            share: None,
            session_cli: None,
            session_helpers: Vec::new(),
            app_tools: Vec::new(),
            context_windows: None,
            options: RunnerOptions::default(),
            stop: StopSignal::default(),
            recovering: None,
        }
    }

    pub fn with_waker(mut self, w: Arc<dyn Waker>) -> Self {
        self.waker = w;
        self
    }

    pub fn with_assembler(mut self, a: Arc<dyn SessionAssembler>) -> Self {
        self.assembler = a;
        self
    }

    pub fn with_summarizer(mut self, s: Arc<dyn LlmClient>) -> Self {
        self.summarizer = Some(s);
        self
    }

    pub fn with_session_cli(mut self, p: PathBuf) -> Self {
        self.session_cli = Some(p);
        self
    }

    pub fn with_options(mut self, o: RunnerOptions) -> Self {
        self.options = o;
        self
    }

    pub fn holder(&self) -> HolderInfo {
        HolderInfo {
            runner_id: self.runner_id.clone(),
            principal: self.who.clone(),
            host: Some(crate::runtime::native_host_id()),
            pid: std::process::id(),
            runtime_id: Some(self.runtime.descriptor().runtime_id.clone()),
        }
    }
}

