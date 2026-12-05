//! `.opendan_agent_session/session_config.json` — launch configuration (§4.2).
//!
//! The file is replaced atomically as a whole; only a handful of fields
//! (dynamic subscriptions) may change while the session runs, each change
//! bumps `config_rev`.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 5: `session.policy` (session template), `origin.report /
/// created_by_call`, `prompt.frozen` (behaviors frozen from the agent's
/// catalog) and `prompt.initial_inputs` (bootstrap material of a session
/// without an input queue). 4: input templates, `input.mode / media`,
/// `session.timezone`, event sources of subscriptions. Earlier versions are
/// read-only until migrated.
pub const SESSION_CONFIG_SCHEMA: &str = "opendan.session_config/7";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionKind {
    Ui,
    Work,
    /// The context of a Goal (`state/goals/<goal_id>`): one per `(goal,
    /// epoch)`, created by the host, never a sub session.
    Goal,
}

impl SessionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            SessionKind::Ui => "ui",
            SessionKind::Work => "work",
            SessionKind::Goal => "goal",
        }
    }

    /// Prefix of the global session id (§4.2).
    pub fn id_prefix(&self) -> &'static str {
        match self {
            SessionKind::Ui => "ui",
            SessionKind::Work => "work",
            SessionKind::Goal => "goal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CreatedBy {
    /// `app:<appid>@<owner>` (A9).
    pub principal: String,
    /// `app | ui_session:<sid> | opendan | task_mgr:<task_id>`.
    #[serde(default = "default_via")]
    pub via: String,
}

fn default_via() -> String {
    "app".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverRef {
    /// Driving identity = the appid of the driving process (Q9 / Q16).
    pub principal: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Origin {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reason_messages: Vec<String>,
    /// How the parent session hears about this session (chosen by the
    /// parent when it created it). `None`: no implicit reporting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<ReportMode>,
    /// `<run_id>/<call_id>` of the tool call that created the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by_call: Option<String>,
    /// Task of the parent's Turn that created the session: the parent of
    /// every task this session's Turns get.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_task: Option<String>,
    /// Created by an Activation of a Goal: the Goal and the revision the
    /// Work was given (kept when the Goal is revised later).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<GoalOrigin>,
}

/// `origin.goal` of a Work created by a Goal Session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalOrigin {
    pub goal_id: String,
    pub revision: u64,
    pub epoch: u64,
    pub activation_seq: u64,
    pub at_ms: u64,
}

/// `session.goal` of a Goal Session: the Goal it works for. The definition
/// is read from the Goal, never copied here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalBinding {
    pub goal_id: String,
    pub epoch: u64,
}

/// What a parent receives from a sub session without subscribing: the
/// registry state stays the truth, these events only accelerate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReportMode {
    /// Needs attention (waiting for input / a decision) and the end: Input.
    #[default]
    Final,
    /// `final` plus progress, kept as semi-subscription state.
    Progress,
    /// Nothing is pushed; the parent reads the registry itself.
    None,
}

/// Meaning of `WAIT_USER_MSG` in a session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitPolicy {
    /// The Turn stays open waiting for input.
    #[default]
    Allowed,
    /// Nobody answers: the Turn fails with `needs_user_input` and the
    /// session finishes as failed; the question is in the report.
    FinishFailed,
    /// Treated as the delivered result.
    FinishCompleted,
    /// Nobody answers now: the Turn ends (needs input), the session goes on
    /// waiting for its next input (Goal Sessions).
    EndTurn,
}

/// Material of the semi-subscription snapshot and the fresh view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObserveScope {
    Off,
    Events,
    #[default]
    EventsAndActive,
}

