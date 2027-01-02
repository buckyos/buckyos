//! Goals on the AgentRoot (`state/goals/<goal_id>/`): the Goal object, the
//! Goal State its Goal Session keeps, the Activation records and the
//! schedule progress of the host.
//!
//! ```text
//! state/goals/<goal_id>/
//!   goal.json              definition + status + current epoch   (GoalStore, CAS)
//!   revisions/<rev>.json   immutable snapshot per content revision (GoalStore)
//!   changes.jsonl          every change, with who / via / at / reason (GoalStore)
//!   state.json             Goal State                             (driver of the epoch's Goal Session)
//!   activations.jsonl      Activation records                     (same driver, idempotent by (epoch, seq))
//!   epochs/<n>/state.json  Goal State archived when epoch n ended (host)
//!   schedule.json          schedule progress                      (host)
//! ```
//!
//! A Goal is the truth; its Goal Session is derived from `(goal_id, epoch)`
//! and holds no copy of the definition. One Activation is one logical Turn
//! of the Goal Session.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::state::Outcome;

pub const GOAL_SCHEMA: &str = "opendan.goal/1";
pub const GOAL_STATE_SCHEMA: &str = "opendan.goal_state/1";
pub const GOAL_ACTIVATION_SCHEMA: &str = "opendan.goal_activation/1";
pub const GOAL_SCHEDULE_SCHEMA: &str = "opendan.goal_schedule/1";
pub const GOAL_SETTINGS_SCHEMA: &str = "opendan.goal_settings/1";

/// Source id of the events the runtime posts to a Goal Session
/// (`source = system:goal`).
pub const GOAL_SOURCE_ID: &str = "goal";
/// The implicit active subscription of a Goal Session on them.
pub const GOAL_ACTIVATION_SUBSCRIPTION: &str = "_goal_activation";
/// `receipt.extra` key carrying the Activation a batch opened.
pub const RECEIPT_GOAL_ACTIVATION: &str = "goal_activation";
/// `receipt.extra` key carrying the reasons a batch adds to the open
/// Activation it joins.
pub const RECEIPT_GOAL_REASONS: &str = "goal_reasons";

/// Recent entries kept in the bounded lists of a Goal State.
pub const GOAL_ABSORBED_KEEP: usize = 512;
pub const GOAL_RECENT_WORKS_KEEP: usize = 16;
pub const GOAL_QUESTIONS_KEEP: usize = 16;
pub const GOAL_SKIPPED_KEEP: usize = 16;
/// Completed consolidation receipts kept in `GoalState.maintenance`.
pub const MAINTENANCE_RECEIPTS_KEEP: usize = 32;
/// Batches (receipts) one Activation may open.
pub const MAINTENANCE_BATCHES_PER_ACTIVATION: usize = 3;

/// `GoalDefinition.extensions` key of the host's trusted marks.
pub const OPENDAN_EXTENSION: &str = "opendan";
/// `extensions.opendan.builtin` of the agent's built-in Goal.
pub const BUILTIN_SELF_IMPROVE: &str = "self_improve";
/// `GoalCreate.key` the host seeds it with (unique per Agent directory).
pub const BUILTIN_SELF_IMPROVE_KEY: &str = "builtin:self_improve";
/// Policy version of the seeded definition (a higher one revises an existing
/// Goal's definition and marks; never the owner's budget, schedule or status).
pub const SELF_IMPROVE_POLICY_VERSION: u64 = 2;
/// `extensions.opendan.builtin` of the HomeStation Goal: in the owner's main
/// Agent only.
pub const BUILTIN_HOMESTATION: &str = "homestation";
pub const BUILTIN_HOMESTATION_KEY: &str = "builtin:homestation";
pub const HOMESTATION_POLICY_VERSION: u64 = 2;
/// Capability that opens the `memory_consolidation_begin/commit` host tools
/// and binds the drive to the consolidation lease.
pub const CAP_MEMORY_CONSOLIDATION: &str = "memory_consolidation";
/// `extensions.opendan` of a Goal: trusted configuration written by the
/// host's seeding path only (a UI, Goal or Work caller may not set it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpendanGoalExtension {
    /// Stable identity of a built-in Goal (`self_improve`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<String>,
    #[serde(default)]
    pub policy_version: u64,
    /// Host capabilities of its Goal Session (`memory_consolidation`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    /// Whether its Goal Session may record perceptions (the consolidation
    /// Goal must not feed itself).
    #[serde(default = "default_true")]
    pub records_perception: bool,
}

fn default_true() -> bool {
    true
}

impl OpendanGoalExtension {
    pub fn has_capability(&self, cap: &str) -> bool {
        self.capabilities.iter().any(|c| c == cap)
    }

    pub fn self_improve() -> Self {
        Self {
            builtin: Some(BUILTIN_SELF_IMPROVE.to_string()),
            policy_version: SELF_IMPROVE_POLICY_VERSION,
            capabilities: vec![CAP_MEMORY_CONSOLIDATION.to_string()],
            // It consolidates perceptions: it must not feed itself.
            records_perception: false,
        }
    }

    pub fn homestation() -> Self {
        Self {
            builtin: Some(BUILTIN_HOMESTATION.to_string()),
            policy_version: HOMESTATION_POLICY_VERSION,
            capabilities: Vec::new(),
            // What it reads is the owner's reading, not the agent's experience.
            records_perception: false,
        }
    }

