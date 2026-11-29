//! Mutable runtime state of an LLMContext.
//!
//! `LLMContextState` corresponds to "registers + stack" in the process
//! analogy. `LLMContextSnapshot` is the serialisable freeze handed to the
//! checkpoint hook and carried by every resumable outcome — it must be
//! self-contained per §6.2 of the design doc.

use buckyos_api::{AiMessage, AiResponse, AiToolCall, AiUsage};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::behavior_loop::{HistorySummaryRecord, StepRecord};
use crate::error::LLMComputeError;
use crate::outcome::ContextLimitKind;
use crate::request::LLMContextRequest;

/// Runtime mutable half of one LLMContext.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LLMContextState {
    /// Full message list currently visible to the LLM. Starts as a clone of
    /// `request.input`; the loop appends assistant replies and tool messages
    /// after each inference.
    pub accumulated: Vec<AiMessage>,

    /// Aggregate usage across every inference performed so far in this run.
    pub usage: AiUsage,

    /// Tool iterations remaining (see `ToolPolicy.max_tool_iterations`).
    /// Charged once per completed native batch and once per behavior step
    /// with actions, never again on resume.
    pub tool_iterations_left: u32,

    /// Wrap-up batches dispatched while `tool_iterations_left` is 0 (see
    /// `ToolPolicy.wrap_up_tools`). The waist never resets it: a host that
    /// refills `tool_iterations_left` resets this too.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wrap_up_rounds_used: u32,

    /// Wallclock at which `run()` first started, in ms since epoch.
    pub started_at_ms: u64,

    /// Cumulative cost in scheduler-defined units. We only track the counter
    /// — the meaning is up to the owner.
    pub cost_units: u32,

    /// Consecutive Recoverable errors fed back as observations. Reset on a
    /// successful inference.
    pub consecutive_errors: u32,

    /// Correction rounds spent on the current reply that broke the reply
    /// contract (`OutputSpec::Json { max_repairs }`); 0 again once a reply
    /// passes.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub output_repairs: u32,

    /// Set while the context is suspended by a context-limit yield. `resume`
    /// only accepts a rewritten history, `run` refuses to advance until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended: Option<Suspension>,

    /// Provider tool batch in progress (function call loop, or the inner
    /// loop of the current behavior step). `accumulated` already holds the
    /// assistant message and the results of the calls that ran; the calls
    /// in `remaining` are dispatched in order, one after the other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_batch: Option<ToolBatch>,

    /// Behavior loop: the step whose actions are being dispatched. Not yet
    /// sedimented; `step.action_results` holds the results so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_step: Option<ActionStep>,

    /// Behavior mode: sedimented step history. During one LLMContext run this
    /// history is append-only; any compression or rewrite happens above the
    /// waist before a new stable snapshot is resumed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<StepRecord>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history_summaries: Vec<HistorySummaryRecord>,

    /// Behavior mode: the freshest step still being processed — rendered
    /// verbatim into the next inference. `None` until the first iteration
    /// finishes parsing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_step: Option<StepRecord>,

    /// Behavior mode: latest Self Report (`<report>`) emitted
    /// by the LLM in this run. Overwritten by every new Self Report; carried
    /// in the snapshot so a forked LLMContext that runs to terminal can have
    /// its produced result read out by the parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_report: Option<String>,
    #[serde(default)]
    pub report_end: bool,

    #[serde(default)]
    pub next_step_index: u32,

    #[serde(default)]
    pub next_action_id: u32,

    /// Snapshot format version. `resume` refuses any version other than
    /// [`SNAPSHOT_FORMAT_VERSION`].
    #[serde(default)]
    pub snapshot_version: u32,

    /// Opaque host metadata carried verbatim through every snapshot, resume
    /// and continuation by another executor (e.g. libOpenDAN input receipts,
    /// keyed by host name). The waist never interprets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<Value>,
}

/// Current snapshot format version. 2: suspension state (`suspended`,
/// `tool_batch`, `action_step`) replaced `pending_tool_calls`. 3: tool
/// budget renamed (`tool_iterations_left`, `ToolBatch.batch_error`). 4:
/// `Observation::Cancelled.effect_unknown`, the `shell` action tag. 5:
/// explicit report completion and report payloads. 6: the waist no longer
/// suspends on tools (no `Pending` observation, `suspended` is only the
/// context-limit yield), `Observation.host` replaces the tool result view,
/// `owner` is opaque, `llm_task_ids` / `history_inputs` /
/// `report_artifacts` / `messages_sent` are gone. `resume` accepts only this
/// version.
pub const SNAPSHOT_FORMAT_VERSION: u32 = 6;

/// The context-limit yield (`Outcome::ContextLimitReached`), waiting for a
/// rewritten history. `estimated_tokens` is the local estimate of the
/// request that was not sent (absent for a provider refusal). Suspended
/// time is not charged to `max_wallclock_ms`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Suspension {
    pub which: ContextLimitKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_tokens: Option<u64>,
    pub at_ms: u64,
}

/// A provider tool batch being dispatched.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ToolBatch {
    /// Calls not dispatched yet, in the order the provider returned them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remaining: Vec<AiToolCall>,
    /// First LLM-correctable failure of the batch so far; counted once when
    /// the batch completes (one failed iteration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_error: Option<LLMComputeError>,
}

/// A behavior step whose actions are being dispatched.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionStep {
    /// The step after policy gating; `action_results[i]` answers
    /// `actions[i]` for the actions dispatched so far.
    pub step: StepRecord,
    /// The response the step was parsed from.
    pub response: AiResponse,
}

impl LLMContextState {
    pub fn from_request(req: &LLMContextRequest, started_at_ms: u64) -> Self {
        Self {
            accumulated: req.input.clone(),
            usage: AiUsage::default(),
            tool_iterations_left: req.tool_policy.max_tool_iterations,
            wrap_up_rounds_used: 0,
            started_at_ms,
            cost_units: 0,
            consecutive_errors: 0,
            output_repairs: 0,
            suspended: None,
            tool_batch: None,
            action_step: None,
            steps: Vec::new(),
            history_summaries: Vec::new(),
            last_step: None,
            last_report: None,
            report_end: false,
            next_step_index: 0,
            next_action_id: 0,
            snapshot_version: SNAPSHOT_FORMAT_VERSION,
            host: None,
        }
    }

    /// True while a tool batch or a behavior step is only partly dispatched.
    pub fn has_continuation(&self) -> bool {
        self.tool_batch.is_some() || self.action_step.is_some()
    }
}

/// Self-contained, serialisable freeze of an LLMContext. Carries both the
/// immutable request and the mutable state, so any scheduler holding
/// equivalent deps can resume it on another node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LLMContextSnapshot {
    pub request: LLMContextRequest,
    pub state: LLMContextState,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}