fn default_true() -> bool {
    true
}
fn default_process_depth() -> u8 {
    MAX_CALL_DEPTH as u8
}
fn default_sub_sessions() -> u8 {
    4
}
fn default_session_depth() -> u8 {
    2
}
/// `session.policy`: the session template resolved at creation (xAgent
/// §4.7) and frozen with the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionPolicy {
    #[serde(default)]
    pub completion: super::CompletionPolicy,
    #[serde(default)]
    pub wait_user_msg: WaitPolicy,
    #[serde(default)]
    pub observe: ObserveScope,
    #[serde(default = "default_true")]
    pub load_hints: bool,
    /// Callers on `process_stack` at most (sub contexts in progress).
    #[serde(default = "default_process_depth")]
    pub max_process_depth: u8,
    /// Sub sessions not finished at the same time.
    #[serde(default = "default_sub_sessions")]
    pub max_sub_sessions: u8,
    /// Nesting depth of sub sessions below this session's root.
    #[serde(default = "default_session_depth")]
    pub max_session_depth: u8,
    /// While the session waits for the work it started, its `timer:`
    /// subscriptions tick this long after its last reply (0: never). Every
    /// tick in a row doubles the interval, up to `tick_max_secs`; any other
    /// input starts it over.
    #[serde(default = "default_tick_secs")]
    pub tick_secs: u64,
    #[serde(default = "default_tick_max_secs")]
    pub tick_max_secs: u64,
    /// A Work that may wait for something outside: once corrected, a reply
    /// while nothing it started runs is a wait its timer ends, not a failure.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waits_idle: bool,
    /// How long after its creation a Work goes on at most (0: no limit):
    /// from then on it only wraps up, and waits for nothing any more.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max_life_secs: u64,
    /// Which runtimes the session's prompt knows (runtime lifecycle TODO
    /// §0.3, three levels).
    #[serde(default)]
    pub runtime_view: RuntimeView,
    /// A Work whose messages come in while it works: they are read before
    /// the next inference, and it does not end with one unread.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reads_messages: bool,
    /// What the session takes from and leaves in Memory; the work it starts
    /// has the same.
    #[serde(default, skip_serializing_if = "MemoryMode::is_normal")]
    pub memory: MemoryMode,
}

/// How a session uses the Agent's Memory, chosen when the conversation was
/// created (`SessionMemoryMode` of its msg-center session).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryMode {
    #[default]
    Normal,
    /// Reads it and leaves nothing: no perception is recorded.
    NoWrite,
    /// Neither: no recall, no perception.
    NoReadWrite,
}

impl MemoryMode {
    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }

    pub fn writes(self) -> bool {
        self == Self::Normal
    }

    pub fn reads(self) -> bool {
        self != Self::NoReadWrite
    }
}

impl From<buckyos_api::SessionMemoryMode> for MemoryMode {
    fn from(mode: buckyos_api::SessionMemoryMode) -> Self {
        use buckyos_api::SessionMemoryMode as M;
        match mode {
            M::Normal => Self::Normal,
            M::NoWrite => Self::NoWrite,
            M::NoReadWrite => Self::NoReadWrite,
        }
    }
}

/// What a session is told about the agent's runtimes: a chat knows two
/// (its private runtime and the owner's default), work knows its working
/// runtime and the private one, a plan sees the whole table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeView {
    Chat,
    #[default]
    Work,
    All,
}

impl Default for SessionPolicy {
    fn default() -> Self {
        Self {
            completion: super::CompletionPolicy::default(),
            wait_user_msg: WaitPolicy::default(),
            observe: ObserveScope::default(),
            load_hints: true,
            max_process_depth: default_process_depth(),
            max_sub_sessions: default_sub_sessions(),
            max_session_depth: default_session_depth(),
            tick_secs: default_tick_secs(),
            tick_max_secs: default_tick_max_secs(),
            waits_idle: false,
            max_life_secs: 0,
            runtime_view: RuntimeView::default(),
            reads_messages: false,
            memory: MemoryMode::Normal,
        }
    }
}

/// Default [`SessionPolicy::tick_secs`].
pub const DEFAULT_TICK_SECS: u64 = 30;

fn default_tick_secs() -> u64 {
    DEFAULT_TICK_SECS
}

/// Default [`SessionPolicy::tick_max_secs`].
pub const DEFAULT_TICK_MAX_SECS: u64 = 600;