    pub fn is_builtin(&self, name: &str) -> bool {
        self.builtin.as_deref() == Some(name)
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalLifecycle {
    /// Has a reachable end (`achieved_when`).
    Achieve,
    /// Keeps a state (`healthy_state`); never achieved.
    #[default]
    Maintain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    Active,
    Paused,
    Achieved,
    Archived,
}

impl GoalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            GoalStatus::Active => "active",
            GoalStatus::Paused => "paused",
            GoalStatus::Achieved => "achieved",
            GoalStatus::Archived => "archived",
        }
    }

    /// The Goal Session of the current epoch is alive.
    pub fn is_live(&self) -> bool {
        matches!(self, GoalStatus::Active | GoalStatus::Paused)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalScope {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// Workspace the Goal Session (and the Work it creates) works in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

/// A method / capability the Goal works with (architecture §10.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GoalSkill {
    pub name: String,
    /// Where it is read (path, object id, behavior name).
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl<'de> Deserialize<'de> for GoalSkill {
    /// A bare string is a skill by name.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Full {
            name: String,
            #[serde(default, rename = "ref")]
            reference: Option<String>,
            #[serde(default)]
            version: Option<String>,
            #[serde(default)]
            note: Option<String>,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Either {
            Name(String),
            Full(Full),
        }
        Ok(match Either::deserialize(d)? {
            Either::Name(name) => GoalSkill {
                name,
                reference: None,
                version: None,
                note: None,
            },
            Either::Full(f) => GoalSkill {
                name: f.name,
                reference: f.reference,
                version: f.version,
                note: f.note,
            },
        })
    }
}

/// Hard limits of one Activation (accumulated over its runs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ActivationBudget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_runs: Option<u32>,
    /// Wall clock from the opening of the Activation: past it no new run
    /// segment starts and the Activation closes as `budget_exhausted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_wall_secs: Option<u64>,
}

impl ActivationBudget {
    pub fn is_empty(&self) -> bool {
        self == &ActivationBudget::default()
    }

    /// `self` over `base`, field by field.
    pub fn over(&self, base: &ActivationBudget) -> ActivationBudget {
        ActivationBudget {
            max_total_tokens: self.max_total_tokens.or(base.max_total_tokens),
            max_runs: self.max_runs.or(base.max_runs),
            max_wall_secs: self.max_wall_secs.or(base.max_wall_secs),
        }
    }
}

/// Limits of one statistics period (fixed windows of `window_secs`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PeriodBudget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_secs: Option<u64>,
    /// Tokens of Activations and absorbed Work together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_activations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_works: Option<u32>,
}

/// Budget of a Goal; a field left out takes `agent.toml [session.goal]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GoalBudget {
    #[serde(default)]
    pub activation: ActivationBudget,
    #[serde(default)]
    pub period: PeriodBudget,
}

impl GoalBudget {
    pub fn is_empty(&self) -> bool {
        self == &GoalBudget::default()
    }

    /// `self` over `base`, field by field.
    pub fn over(&self, base: &GoalBudget) -> GoalBudget {
        GoalBudget {
            activation: self.activation.over(&base.activation),
            period: PeriodBudget {
                window_secs: self.period.window_secs.or(base.period.window_secs),
                max_total_tokens: self
                    .period
                    .max_total_tokens
                    .or(base.period.max_total_tokens),
                max_activations: self.period.max_activations.or(base.period.max_activations),
                max_works: self.period.max_works.or(base.period.max_works),
            },
        }
    }
}

/// `.meta/goal_settings.json` of the AgentRoot: what the owner set for every
/// Goal of the agent (`goals.settings_set`), over `agent.toml
/// [session.goal]`. A Goal's own budget goes over it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalSettings {
    pub schema: String,
    /// The activation budget of a Goal that sets none of its own.
    #[serde(default, skip_serializing_if = "ActivationBudget::is_empty")]
    pub activation: ActivationBudget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub updated_at_ms: u64,
}

impl Default for GoalSettings {
    fn default() -> Self {
        Self {
            schema: GOAL_SETTINGS_SCHEMA.to_string(),
            activation: ActivationBudget::default(),
            updated_by: None,
            updated_at_ms: 0,
        }
    }
}

/// Shortest check timetable (`every_secs`) anyone may set.
pub const CHECK_MIN_EVERY_SECS: u64 = 60;
/// Shortest hard guarantee (it overrides the budget: a short one would
/// infer on and on whatever the budget says).
pub const GUARANTEE_MIN_SECS: u64 = 3_600;

/// When a run opportunity becomes an inference (architecture §12.1.1): the
/// hard guarantee, the hard interval, the period budget (`GoalBudget`) and
/// the check (a timetable and a script).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GoalScheduleSpec {
    /// Check timetable: a check every `every_secs` (none and no `cron`: the
    /// check timetable default when the Goal has a check script, else no
    /// scheduled checks). At least [`CHECK_MIN_EVERY_SECS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_secs: Option<u64>,
    /// Check timetable as a 5-field cron expression on the wall clock of
    /// `timezone` (instead of `every_secs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    /// IANA time zone of `cron` (none: the agent's, then UTC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// The script each scheduled check runs: `true` makes the run
    /// opportunity an inference (none: every scheduled check passes).
    /// Changed through `set_check` only, never by a revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<GoalCheckScript>,
    /// Hard interval: no inference closer than this to the end of the last
    /// one, whatever the trigger (`None`: `[session.goal]
    /// min_interval_secs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_interval_secs: Option<u64>,
    /// Hard guarantee: past this long without an inference one runs
    /// whatever the budget and the check say (`None`: `[session.goal]
    /// guarantee_secs`; `0`: off; otherwise at least
    /// [`GUARANTEE_MIN_SECS`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guarantee_secs: Option<u64>,
    /// The first Activation starts when the Goal Session is created.
    #[serde(default)]
    pub start_on_create: bool,
    /// What an Activation reads of the earlier ones (`None`: `[session.goal]
    /// context`). Changed through `set_check` only, never by a revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<GoalContext>,
}