fn default_tick_max_secs() -> u64 {
    DEFAULT_TICK_MAX_SECS
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl SessionPolicy {
    pub fn is_default(&self) -> bool {
        self == &SessionPolicy::default()
    }

    /// The interval before the next tick, `ticks` in a row after another
    /// input.
    pub fn tick_interval_ms(&self, ticks: u32) -> u64 {
        let first = self.tick_secs.saturating_mul(1000);
        let max = self.tick_max_secs.saturating_mul(1000).max(first);
        first.saturating_mul(1u64 << ticks.min(32)).min(max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EndConditionType {
    LlmDeclaresDone,
    OutputSchema,
    /// Finish after `detail.n` (default 1) completed logical Turns; between
    /// them the session waits for input. Internal hand-overs (context
    /// switch, sub context call / return) are not Turns and cost nothing.
    MaxTurns,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EndCondition {
    #[serde(rename = "type")]
    pub kind: EndConditionType,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub detail: Value,
}

impl Default for EndCondition {
    fn default() -> Self {
        Self {
            kind: EndConditionType::LlmDeclaresDone,
            detail: Value::Null,
        }
    }
}

/// Initial activity declaration: what this session plans to modify (§6.7).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Scope {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputPolicy {
    #[default]
    Any,
    SupplementOnly,
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentAccess {
    #[default]
    Full,
    StatusOnly,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Acl {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readers: Vec<String>,
    #[serde(default)]
    pub agent_access: AgentAccess,
}

/// Longest session title (chars).
pub const TITLE_MAX_CHARS: usize = 60;

/// A title on one line, cut to [`TITLE_MAX_CHARS`]; `None` when empty.
pub fn clip_title(title: &str) -> Option<String> {
    let one = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.is_empty() {
        return None;
    }
    if one.chars().count() <= TITLE_MAX_CHARS {
        return Some(one);
    }
    let mut out: String = one.chars().take(TITLE_MAX_CHARS - 1).collect();
    out.push('…');
    Some(out)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSection {
    pub session_id: String,
    pub agent_did: String,
    pub kind: SessionKind,
    /// `agent.toml [session.<class>]`; decides loop / driver defaults.
    #[serde(default = "default_class")]
    pub class: String,
    pub created_at_ms: u64,
    pub created_by: CreatedBy,
    pub driver: DriverRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// UI sessions only (deferred, V1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    #[serde(default)]
    pub objective: String,
    /// A short name of the work (Work sessions created by another session).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The LLM usecase its creator chose for it (`create-worksession
    /// --model`): every run of the session uses it over its behavior's
    /// `[model] preferred`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub end_condition: EndCondition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Scope>,
    #[serde(default)]
    pub input_policy: InputPolicy,
    #[serde(default)]
    pub acl: Acl,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_binding: Option<Value>,
    /// User time zone bound to the session (IANA name). Never the runner
    /// machine's zone: protocol times are UTC, and this value is shown to the
    /// agent through the default semi subscription
    /// ([`USER_TIMEZONE_SUBSCRIPTION`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(default, skip_serializing_if = "SessionPolicy::is_default")]
    pub policy: SessionPolicy,
    /// Goal Sessions: the Goal and epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<GoalBinding>,
    /// The agent's owner (DID), when the host knows it: a UI session tells
    /// its peer apart from the owner by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

fn default_class() -> String {
    "work".to_string()
}

/// How worklog history is rebuilt into messages (§4.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryRender {
    /// Entry kinds that never enter the history (audit only).
    #[serde(default = "default_drop_kinds")]
    pub drop_kinds: Vec<String>,
}

pub fn default_drop_kinds() -> Vec<String> {
    vec![
        "created".to_string(),
        "turn_started".to_string(),
        "input_batch".to_string(),
        "decide".to_string(),
        "compaction".to_string(),
        "input_rejected".to_string(),
        "event_dropped".to_string(),
        "turn_ended".to_string(),
    ]
}

impl Default for HistoryRender {
    fn default() -> Self {
        Self {
            drop_kinds: default_drop_kinds(),
        }
    }
}

/// Prompt configuration: a superset of xllm's `.llm_context` (§4.2).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PromptSection {
    /// JSON form of an xllm `.llm_context` file (same schema, strict keys).
    /// xllm can resume a run of this session without understanding the
    /// OpenDAN extensions below.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub llm_context: Value,
    /// Entry behavior of the session (`behaviors/<name>` of the agent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behavior: Option<String>,
    /// Behaviors and identity frozen from the agent's catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen: Option<super::behavior::FrozenPrompt>,
    /// The cmd_skills of the session (`<agent_root>/cmd_skills/<name>/SKILL.md`,
    /// at most [`super::behavior::MAX_CMD_SKILLS`]): chosen when the session
    /// is created (`agent.toml [session.<class>] default_cmd_skills`,
    /// `create-worksession --cmd-skill`), frozen with the behaviors
    /// (`frozen.cmd_skills`) and rendered as `## Commands`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cmd_skills: Vec<String>,
    /// Bootstrap inputs of a session created without an input queue: `msg`
    /// records only, at most [`super::input::MAX_PENDING_INPUTS`], never
    /// changed after creation. The runner reads them as the read-only source
    /// [`BOOTSTRAP_SRC`] (index from 1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub initial_inputs: Vec<super::input::PostedInput>,
    /// Application system prompt (S-05); composed after the agent identity
    /// and the non-overridable constraints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// Input templates of the session's base context (a behavior entry's
    /// `prompt` replaces them per field). Absent: built-in templates.
    #[serde(flatten)]
    pub templates: InputTemplates,
    /// Input consumption of the session's base context.
    #[serde(default, skip_serializing_if = "InputSection::is_default")]
    pub input: InputSection,
    /// Initial context material supplied by the application.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
    #[serde(default)]
    pub history_render: HistoryRender,
    /// Context budget (tokens) available to the history section when the
    /// next llm_context is assembled. `None` → runner default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_budget_tokens: Option<u32>,
    /// Compact after a run once the history uses more than this ratio of the
    /// budget (`maybe_compact`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_ratio: Option<f32>,
    /// A mid-run rewrite at the context limit brings the request back to
    /// this share of the model's window (system prefix included;
    /// `history_budget_tokens` is the floor of its history). `None` →
    /// runner default (0.30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_target_ratio: Option<f32>,
    /// A conversation's history between Turns (UI sessions): compressed once
    /// it passes this many tokens, down to `history_target_tokens`, however
    /// large the model's window (`agent.toml [session.ui]`; 0: up to the
    /// window). `None` → runner default ([`crate::runner::RunnerOptions`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_trigger_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_target_tokens: Option<u32>,
}

impl PromptSection {
    /// The entry behavior only chooses manuals for the work it plans: the ones named for it are candidates
    /// (`frozen.skill_candidates`), not its own.
    pub fn entry_takes_candidates(&self) -> bool {
        match (&self.behavior, &self.frozen) {
            (Some(entry), Some(frozen)) => frozen
                .behaviors
                .get(entry)
                .is_some_and(|b| b.capabilities.cmd_skills == super::behavior::CmdSkillsUse::Candidates),
            _ => false,
        }
    }
}

/// How a behavior is entered when a hand-over (`next_behavior`) or a
/// `call_behavior` tool call names it. Decided by the target behavior, never
/// by the session as a whole; there is no default mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContextMode {
    /// The target has its own context (system, tools, history, run):
    /// created on first entry, resumed from its own snapshot afterwards.
    SwitchContext,
    /// A new sub context per call with the target's system and task input,
    /// plus an explicit selection of the caller's history; its result
    /// returns to the caller.
    CreateSubContext,
    /// A new branch per call that keeps the caller's system and its
    /// complete effective history at the fork point; its result returns to
    /// the caller.
    Fork,
}

impl ContextMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ContextMode::SwitchContext => "switch_context",
            ContextMode::CreateSubContext => "create_sub_context",
            ContextMode::Fork => "fork",
        }
    }

    /// The result returns to the caller.
    pub fn is_sub_context(&self) -> bool {
        !matches!(self, ContextMode::SwitchContext)
    }
}

/// History a new context starts with (besides its system and task input).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InheritMode {
    #[default]
    None,
    /// The session history rendered by the host (summary + recent worklog
    /// records): a filtered view, labelled `<session_history>`.
    RecentDialogue,
    /// The caller's completed steps as structured records
    /// (`create_sub_context`, both contexts in the behavior loop).
    Steps,
}

/// Templates of the three controlled inputs and of the semi-subscription
/// snapshot. A template's output is the whole user message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InputTemplates {
    /// Session bootstrap message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_init: Option<String>,
    /// Selected external msg / Input events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_input: Option<String>,
    /// Hand-over into the target context (switch, sub context, its return).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_context_switch: Option<String>,
    /// Goal Sessions: the Goal header placed before the first batch of an
    /// Activation (variable `goal`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_activation: Option<String>,
}

impl InputTemplates {
    /// `self` over `base`, field by field.
    pub fn over(&self, base: &InputTemplates) -> InputTemplates {
        InputTemplates {
            on_init: self.on_init.clone().or_else(|| base.on_init.clone()),
            on_input: self.on_input.clone().or_else(|| base.on_input.clone()),
            on_context_switch: self
                .on_context_switch
                .clone()
                .or_else(|| base.on_context_switch.clone()),
            goal_activation: self
                .goal_activation
                .clone()
                .or_else(|| base.goal_activation.clone()),
        }
    }
}

/// `prompt` of a behavior entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BehaviorPrompt {
    /// Application system prompt of the context (replaces `prompt.system`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_init: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_input: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_context_switch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_activation: Option<String>,
}

impl BehaviorPrompt {
    pub fn is_empty(&self) -> bool {
        self == &BehaviorPrompt::default()
    }

    pub fn templates(&self) -> InputTemplates {
        InputTemplates {
            on_init: self.on_init.clone(),
            on_input: self.on_input.clone(),
            on_context_switch: self.on_context_switch.clone(),
            goal_activation: self.goal_activation.clone(),
        }
    }
}

/// How many selected inputs one `on_input` batch takes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    /// One msg / Input event per batch; the rest stays queued.
    Single,
    /// As many as the batch budget allows.
    #[default]
    Batch,
}