/// What the context of an Activation starts with besides the system prompt,
/// the Goal header and the inputs of this Activation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalContext {
    /// Nothing: what the earlier Activations left is in the header.
    #[default]
    Fresh,
    /// The history of the Goal Session (compressed like any session's).
    Carry,
}

impl GoalContext {
    pub fn as_str(&self) -> &'static str {
        match self {
            GoalContext::Fresh => "fresh",
            GoalContext::Carry => "carry",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "fresh" => Some(GoalContext::Fresh),
            "carry" => Some(GoalContext::Carry),
            _ => None,
        }
    }
}

impl GoalScheduleSpec {
    pub fn is_empty(&self) -> bool {
        self == &GoalScheduleSpec::default()
    }

    /// A check timetable is set (`every_secs` or `cron`).
    pub fn has_timetable(&self) -> bool {
        self.every_secs.is_some() || self.cron.is_some()
    }
}

/// The check script of a Goal: `state/goals/<id>/checks/<version>.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalCheckScript {
    pub version: u64,
    pub sha256: String,
    /// Who wrote this version: `package:<path>` | `owner` |
    /// `ui_session:<sid>` | `goal_session:<sid>`.
    pub source: String,
    /// The package script a built-in Goal started from (`goal_checks/<name>.ts`
    /// of the AgentRoot): what "restore" copies again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalCreatedBy {
    pub principal: String,
    /// `owner | ui_session:<sid> | opendan` (a Work's: the conversation that
    /// started it).
    pub via: String,
    /// The Work that created it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalSessionRef {
    pub epoch: u64,
    pub sid: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EpochStart {
    Created,
    Reopened,
    Restarted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EpochEnd {
    Archived,
    Achieved,
    /// A restart opened the next epoch (the Work keeps running).
    Restarted,
}

/// What a new epoch keeps of the previous Goal State.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StateKeep {
    /// Everything (reopen's default).
    #[default]
    All,
    /// Only what must not be lost: `active_works`, `absorbed`, `usage`,
    /// `recent_works`, the skills (the initial ones and those the Goal
    /// added) (restart's default).
    Facts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalEpoch {
    pub epoch: u64,
    pub sid: String,
    pub started_at_ms: u64,
    pub start: EpochStart,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub keep: StateKeep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<EpochEnd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_reason: Option<String>,
}

/// `goal.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoalDefinition {
    pub schema: String,
    pub goal_id: String,
    /// Content revision: definition, budget, schedule. Status changes,
    /// reopen and restart do not count.
    pub revision: u64,
    /// Every change of this file (`changes.jsonl` seq of the last one).
    #[serde(default)]
    pub change_seq: u64,
    pub title: String,
    pub objective: String,
    #[serde(default)]
    pub scope: GoalScope,
    #[serde(default)]
    pub lifecycle: GoalLifecycle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub achieved_when: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub healthy_state: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub distance_evaluation: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub initial_skills: Vec<GoalSkill>,
    pub owner: String,
    pub created_by: GoalCreatedBy,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beneficiaries: Vec<String>,
    #[serde(default, skip_serializing_if = "GoalBudget::is_empty")]
    pub budget: GoalBudget,
    #[serde(default, skip_serializing_if = "GoalScheduleSpec::is_empty")]
    pub schedule: GoalScheduleSpec,
    /// Behavior of the Goal Session (`None`: `[session.goal]
    /// default_behavior`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behavior: Option<String>,
    pub status: GoalStatus,
    #[serde(default)]
    pub status_changed_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_by: Option<String>,
    /// The epoch whose Goal Session is current.
    pub session: GoalSessionRef,
    #[serde(default)]
    pub epochs: Vec<GoalEpoch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    pub created_at_ms: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    /// Fields of later phases, preserved verbatim.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
}

impl GoalDefinition {
    /// The host's marks (`None`: an ordinary Goal).
    pub fn opendan(&self) -> Option<OpendanGoalExtension> {
        self.extensions
            .get(OPENDAN_EXTENSION)
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    pub fn is_builtin(&self, name: &str) -> bool {
        self.opendan().is_some_and(|e| e.is_builtin(name))
    }

    pub fn has_capability(&self, cap: &str) -> bool {
        self.opendan().is_some_and(|e| e.has_capability(cap))
    }

    pub fn epoch(&self, n: u64) -> Option<&GoalEpoch> {
        self.epochs.iter().find(|e| e.epoch == n)
    }

    pub fn current_epoch(&self) -> Option<&GoalEpoch> {
        self.epoch(self.session.epoch)
    }
}

/// One line of `changes.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoalChange {
    pub seq: u64,
    pub at_ms: u64,
    /// `created | revised | status | reopened | restarted | epoch_ended`.
    pub kind: String,
    pub who: String,
    /// `owner | ui_session:<sid> | work_session:<sid> | goal_session:<sid> |
    /// opendan`.
    pub via: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub detail: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivationReasonKind {
    Created,
    Scheduled,
    /// A Work of the Goal finished (or needs attention).
    Child,
    /// A message handed over from a UI.
    Feedback,
    Manual,
    Reopened,
    Restarted,
    /// Any other subscribed event (a followed task, an object).
    Event,
    /// A question of the Goal was answered (or closed) by the user:
    /// `ref` is its notification.
    Answer,
    /// The hard guarantee: too long without an inference.
    Guarantee,
}

impl ActivationReasonKind {
    /// Explicit acts and run opportunities the host already let through:
    /// they open an Activation without the gate of events.
    pub fn bypasses_gate(&self) -> bool {
        matches!(
            self,
            Self::Manual | Self::Scheduled | Self::Guarantee | Self::Created | Self::Reopened | Self::Restarted
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ActivationReason {
    pub kind: ActivationReasonKind,
    /// Input key.
    pub key: String,
    /// Work sid (`child`), message key (`feedback`).
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Slots that passed while no fire was possible (`scheduled`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivationOutcome {
    Completed,
    Failed,
    BudgetExhausted,
    Stopped,
    NeedsInput,
}

impl ActivationOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            ActivationOutcome::Completed => "completed",
            ActivationOutcome::Failed => "failed",
            ActivationOutcome::BudgetExhausted => "budget_exhausted",
            ActivationOutcome::Stopped => "stopped",
            ActivationOutcome::NeedsInput => "needs_input",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivationDecision {
    /// Looked, nothing to do now (not "achieved").
    NoAction,
    Acted,
    CreatedWork,
    NeedsInfo,
    /// No valid result was submitted.
    Unknown,
}

impl ActivationDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            ActivationDecision::NoAction => "no_action",
            ActivationDecision::Acted => "acted",
            ActivationDecision::CreatedWork => "created_work",
            ActivationDecision::NeedsInfo => "needs_info",
            ActivationDecision::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ActivationCost {
    #[serde(default)]
    pub runs: u32,
    #[serde(default)]
    pub total_tokens: u64,
}

/// One line of `activations.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoalActivation {
    pub schema: String,
    pub goal_id: String,
    pub epoch: u64,
    /// = the Turn index of the epoch's Goal Session.
    pub seq: u64,
    pub session_id: String,
    pub goal_revision: u64,
    pub started_at_ms: u64,
    pub ended_at_ms: u64,
    #[serde(default)]
    pub reasons: Vec<ActivationReason>,
    pub outcome: ActivationOutcome,
    pub decision: ActivationDecision,
    #[serde(default)]
    pub summary: String,
    /// Where the full report is (`worklog:<sid>:turn:<seq>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub works_created: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub works_absorbed: Vec<String>,
    #[serde(default)]
    pub cost: ActivationCost,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_reason: Option<String>,
    /// The submitted Goal result, as accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LastActivation {
    pub epoch: u64,
    pub seq: u64,
    pub at_ms: u64,
    #[serde(default)]
    pub reasons: Vec<ActivationReason>,
    pub outcome: ActivationOutcome,
    pub decision: ActivationDecision,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalDistance {
    pub text: String,
    #[serde(default)]
    pub observed_at_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<String>,
    /// What is not known (never "no change").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unknowns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalQuestion {
    pub text: String,
    pub at_ms: u64,
    pub epoch: u64,
    pub activation: u64,
    /// The notification that asks it (none: not sent, or no notification
    /// service).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<GoalQuestionStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// The maintenance candidate this question confirms (§5.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_id: Option<String>,
    /// Choices it offers (none: free text only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<QuestionOption>,
    /// Free text is taken besides the choices.
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_text: bool,
}

/// A choice of a [`GoalQuestion`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalQuestionStatus {
    Open,
    Answered,
    Dismissed,
    Expired,
    Canceled,
}

impl GoalQuestionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Answered => "answered",
            Self::Dismissed => "dismissed",
            Self::Expired => "expired",
            Self::Canceled => "canceled",
        }
    }
}

/// A Work of the Goal not absorbed yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalWork {
    pub sid: String,
    #[serde(default)]
    pub objective: String,
    pub epoch: u64,
    pub created_in_activation: u64,
    pub goal_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecentWork {
    pub sid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    #[serde(default)]
    pub one_line_status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_ref: Option<String>,
    /// `(epoch, activation)` that absorbed it.
    pub absorbed_in: (u64, u64),
}

/// Usage of the current statistics period. Tokens are counted by the time
/// their rounds ran (`usage.jsonl` of every session of the Goal), running
/// Work included.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalUsage {
    pub period_start_ms: u64,
    /// Tokens of the Goal Sessions (every epoch) in the period.
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub activations: u64,
    /// Work created in the period.
    #[serde(default)]
    pub works: u64,
    /// Tokens of the Goal's Work in the period, finished or running.
    #[serde(default)]
    pub work_tokens: u64,
    /// Model tokens of its jobs in the period.
    #[serde(default)]
    pub job_tokens: u64,
    /// Tokens of the Goal's first Activations in the period: spent, and
    /// counted in none of the above (`early_activations`).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub early_tokens: u64,
}

impl GoalUsage {
    pub fn total_tokens(&self) -> u64 {
        self.tokens + self.work_tokens + self.job_tokens
    }
}

/// Why an event waits instead of opening an Activation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HoldReason {
    /// Closer than the hard interval to the last inference.
    MinInterval,
    /// The Goal's period budget is used up.
    PeriodBudget,
    /// The agent's background total is used up.
    AgentBudget,
}

impl HoldReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            HoldReason::MinInterval => "min_interval",
            HoldReason::PeriodBudget => "period_budget",
            HoldReason::AgentBudget => "agent_budget",
        }
    }
}