/// Whether attachments also enter the context as image / document blocks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputMedia {
    /// Text references only (`<attachment .../>` lines); the agent reads
    /// attachments with tools.
    #[default]
    Reference,
    /// Image / document attachments additionally as content blocks (at most
    /// [`MAX_INLINE_MEDIA`] per batch).
    Inline,
}

/// Image / document blocks one batch may carry (`input.media = inline`).
pub const MAX_INLINE_MEDIA: usize = 8;

/// Input consumption policy of a context (separate from its templates).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputSection {
    #[serde(default)]
    pub mode: InputMode,
    #[serde(default)]
    pub media: InputMedia,
}

impl InputSection {
    pub fn is_default(&self) -> bool {
        self == &InputSection::default()
    }
}

/// `extensions.opendan.behaviors.<name>`: entry configuration of a behavior.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BehaviorEntry {
    pub mode: ContextMode,
    /// `prompt.system` and the input templates of the context. A system
    /// prompt is not allowed for `fork`.
    #[serde(default, skip_serializing_if = "BehaviorPrompt::is_empty")]
    pub prompt: BehaviorPrompt,
    /// Input consumption of the context (`None`: the session's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<InputSection>,
    /// Top-level keys replacing those of `prompt.llm_context` (model, tools,
    /// limits …). Not allowed for `fork`.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub llm_context: Value,
    #[serde(default)]
    pub inherit: InheritMode,
    /// `[tool]` of the behavior: offered to callers that whitelist
    /// `behavior:<name>` as a named function running this sub context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<super::behavior::BehaviorToolConfig>,
    /// `[reply]`: the context's final reply is a JSON value of this
    /// contract (function call loop only). A fork may declare its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<super::behavior::BehaviorReply>,
    /// Every native function call of the context carries a non-empty
    /// `intent` (`[capabilities] call_intent`): declared in each function's
    /// schema, checked before the call runs, kept with the call's record and
    /// removed from the arguments the tool receives.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub call_intent: bool,
}

impl BehaviorEntry {
    /// Behaviors whose `[tool]` this context offers (`behavior:<name>` in
    /// its tool list).
    pub fn behavior_tools(&self) -> Vec<String> {
        self.llm_context
            .pointer("/tools/tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .filter_map(|n| n.strip_prefix(super::behavior::BEHAVIOR_TOOL_PREFIX))
            .map(str::to_string)
            .collect()
    }

    pub fn validate(&self, name: &str) -> std::result::Result<(), String> {
        if let Some(t) = &self.tool {
            if !self.mode.is_sub_context() {
                return Err(format!(
                    "behavior `{name}`: [tool] runs the behavior as a sub context; its entry mode must be create_sub_context or fork"
                ));
            }
            t.validate(name)?;
        }
        if !self.llm_context.is_null() && !self.llm_context.is_object() {
            return Err(format!("behavior `{name}`: llm_context must be an object"));
        }
        if let Some(r) = &self.reply {
            r.validate(name)?;
        }
        if self.call_intent && self.llm_context.get("loop_model").and_then(Value::as_str) == Some("behavior") {
            return Err(format!(
                "behavior `{name}`: call_intent applies to native function calls; the behavior loop states its intent in <intent>"
            ));
        }
        match self.mode {
            ContextMode::Fork => {
                if self.prompt.system.is_some() || !self.llm_context.is_null() {
                    return Err(format!(
                        "behavior `{name}`: fork keeps the caller's system and configuration; use create_sub_context to change them"
                    ));
                }
                if self.inherit != InheritMode::None {
                    return Err(format!(
                        "behavior `{name}`: fork always inherits the complete history; `inherit` only applies to the other modes"
                    ));
                }
            }
            ContextMode::SwitchContext => {
                if self.inherit == InheritMode::Steps {
                    return Err(format!(
                        "behavior `{name}`: a switch_context target has its own history; `inherit: steps` only applies to create_sub_context"
                    ));
                }
            }
            ContextMode::CreateSubContext => {}
        }
        Ok(())
    }
}

/// Nested sub contexts (callers on `process_stack`) allowed in one session
/// by default (`session.policy.max_process_depth`).
pub const MAX_CALL_DEPTH: usize = 4;

/// Id of the read-only input source over `prompt.initial_inputs`.
pub const BOOTSTRAP_SRC: &str = "_bootstrap";

/// Tool a context calls to run a sub context (`create_sub_context` / `fork`
/// targets): `{behavior, task}`.
pub const TOOL_CALL_BEHAVIOR: &str = "call_behavior";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuntimeRequirement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_id: Option<String>,
    /// Executables that must be reachable on PATH.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// Tools that only exist inside the runner process; verified on every
    /// drive (§7.1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub app_tools: Vec<String>,
}

/// How a session's working runtime was chosen (runtime lifecycle TODO
/// §0.3): the workspace never chooses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeSelection {
    /// Named by the creator (`--runtime`, a Todo's runtime).
    Explicit,
    /// The parent session's frozen runtime.
    Inherited,
    /// The agent's private runtime: every chat, and any session nobody
    /// placed elsewhere.
    Private,
}

/// The working runtime a session was frozen to at creation (where `shell`
/// runs): the registration it resolved to and how that runtime is reached,
/// so a restart or a changed default never moves the session to another
/// target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FrozenRuntime {
    pub runtime_id: String,
    pub connector: super::RuntimeConnector,
    /// `RuntimeRecord.revision` the selection was read from.
    pub revision: u64,
    pub selected_by: RuntimeSelection,
    /// What the runtime can do at selection (declared baseline, platform as
    /// far as learned): decides the session's cmd_skills.
    #[serde(default)]
    pub caps: super::RuntimeCaps,
    /// What the agent may do there at selection.
    #[serde(default)]
    pub grant: super::RuntimeGrant,
}

impl FrozenRuntime {
    /// The `agent_tool` RuntimeConfig the session executes through.
    pub fn exec(&self) -> serde_json::Value {
        self.connector.exec()
    }

    pub fn baseline(&self) -> buckyos_api::RuntimeBaseline {
        self.caps.baseline
    }