/// Events held by the gate (the Goal Session keeps them in its queue).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalHold {
    pub reason: HoldReason,
    pub since_ms: u64,
    /// When the hold lifts by itself (end of the interval, start of the next
    /// period).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// When the budget was read last (a budget hold is read again at most
    /// once a minute).
    #[serde(default)]
    pub checked_at_ms: u64,
}

/// Events the gate held in the current period (one per hold, however long
/// it lasted).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalHolds {
    #[serde(default)]
    pub period_start_ms: u64,
    #[serde(default)]
    pub min_interval: u64,
    #[serde(default)]
    pub budget: u64,
}

/// `state.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoalState {
    pub schema: String,
    pub goal_id: String,
    /// Monotonic; every published change.
    pub rev: u64,
    pub epoch: u64,
    /// Goal revision the last Activation worked with.
    #[serde(default)]
    pub goal_revision_seen: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activation: Option<LastActivation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance: Option<GoalDistance>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<String>,
    /// Questions for the user: sent as notifications when the host has a
    /// notification service; answers come back as `answer` Activations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<GoalQuestion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_works: Vec<GoalWork>,
    /// Work whose end was taken in by an Activation (any epoch; bounded).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub absorbed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_works: Vec<RecentWork>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub current_skills: Vec<GoalSkill>,
    #[serde(default)]
    pub usage: GoalUsage,
    /// Activations in a row that ended `no_action`.
    #[serde(default)]
    pub consecutive_no_action: u32,
    /// Activations in a row that failed, ran out of budget or left no valid
    /// result (a stopped one changes nothing).
    #[serde(default)]
    pub activations_failed_in_a_row: u32,
    /// When that row began (names it: the host tells the user once per row).
    #[serde(default)]
    pub failing_since_ms: u64,
    /// Work taken in that did not succeed, in a row.
    #[serde(default)]
    pub works_failed_in_a_row: u32,
    /// Events waiting for the gate right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holding: Option<GoalHold>,
    #[serde(default)]
    pub holds: GoalHolds,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<Value>,
    /// The consolidation Goal's typed maintenance state (receipts,
    /// candidates, consolidation summary); committed with the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance: Option<MaintenanceState>,
    #[serde(default)]
    pub updated_at_ms: u64,
}

impl GoalState {
    pub fn initial(goal: &GoalDefinition, epoch: u64, now_ms: u64) -> Self {
        Self {
            schema: GOAL_STATE_SCHEMA.to_string(),
            goal_id: goal.goal_id.clone(),
            rev: 1,
            epoch,
            goal_revision_seen: 0,
            last_activation: None,
            distance: None,
            pending: Vec::new(),
            questions: Vec::new(),
            active_works: Vec::new(),
            absorbed: Vec::new(),
            recent_works: Vec::new(),
            current_skills: goal.initial_skills.clone(),
            usage: GoalUsage {
                period_start_ms: now_ms,
                ..Default::default()
            },
            consecutive_no_action: 0,
            activations_failed_in_a_row: 0,
            failing_since_ms: 0,
            works_failed_in_a_row: 0,
            holding: None,
            holds: GoalHolds::default(),
            last_error: None,
            maintenance: None,
            updated_at_ms: now_ms,
        }
    }

    /// The state a new epoch starts with.
    pub fn for_epoch(&self, goal: &GoalDefinition, epoch: u64, keep: StateKeep, now_ms: u64) -> Self {
        let mut next = match keep {
            StateKeep::All => self.clone(),
            StateKeep::Facts => {
                let mut s = GoalState::initial(goal, epoch, now_ms);
                // What the Goal added for itself (its tools, the methods it
                // found) survives a fresh context.
                for k in &self.current_skills {
                    match s.current_skills.iter_mut().find(|x| x.name == k.name) {
                        Some(x) => *x = k.clone(),
                        None => s.current_skills.push(k.clone()),
                    }
                }
                s.active_works = self.active_works.clone();
                s.absorbed = self.absorbed.clone();
                s.recent_works = self.recent_works.clone();
                s.usage = self.usage.clone();
                s.holds = self.holds.clone();
                s.consecutive_no_action = self.consecutive_no_action;
                s.activations_failed_in_a_row = self.activations_failed_in_a_row;
                s.failing_since_ms = self.failing_since_ms;
                s.works_failed_in_a_row = self.works_failed_in_a_row;
                s.goal_revision_seen = self.goal_revision_seen;
                s.maintenance = self.maintenance.clone();
                s
            }
        };
        next.epoch = epoch;
        next.rev = self.rev + 1;
        next.updated_at_ms = now_ms;
        next
    }

    /// An Activation closed at `now_ms`: what it adds to the row of failed
    /// ones.
    pub fn note_activation_end(&mut self, outcome: ActivationOutcome, decision: ActivationDecision, now_ms: u64) {
        let failed = match outcome {
            ActivationOutcome::Stopped => return,
            ActivationOutcome::Failed | ActivationOutcome::BudgetExhausted => true,
            ActivationOutcome::Completed => decision == ActivationDecision::Unknown,
            ActivationOutcome::NeedsInput => false,
        };
        if !failed {
            self.activations_failed_in_a_row = 0;
            return;
        }
        if self.activations_failed_in_a_row == 0 {
            self.failing_since_ms = now_ms;
        }
        self.activations_failed_in_a_row = self.activations_failed_in_a_row.saturating_add(1);
    }

    pub fn is_absorbed(&self, sid: &str) -> bool {
        self.absorbed.iter().any(|s| s == sid)
    }

    pub fn maintenance_mut(&mut self) -> &mut MaintenanceState {
        self.maintenance.get_or_insert_with(MaintenanceState::default)
    }
}

/// Stage of a consolidation receipt (§4.1): each step is re-entrant, a
/// crash resumes from the stage it reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptStage {
    /// The batch was read (and, with `plan`, the plan persisted).
    Prepared,
    /// The Memory envelope is committed under `operation_id`.
    MemoryCommitted,
    /// Candidates are published to the Goal State.
    Published,
    /// Cleanup of the disposed bodies ran (retried on its own when it
    /// failed: `cleanup_pending`).
    Completed,
    /// The commit was refused for good (a stale lease); needs attention.
    Failed,
}

/// One batch of one Activation of the consolidation Goal (§4.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConsolidationReceipt {
    /// Stable operation id = Memory idempotency key.
    pub operation_id: String,
    pub epoch: u64,
    pub activation: u64,
    pub batch_id: String,
    pub graph_seq: u64,
    /// Materials that may be disposed by this batch.
    #[serde(default)]
    pub refs: Vec<String>,
    /// The complete `Batch` (replayed into the commit as it was read).
    pub batch: Value,
    /// The complete `ConsolidationCommit` once submitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Value>,
    pub stage: ReceiptStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_occasion: Option<String>,
    #[serde(default)]
    pub operations: u64,
    #[serde(default)]
    pub dispositions: u64,
    #[serde(default)]
    pub cleanup_pending: bool,
    pub created_at_ms: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

impl ConsolidationReceipt {
    pub fn is_open(&self) -> bool {
        !matches!(self.stage, ReceiptStage::Completed | ReceiptStage::Failed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CandidateKind {
    Goal,
    Schedule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CandidateStatus {
    Proposed,
    NeedsConfirmation,
    Approved,
    Materializing,
    Created,
    Linked,
    Rejected,
    Expired,
    Blocked,
}

/// A Goal / schedule the consolidation discovered (§5.1). P0 freezes the
/// contract; discovery and confirmation are P1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaintenanceCandidate {
    pub candidate_id: String,
    pub revision: u64,
    pub kind: CandidateKind,
    pub semantic_key: String,
    pub title: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<String>,
    /// `explicit | inferred`.
    pub intent_basis: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub proposed: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_budget: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_effects: Vec<String>,
    pub status: CandidateStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at_ms: Option<u64>,
    pub created_at_ms: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
}

/// `GoalState.maintenance` of the consolidation Goal.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaintenanceState {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receipts: Vec<ConsolidationReceipt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<MaintenanceCandidate>,
    /// Last commit that really changed or disposed something.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_successful_consolidation_at_ms: Option<u64>,
    #[serde(default)]
    pub consolidations: u64,
    #[serde(default)]
    pub operations: u64,
    #[serde(default)]
    pub dispositions: u64,
    /// Batches read but never committed (recovery dropped them; the
    /// material stays for the next batch).
    #[serde(default)]
    pub abandoned_batches: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

impl MaintenanceState {
    pub fn open_receipts(&self) -> impl Iterator<Item = &ConsolidationReceipt> {
        self.receipts.iter().filter(|r| r.is_open())
    }

    pub fn receipt_mut(&mut self, operation_id: &str) -> Option<&mut ConsolidationReceipt> {
        self.receipts.iter_mut().find(|r| r.operation_id == operation_id)
    }

    /// Drop the oldest completed receipts beyond the keep bound.
    pub fn trim(&mut self) {
        let completed = self.receipts.iter().filter(|r| !r.is_open()).count();
        let mut extra = completed.saturating_sub(MAINTENANCE_RECEIPTS_KEEP);
        self.receipts.retain(|r| {
            if extra > 0 && !r.is_open() {
                extra -= 1;
                false
            } else {
                true
            }
        });
    }
}

/// A scheduled fire written before it is posted (re-posted with the same
/// key after a crash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PendingFire {
    pub slot: u64,
    pub key: String,
    pub missed: u64,
}

/// The scheduled run opportunity the Goal Session has not taken in yet: no
/// second one is posted meanwhile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WaitingFire {
    pub key: String,
    pub epoch: u64,
    /// Slots that passed since the last fire, those that came while it
    /// waits included.
    pub missed: u64,
}

/// Summary of Memory's pending work (the `memory.status` call of a check).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MaintenancePending {
    #[serde(default)]
    pub new: usize,
    #[serde(default)]
    pub due: usize,
    #[serde(default)]
    pub waiting: usize,
    #[serde(default)]
    pub retry_cleanup: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_deadline: Option<String>,
    /// Oldest material not disposed yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_at_ms: Option<u64>,
}

impl MaintenancePending {
    pub fn backlog(&self) -> bool {
        self.new > 0 || self.due > 0
    }
}

/// What Memory holds for the consolidation (`memory.status` of a check).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryStatus {
    /// Version vector of Memory: changes whenever anything was written.
    pub digest: String,
    /// The full check (absent unless asked for with `full`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<MaintenancePending>,
    #[serde(default)]
    pub due_reviews: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_review_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SkippedFire {
    pub slot: u64,
    pub at_ms: u64,
    /// `paused | not_active | min_interval | period_budget | agent_budget |
    /// guarantee | waiting | check_false | check_error`.
    pub reason: String,
}

/// What a check returned (`true`: the run opportunity became an inference).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    True,
    False,
    Error,
}

impl CheckOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            CheckOutcome::True => "true",
            CheckOutcome::False => "false",
            CheckOutcome::Error => "error",
        }
    }
}