    pub fn is_node(&self) -> bool {
        self.connector.is_node()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuntimeSection {
    #[serde(default)]
    pub requirement: RuntimeRequirement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_plan: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Set by `create_session`; `None` only in sessions created by tests
    /// without an Agent State, which run in the agent's own environment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen: Option<FrozenRuntime>,
}

impl RuntimeSection {
    /// The runtime the session is frozen to (`private` when none).
    pub fn runtime_id(&self) -> &str {
        self.frozen
            .as_ref()
            .map(|f| f.runtime_id.as_str())
            .or(self.requirement.runtime_id.as_deref())
            .unwrap_or(super::PRIVATE_RUNTIME)
    }

    /// Whether the session executes through a Node Executor.
    pub fn is_node(&self) -> bool {
        self.frozen.as_ref().is_some_and(|f| f.is_node())
    }

    /// A session whose working runtime is the private one: it has
    /// `agent-session` and reaches other runtimes with `run` / `copy`.
    pub fn is_private(&self) -> bool {
        self.frozen.as_ref().is_none_or(|f| f.connector.is_native())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceAccess {
    ReadOnly,
    #[default]
    ReadWrite,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRef {
    pub workspace_id: String,
    #[serde(default)]
    pub access: WorkspaceAccess,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceBinding {
    pub workspace_id: String,
    pub revision: u64,
    pub location_revision: u64,
    pub runtime_host: String,
    pub location: super::WorkspaceLocation,
    pub access: WorkspaceAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionMode {
    /// A matching event is an Input: it wakes the session and enters a
    /// controlled input batch.
    Active,
    /// A matching event is an Observe: merged into `pending_events` and
    /// shown as the semi-subscription snapshot before the next controlled
    /// input; never triggers inference by itself.
    Semi,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubscriptionSource {
    /// Another session of the same agent (pull: registry rev compare; always
    /// observed). Also matches bus events with `source = session:<ref>`.
    Session {
        #[serde(rename = "ref")]
        session_ref: String,
    },
    /// Object events bridged into the bus (`source = object:<object>`).
    /// `event` empty or `*` matches every event name.
    ObjectEvent {
        object: String,
        #[serde(default)]
        event: String,
    },
    /// A task (`source = task:<task_id>`).
    Task { task_id: String },
    /// A timer (`source = timer:<name>`).
    Timer { name: String },
    /// A system source (`source = system:<id>`).
    System {
        #[serde(default)]
        id: String,
    },
}

impl SubscriptionSource {
    /// Whether an event of `source_kind:source_id` named `event` belongs to
    /// this subscription (mechanical, structured fields only).
    pub fn matches(&self, source_kind: &str, source_id: &str, event: &str) -> bool {
        match self {
            SubscriptionSource::Session { session_ref } => {
                source_kind == "session" && source_id == session_ref
            }
            SubscriptionSource::ObjectEvent { object, event: e } => {
                source_kind == "object"
                    && source_id == object
                    && (e.is_empty() || e == "*" || e == event)
            }
            SubscriptionSource::Task { task_id } => source_kind == "task" && source_id == task_id,
            SubscriptionSource::Timer { name } => source_kind == "timer" && source_id == name,
            SubscriptionSource::System { id } => {
                source_kind == "system"
                    && (source_id == id
                        || source_id
                            .strip_prefix(id.as_str())
                            .is_some_and(|rest| rest.starts_with(':')))
            }
        }
    }
}

/// Id of the implicit semi subscription every session has on its user's
/// time zone (`source = system:user_timezone`).
pub const USER_TIMEZONE_SUBSCRIPTION: &str = "_user_timezone";
pub const USER_TIMEZONE_SOURCE_ID: &str = "user_timezone";

/// Id of the implicit semi subscription of UI sessions on the notifications
/// shown in their conversation (`source = system:notify:<notify_id>`; a
/// `system:<id>` subscription also takes the sub ids `<id>:<sub>`).
pub const NOTIFY_SUBSCRIPTION: &str = "_notify";

/// Id of the implicit semi subscription every session has on what the user
/// does to the agent's browser in its conversation
/// (`source = system:browser:<group_id>`: taken over, handed back).
pub const BROWSER_SUBSCRIPTION: &str = "_browser";
pub const BROWSER_SOURCE_ID: &str = "browser";

/// Id of a Work Session's implicit timer subscription: while the session
/// waits, the runner ticks it (`policy.tick_secs`, backing off) and the tick
/// opens a Turn.
pub const TASK_WATCH_SUBSCRIPTION: &str = "_task_watch_timer";
/// Name of that timer (`timer:task_watch`).
pub const TASK_WATCH_TIMER: &str = "task_watch";
pub const NOTIFY_SOURCE_ID: &str = "notify";
/// Event of a notification that reached the session's conversation.
pub const NOTIFY_EVENT_DELIVERED: &str = "delivered";
/// A question shown in the conversation is closed: answered, or not.
pub const NOTIFY_EVENT_CLOSED: &str = "closed";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Subscription {
    pub id: String,
    pub mode: SubscriptionMode,
    pub source: SubscriptionSource,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub watch: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InputSourceConfig {
    /// kmsg queue input (all sessions).
    Kmsg {
        id: String,
        queue: String,
        subscriber: String,
    },
}

/// Reply coordinates of a session bound to one conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutboundBinding {
    /// The peer (one-to-one) or the group.
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_session: Option<String>,
    /// MsgObject kind of the replies.
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Channels {
    #[serde(default)]
    pub inputs: Vec<InputSourceConfig>,
    /// Where the session's replies go, fixed when it is created: a reply
    /// whose route differs is not sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbound: Option<OutboundBinding>,
    /// kevent id published after posting; every segment only uses
    /// letters, digits and `_ - .`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_event: Option<String>,
}

impl Channels {
    pub fn kmsg(&self) -> Option<(&str, &str, &str)> {
        self.inputs.iter().find_map(|s| match s {
            InputSourceConfig::Kmsg {
                id,
                queue,
                subscriber,
            } => Some((id.as_str(), queue.as_str(), subscriber.as_str())),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionConfig {
    pub schema: String,
    #[serde(default = "one")]
    pub config_rev: u64,
    pub session: SessionSection,
    #[serde(default)]
    pub prompt: PromptSection,
    #[serde(default)]
    pub runtime: RuntimeSection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_binding: Option<WorkspaceBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subscriptions: Vec<Subscription>,
    /// The AICC routing group of the session's owner its inferences use,
    /// and those of its sub sessions without one of their own (looked up
    /// along `origin.parent_session` at every call). Changed with the
    /// control `route_group`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_group: Option<String>,
    #[serde(default)]
    pub channels: Channels,
    /// Application extension items, preserved verbatim.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
}

fn one() -> u64 {
    1
}

impl SessionConfig {
    pub fn session_id(&self) -> &str {
        &self.session.session_id
    }

    /// The session is a Work past its lifetime (`policy.max_life_secs`).
    pub fn life_over(&self, now_ms: u64) -> bool {
        let life = self.session.policy.max_life_secs.saturating_mul(1000);
        life > 0
            && self.session.kind == SessionKind::Work
            && now_ms >= self.session.created_at_ms.saturating_add(life)
    }

    /// Subscriptions every session has without declaring them.
    pub fn implicit_subscriptions(&self) -> Vec<Subscription> {
        [
            (USER_TIMEZONE_SUBSCRIPTION, USER_TIMEZONE_SOURCE_ID),
            (BROWSER_SUBSCRIPTION, BROWSER_SOURCE_ID),
        ]
        .into_iter()
        .map(|(id, source)| Subscription {
            id: id.to_string(),
            mode: SubscriptionMode::Semi,
            source: SubscriptionSource::System { id: source.to_string() },
            watch: Vec::new(),
        })
        .collect()
    }

    /// The valid subscription an event belongs to: the one named by
    /// `subscription_id` (its source must match), else the first explicit or
    /// implicit subscription whose source matches.
    pub fn subscription_for(
        &self,
        subscription_id: Option<&str>,
        source_kind: &str,
        source_id: &str,
        event: &str,
    ) -> Option<Subscription> {
        let implicit = self.implicit_subscriptions();
        let mut all = self.subscriptions.iter().chain(implicit.iter());
        match subscription_id {
            Some(id) => all
                .find(|s| s.id == id)
                .filter(|s| s.source.matches(source_kind, source_id, event))
                .cloned(),
            None => all
                .find(|s| s.source.matches(source_kind, source_id, event))
                .cloned(),
        }
    }

    /// Input templates and consumption policy in effect for `behavior`
    /// (`None`: the session's base context).
    pub fn input_config(&self, entry: Option<&BehaviorEntry>) -> (InputTemplates, InputSection) {
        match entry {
            Some(e) => (
                e.prompt.templates().over(&self.prompt.templates),
                e.input.unwrap_or(self.prompt.input),
            ),
            None => (self.prompt.templates.clone(), self.prompt.input),
        }
    }

    /// Entry configuration of every behavior
    /// (`extensions.opendan.behaviors`), validated. `process_modes` (the
    /// session level table with a normal-switch fallback) is refused.
    pub fn behaviors(&self) -> std::result::Result<BTreeMap<String, BehaviorEntry>, String> {
        let Some(o) = self.extensions.get("opendan") else {
            return Ok(BTreeMap::new());
        };
        if o.get("process_modes").is_some() {
            return Err(
                "extensions.opendan.process_modes is no longer supported; declare extensions.opendan.behaviors.<name>.mode"
                    .to_string(),
            );
        }
        let Some(b) = o.get("behaviors") else {
            return Ok(BTreeMap::new());
        };
        let map: BTreeMap<String, BehaviorEntry> = serde_json::from_value(b.clone())
            .map_err(|e| format!("extensions.opendan.behaviors: {e}"))?;
        let mut functions: BTreeMap<String, &str> = BTreeMap::new();
        for (name, entry) in &map {
            entry.validate(name)?;
            if let Some(t) = &entry.tool {
                let f = t.function_name(name);
                if let Some(other) = functions.insert(f.clone(), name) {
                    return Err(format!(
                        "behaviors `{other}` and `{name}` both declare the function `{f}`"
                    ));
                }
            }
        }
        for (name, entry) in &map {
            for target in entry.behavior_tools() {
                if !map.get(&target).is_some_and(|t| t.tool.is_some()) {
                    return Err(format!(
                        "behavior `{name}` offers `{}{target}`, but `{target}` is not a frozen sub context behavior with a [tool] declaration",
                        super::behavior::BEHAVIOR_TOOL_PREFIX
                    ));
                }
            }
        }
        Ok(map)
    }

    /// Entry configuration of `behavior`. The session's initial behavior
    /// (`prompt.behavior`) without an entry of its own is a `switch_context`
    /// target running the session's base configuration. Any other behavior
    /// without an entry is an error: there is no fallback mode.
    pub fn behavior_entry(&self, behavior: &str) -> std::result::Result<BehaviorEntry, String> {
        if let Some(e) = self.behaviors()?.remove(behavior) {
            return Ok(e);
        }
        if self.prompt.behavior.as_deref() == Some(behavior) {
            return Ok(BehaviorEntry {
                mode: ContextMode::SwitchContext,
                prompt: BehaviorPrompt::default(),
                input: None,
                llm_context: Value::Null,
                inherit: InheritMode::RecentDialogue,
                tool: None,
                reply: None,
                call_intent: false,
            });
        }
        Err(format!(
            "behavior `{behavior}` has no entry mode (extensions.opendan.behaviors.{behavior}.mode)"
        ))
    }
}