/// The last check the host ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckRecord {
    pub at_ms: u64,
    pub outcome: CheckOutcome,
    /// The script's `reason` (`true`), or the error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Version of the script that ran.
    #[serde(default)]
    pub script_version: u64,
    #[serde(default)]
    pub elapsed_ms: u64,
    /// Title of the notification the check had the host send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notified: Option<String>,
    /// The gate held the Goal's inferences while it ran (`min_interval`,
    /// `period_budget`, `agent_budget`, `guarantee`, `waiting`): a `true` was
    /// set aside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
}

/// Periods before the current one whose [`GateStats`] are kept.
pub const GATE_STATS_KEEP: usize = 14;

/// What the gate did in the current period (host side; held events are in
/// the Goal State's `holds`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GateStats {
    #[serde(default)]
    pub period_start_ms: u64,
    /// Scheduled run opportunities skipped by the hard interval.
    #[serde(default)]
    pub skipped_min_interval: u64,
    /// … by the Goal's period budget or the agent's total.
    #[serde(default)]
    pub skipped_budget: u64,
    #[serde(default)]
    pub checks_true: u64,
    #[serde(default)]
    pub checks_false: u64,
    #[serde(default)]
    pub checks_error: u64,
    #[serde(default)]
    pub guarantees: u64,
    /// Notifications the checks had the host send (no inference).
    #[serde(default)]
    pub notified: u64,
}

/// `schedule.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoalSchedule {
    pub schema: String,
    pub goal_id: String,
    /// `local` (phase 1).
    pub backend: String,
    /// The timetable the slots count in (`every:<secs>` |
    /// `cron:<expr>@<zone>`; a changed one starts counting again).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timetable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_slot: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<PendingFire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_posted_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<WaitingFire>,
    #[serde(default)]
    pub last_fire_at_ms: u64,
    /// Epoch whose start event (`created / reopened / restarted`) was
    /// posted.
    #[serde(default)]
    pub start_posted_epoch: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedFire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<CheckRecord>,
    /// Checks in a row that failed (thrown, timed out, wrong result).
    #[serde(default)]
    pub check_errors: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check_error: Option<String>,
    /// The `state` the script returned last, given back to the next check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_state: Option<Value>,
    #[serde(default)]
    pub stats: GateStats,
    /// The periods before (oldest first).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub past_stats: Vec<GateStats>,
    /// The quiet stretch (its start) the last hard guarantee was posted
    /// for: one per stretch.
    #[serde(default)]
    pub guarantee_posted_for_ms: u64,
    /// The hard guarantee was posted for the current row of check errors:
    /// one per row.
    #[serde(default)]
    pub guarantee_posted_for_errors: bool,
    /// The row of failed Activations (its start) the user was told about.
    #[serde(default)]
    pub failing_notified_for_ms: u64,
    /// The epoch whose Goal Session finished while the Goal was active and
    /// the user was told about: one notice per epoch.
    #[serde(default)]
    pub ended_notified_epoch: u64,
    /// When the host last restarted the Goal by itself (its session had
    /// lost a workspace that is usable again), and the epoch that started:
    /// an epoch it started that ends again within the cool-down is not
    /// restarted by it again.
    #[serde(default)]
    pub auto_restarted_at_ms: u64,
    #[serde(default)]
    pub auto_restarted_epoch: u64,
    /// A built-in Goal switched off in `agent.toml`: no session, no checks.
    #[serde(default)]
    pub switched_off: bool,
    #[serde(default)]
    pub updated_at_ms: u64,
}

impl GoalSchedule {
    pub fn new(goal_id: &str, backend: &str) -> Self {
        Self {
            schema: GOAL_SCHEDULE_SCHEMA.to_string(),
            goal_id: goal_id.to_string(),
            backend: backend.to_string(),
            timetable: None,
            last_slot: None,
            pending: None,
            last_posted_key: None,
            waiting: None,
            last_fire_at_ms: 0,
            start_posted_epoch: 0,
            skipped: Vec::new(),
            last_error: None,
            last_check: None,
            check_errors: 0,
            last_check_error: None,
            check_state: None,
            stats: GateStats::default(),
            past_stats: Vec::new(),
            guarantee_posted_for_ms: 0,
            guarantee_posted_for_errors: false,
            failing_notified_for_ms: 0,
            ended_notified_epoch: 0,
            auto_restarted_at_ms: 0,
            auto_restarted_epoch: 0,
            switched_off: false,
            updated_at_ms: 0,
        }
    }

    /// Statistics of the period that `now_ms` falls in.
    pub fn stats_mut(&mut self, period_start_ms: u64) -> &mut GateStats {
        if self.stats.period_start_ms != period_start_ms {
            let ended = std::mem::replace(
                &mut self.stats,
                GateStats {
                    period_start_ms,
                    ..Default::default()
                },
            );
            if ended.period_start_ms > 0 {
                self.past_stats.push(ended);
                let extra = self.past_stats.len().saturating_sub(GATE_STATS_KEEP);
                self.past_stats.drain(..extra);
            }
        }
        &mut self.stats
    }

    pub fn skip(&mut self, slot: u64, at_ms: u64, reason: &str) {
        self.skipped.push(SkippedFire {
            slot,
            at_ms,
            reason: reason.to_string(),
        });
        let extra = self.skipped.len().saturating_sub(GOAL_SKIPPED_KEEP);
        self.skipped.drain(..extra);
    }
}

/// `distance` of a Goal result: a sentence, or the structured form.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DistanceInput {
    Text(String),
    Full {
        text: String,
        #[serde(default)]
        evidence_refs: Vec<String>,
        #[serde(default)]
        unknowns: Vec<String>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkillsChange {
    #[serde(default)]
    pub add: Vec<GoalSkill>,
    /// Skill names.
    #[serde(default)]
    pub remove: Vec<String>,
}

/// `result` of the final `report` of an Activation (checked by the runtime;
/// a result that does not match makes the `report` call fail).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GoalResult {
    /// `no_action | acted | created_work | needs_info`.
    pub decision: ActivationDecision,
    #[serde(default)]
    pub distance: Option<DistanceInput>,
    /// Replaces the open items.
    #[serde(default)]
    pub pending: Option<Vec<String>>,
    /// Questions for the user (replace the open ones; each reaches the
    /// user as a notification).
    #[serde(default)]
    pub questions: Option<Vec<QuestionInput>>,
    #[serde(default)]
    pub skills: Option<SkillsChange>,
}

/// A question of a Goal result: a sentence answered in free text, or one
/// with choices.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum QuestionInput {
    Text(String),
    Full(QuestionFull),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionFull {
    pub text: String,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    /// Free text besides the choices (without choices it is always taken).
    #[serde(default)]
    pub allow_text: bool,
}

/// Choices one question may offer.
pub const QUESTION_OPTIONS_MAX: usize = 8;

impl QuestionInput {
    pub fn text(&self) -> &str {
        match self {
            QuestionInput::Text(t) => t,
            QuestionInput::Full(q) => &q.text,
        }
    }

    pub fn options(&self) -> &[QuestionOption] {
        match self {
            QuestionInput::Text(_) => &[],
            QuestionInput::Full(q) => &q.options,
        }
    }

    pub fn allow_text(&self) -> bool {
        match self {
            QuestionInput::Text(_) => false,
            QuestionInput::Full(q) => q.allow_text,
        }
    }

    fn check(&self) -> Result<(), String> {
        if self.text().trim().is_empty() {
            return Err("a question has a text".into());
        }
        let options = self.options();
        if options.len() > QUESTION_OPTIONS_MAX {
            return Err(format!("a question offers at most {QUESTION_OPTIONS_MAX} options"));
        }
        let mut ids = std::collections::BTreeSet::new();
        for o in options {
            if o.id.trim().is_empty() || o.label.trim().is_empty() {
                return Err("an option of a question has an id and a label".into());
            }
            if !ids.insert(o.id.as_str()) {
                return Err(format!("the options of a question have different ids, `{}` comes twice", o.id));
            }
        }
        Ok(())
    }
}

impl GoalResult {
    pub fn parse(v: &Value) -> Result<Self, String> {
        let r: GoalResult = serde_json::from_value(v.clone()).map_err(|e| {
            format!(
                "the result of a Goal Activation is {{decision: no_action | acted | created_work | needs_info, distance?, pending?, questions?: [\"text\" | {{text, options?: [{{id, label}}], allow_text?}}], skills?: {{add?, remove?}}}}: {e}"
            )
        })?;
        if r.decision == ActivationDecision::Unknown {
            return Err("decision `unknown` is recorded by the runtime; report what you decided".into());
        }
        for q in r.questions.iter().flatten() {
            q.check()?;
        }
        Ok(r)
    }
}

/// The Activation in progress of a Goal Session (= its open Turn).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpenActivation {
    pub seq: u64,
    pub goal_revision: u64,
    #[serde(default)]
    pub reasons: Vec<ActivationReason>,
    pub started_at_ms: u64,
    /// Length of the session's `usage.jsonl` when it opened: its tokens are
    /// the records after it.
    #[serde(default)]
    pub usage_offset: u64,
    /// What it reads of the earlier Activations, decided when it opened.
    pub context: GoalContext,
    /// Length of the committed worklog when it opened: its history with a
    /// fresh context is what comes after.
    #[serde(default)]
    pub worklog_offset: u64,
    /// Effective limits, frozen when it opened. Its tokens and runs are
    /// those of the `usage.jsonl` records after `usage_offset`.
    #[serde(default)]
    pub budget: ActivationBudget,
    /// One of the Goal's first Activations (`agent.toml [session.goal]
    /// early_activations`, every epoch counted): its budget is
    /// `early_multiplier` times the usual one, and its Rounds count against
    /// neither the period budget nor the agent's total.
    #[serde(default, skip_serializing_if = "is_false")]
    pub early: bool,
    /// Work whose end it consumed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub absorbed: Vec<String>,
}

/// How the Goal Session ends (decided by its Goal).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalEnding {
    pub end: EpochEnd,
    pub outcome: Outcome,
    #[serde(default)]
    pub reason: String,
    /// The Goal's running Work is stopped too (archive).
    #[serde(default)]
    pub cascade: bool,
}

/// `state.json.goal` of a Goal Session: the Goal State the session owns
/// (committed with the session, published to `state/goals/<id>/state.json`
/// afterwards), Activation records not appended yet, the open Activation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoalSessionState {
    pub goal_id: String,
    pub epoch: u64,
    pub state: GoalState,
    /// `state.rev` published last.
    #[serde(default)]
    pub published_rev: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unwritten: Vec<GoalActivation>,
    /// What the Activation opened last reads of the earlier ones (how the
    /// history is read between two Activations).
    #[serde(default)]
    pub context: GoalContext,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation: Option<OpenActivation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending: Option<GoalEnding>,
}

impl GoalSessionState {
    /// Committed changes the Agent State does not have yet.
    pub fn needs_flush(&self) -> bool {
        self.published_rev < self.state.rev || !self.unwritten.is_empty()
    }
}
