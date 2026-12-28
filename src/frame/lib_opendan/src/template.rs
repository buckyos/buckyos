//! Session templates (xAgent §4.7): presets of a [`SessionSpec`] selected by
//! `session.class`. A template is resolved when the session is created and
//! lands in existing config fields plus `session.policy`; it is not a
//! protocol object of its own.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{InputChannel, SessionSpec};
use crate::error::{OpenDanError, Result};
use crate::protocol::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turns {
    /// One Turn: the session finishes with its result.
    One,
    /// The session waits for input between Turns and never finishes by
    /// itself.
    Unbounded,
    N(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionTemplate {
    pub class: String,
    pub kind: SessionKind,
    pub turns: Turns,
    pub wait_user_msg: WaitPolicy,
    pub completion: CompletionPolicy,
    pub input: InputChannel,
    pub observe: ObserveScope,
    pub load_hints: bool,
    pub default_behavior: Option<String>,
    pub max_process_depth: u8,
    pub max_sub_sessions: u8,
    pub max_session_depth: u8,
    /// Subscriptions the template registers (there is no "delivered without
    /// a subscription" rule).
    pub implicit_subscriptions: Vec<Subscription>,
    /// Goal Sessions: what a Goal leaves out of its budget and schedule.
    pub goal: Option<GoalDefaults>,
    /// `agent.toml [session.<class>] objective`: the session's objective
    /// for hosts that create it without one of their own (a UI session's
    /// design intent; built-in: [`UI_OBJECTIVE`] / [`GROUP_OBJECTIVE`]).
    pub objective: Option<String>,
    /// `agent.toml [session.<class>] default_cmd_skills`: the command
    /// manuals a session of this class takes when its creator chooses none
    /// (`cmd_skills/<name>/SKILL.md`).
    pub default_cmd_skills: Vec<String>,
    /// `agent.toml [session.<class>] tick_secs`: how long after its last
    /// reply the session's `timer:` subscriptions tick while it waits (0:
    /// never); `tick_max_secs`: what the doubling interval grows to.
    pub tick_secs: u64,
    pub tick_max_secs: u64,
    /// `agent.toml [session.<class>] waits_idle`: it may wait for something
    /// outside while nothing it started runs.
    pub waits_idle: bool,
    /// `agent.toml [session.<class>] max_life_secs`: how long after its
    /// creation a Work goes on at most (0: no limit).
    pub max_life_secs: u64,
    /// `agent.toml [session.<class>] runtime_view`: which runtimes the
    /// session's prompt knows (`chat | work | all`; a UI session `chat`, a
    /// plan `all`).
    pub runtime_view: RuntimeView,
    /// `agent.toml [session.<class>] history_trigger_tokens` /
    /// `history_target_tokens`: a conversation's history ceiling (prompt
    /// review TODO P2-3; `None`: the runner's).
    pub history_trigger_tokens: Option<u32>,
    pub history_target_tokens: Option<u32>,
}

/// Objective of a one-to-one UI session: what the conversation is for,
/// not what one request asks (ARCH §194: a UI session has no fixed purpose).
pub const UI_OBJECTIVE: &str = "The long-lived conversation of this agent with one user. Answer what a conversation can answer; hand work that must happen outside the conversation to intent analysis and relay what it created; when a work session or goal reports back, relay the result; notice and keep what you learn about the user. The conversation never ends by itself.";

/// Objective of a group UI session.
pub const GROUP_OBJECTIVE: &str = "The long-lived presence of this agent in one group, serving its owner only. Answer what a conversation can answer; hand work that must happen outside the conversation to intent analysis and relay what it created; when a work session or goal reports back, relay the result. The conversation never ends by itself.";

/// `agent.toml [session.goal.self_improve]`: the agent's self improvement Goal — it consolidates Memory, keeps the
/// manuals in step with what the work shows and makes the tools work lacks. Which of its duties it has is the owner's
/// (`.meta/skills_state.json` `self_improve`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelfImproveDefaults {
    /// Seed and run the built-in `self_improve` Goal (off: no seeding; an existing Goal gets no session).
    pub enabled: bool,
}

/// `agent.toml [session.goal.agent_budget]`: the agent's background total,
/// shared by every Goal's inferences and the Work they create (not the
/// conversations, not the Work a user starts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentBudget {
    pub window_secs: u64,
    /// `None`: no total.
    pub max_total_tokens: Option<u64>,
}

impl Default for AgentBudget {
    fn default() -> Self {
        Self {
            window_secs: 86_400,
            max_total_tokens: Some(5_000_000),
        }
    }
}

/// `agent.toml [session.goal]` defaults of every Goal (`budget`, the gates
/// of architecture §12.1.1, the built-in Goals), over the built-in ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalDefaults {
    pub budget: GoalBudget,
    /// Hard interval between two inferences of a Goal.
    pub min_interval_secs: u64,
    /// Hard guarantee (`0`: off).
    pub guarantee_secs: u64,
    /// Check timetable of a Goal with a check script and no timetable.
    pub check_every_secs: u64,
    /// What an Activation reads of the earlier ones.
    pub context: GoalContext,
    pub agent_budget: AgentBudget,
    pub self_improve: SelfImproveDefaults,
    /// The first this many Activations of a Goal (every epoch counted; `0`:
    /// none) are the ones most likely to meet a fault: each gets
    /// `early_multiplier` times its activation budget (tokens and wall
    /// clock), and its tokens count against neither the period budget nor
    /// the agent's background total. The Work it creates counts as usual.
    pub early_activations: u32,
    pub early_multiplier: u32,
}

impl Default for GoalDefaults {
    fn default() -> Self {
        Self {
            budget: GoalBudget {
                activation: ActivationBudget {
                    max_total_tokens: Some(400_000),
                    max_runs: Some(8),
                    max_wall_secs: Some(1_800),
                },
                period: PeriodBudget {
                    window_secs: Some(86_400),
                    max_total_tokens: Some(2_000_000),
                    max_activations: None,
                    max_works: Some(24),
                },
            },
            min_interval_secs: 900,
            guarantee_secs: 259_200,
            check_every_secs: 300,
            context: GoalContext::default(),
            agent_budget: AgentBudget::default(),
            self_improve: SelfImproveDefaults::default(),
            early_activations: 3,
            early_multiplier: 10,
        }
    }
}

/// A conversation's own manuals (`extensions.opendan.cmd_skills`): it takes
/// them besides those of its class (as far as [`MAX_CMD_SKILLS`] allows),
/// when it is created and whenever its prompt is frozen again.
pub fn own_cmd_skills(extensions: &std::collections::BTreeMap<String, serde_json::Value>) -> Vec<String> {
    extensions
        .get(OPENDAN_EXTENSION)
        .and_then(|o| o.get("cmd_skills"))
        .and_then(|v| v.as_array())
        .map(|names| names.iter().filter_map(|n| n.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Give the session of `spec` manuals of its own ([`own_cmd_skills`]).
pub fn add_own_cmd_skills(spec: &mut SessionSpec, names: &[&str]) {
    let mut own = own_cmd_skills(&spec.extensions);
    for name in names {
        if !own.iter().any(|n| n == name) {
            own.push(name.to_string());
        }
        if spec.prompt.cmd_skills.len() < MAX_CMD_SKILLS && !spec.prompt.cmd_skills.iter().any(|n| n == name) {
            spec.prompt.cmd_skills.push(name.to_string());
        }
    }
    let opendan = spec.extensions.entry(OPENDAN_EXTENSION.to_string()).or_insert_with(|| json!({}));
    if let Some(o) = opendan.as_object_mut() {
        o.insert("cmd_skills".to_string(), json!(own));
    }
}

/// A conversation whose Work runs one task at a time
/// (`extensions.opendan.serial_work`): its host starts the next only after
/// the one before it succeeded ([`crate::host::queue`]).
pub fn serial_work(extensions: &std::collections::BTreeMap<String, serde_json::Value>) -> bool {
    extensions
        .get(OPENDAN_EXTENSION)
        .and_then(|o| o.get("serial_work"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Make the session of `spec` run its Work one task at a time ([`serial_work`]).
pub fn set_serial_work(spec: &mut SessionSpec) {
    let opendan = spec.extensions.entry(OPENDAN_EXTENSION.to_string()).or_insert_with(|| json!({}));
    if let Some(o) = opendan.as_object_mut() {
        o.insert("serial_work".to_string(), json!(true));
    }
}

impl SessionTemplate {
    /// The built-in templates: `work`, `ui`, `goal`.
    pub fn builtin(class: &str) -> Option<Self> {
        let policy = SessionPolicy::default();
        let base = |kind, turns, wait, input, observe, hints| SessionTemplate {
            class: class.to_string(),
            kind,
            turns,
            wait_user_msg: wait,
            completion: CompletionPolicy::Natural,
            input,
            observe,
            load_hints: hints,
            default_behavior: None,
            max_process_depth: policy.max_process_depth,
            max_sub_sessions: policy.max_sub_sessions,
            max_session_depth: policy.max_session_depth,
            implicit_subscriptions: Vec::new(),
            goal: None,
            objective: None,
            default_cmd_skills: Vec::new(),
            tick_secs: policy.tick_secs,
            tick_max_secs: policy.tick_max_secs,
            waits_idle: policy.waits_idle,
            max_life_secs: policy.max_life_secs,
            runtime_view: if kind == SessionKind::Ui { RuntimeView::Chat } else { RuntimeView::Work },
            history_trigger_tokens: None,
            history_target_tokens: None,
        };
        Some(match class {
            // A Work Session has many Turns: every reply closes one (the
            // progress the caller sees), the end of a task it started or a
            // timer tick while it waits opens the next; only an explicit
            // final report ends it. Nobody answers it and it has no queue.
            // Its first batch recalls Memory by its title and objective, the
            // later ones observe what changed (recall wiring TODO R2).
            "work" => {
                let mut t = base(
                    SessionKind::Work,
                    Turns::Unbounded,
                    WaitPolicy::FinishFailed,
                    InputChannel::None,
                    ObserveScope::Events,
                    true,
                );
                t.completion = CompletionPolicy::ExplicitReport;
                t.implicit_subscriptions.push(Subscription {
                    id: TASK_WATCH_SUBSCRIPTION.into(),
                    mode: SubscriptionMode::Active,
                    source: SubscriptionSource::Timer {
                        name: TASK_WATCH_TIMER.into(),
                    },
                    watch: Vec::new(),
                });
                t
            }
            // The long-lived dialogue entry: bound to one conversation by
            // its `route_key`, replies leave through the outbound sink. It
            // observes the notifications shown in its conversation.
            "ui" => {
                let mut t = base(
                    SessionKind::Ui,
                    Turns::Unbounded,
                    WaitPolicy::Allowed,
                    InputChannel::Queue,
                    ObserveScope::EventsAndActive,
                    true,
                );
                t.implicit_subscriptions.push(Subscription {
                    id: NOTIFY_SUBSCRIPTION.into(),
                    mode: SubscriptionMode::Semi,
                    source: SubscriptionSource::System {
                        id: NOTIFY_SOURCE_ID.into(),
                    },
                    watch: Vec::new(),
                });
                t
            }
            // The context of one epoch of a Goal: every Activation is one
            // Turn; between them it waits for the next run opportunity the
            // runtime posts (`system:goal`), a Work's end or a message
            // handed over from a UI. Nobody answers it directly: a question
            // ends the Activation.
            "goal" => {
                let mut t = base(
                    SessionKind::Goal,
                    Turns::Unbounded,
                    WaitPolicy::EndTurn,
                    InputChannel::Queue,
                    ObserveScope::EventsAndActive,
                    true,
                );
                t.implicit_subscriptions.push(Subscription {
                    id: GOAL_ACTIVATION_SUBSCRIPTION.into(),
                    mode: SubscriptionMode::Active,
                    source: SubscriptionSource::System {
                        id: GOAL_SOURCE_ID.into(),
                    },
                    watch: Vec::new(),
                });
                t.goal = Some(GoalDefaults::default());
                t
            }
            _ => return None,
        })
    }

    /// The template of `class`: the built-in one (`work` for an unknown
    /// class) with the overrides of `agent.toml [session.<class>]`.
    pub fn load(class: &str, agent_root: Option<&Path>) -> Result<Self> {
        let mut t = Self::load_package(class, agent_root)?;
        // The owner's UI set (`skills.ui_set`) takes the place of the package's for new conversations.
        if t.kind == SessionKind::Ui {
            if let Some(names) = agent_root.and_then(crate::skills::ui_override) {
                t.default_cmd_skills = names;
            }
        }
        // What the owner set for every Goal (`goals.settings_set`) goes over the package's.
        if let (Some(g), Some(root)) = (t.goal.as_mut(), agent_root) {
            let owner = crate::goal::owner_settings(root);
            g.budget.activation = owner.activation.over(&g.budget.activation);
        }
        Ok(t)
    }

    /// The template as the package has it: `load` without the owner's settings.
    pub fn load_package(class: &str, agent_root: Option<&Path>) -> Result<Self> {
        let over = agent_root
            .map(|r| r.join("agent.toml"))
            .filter(|p| p.is_file())
            .map(|p| {
                let text = std::fs::read_to_string(&p).map_err(|e| OpenDanError::io(&p, e))?;
                let table: toml::Table = toml::from_str(&text)
                    .map_err(|e| OpenDanError::InvalidArgument(format!("{}: {e}", p.display())))?;
                Ok::<_, OpenDanError>(
                    table
                        .get("session")
                        .and_then(|s| s.get(class))
                        .and_then(|c| c.as_table())
                        .cloned(),
                )
            })
            .transpose()?
            .flatten();
        let mut t = match (Self::builtin(class), &over) {
            (Some(t), _) => t,
            // A class of the package: `base` names the built-in it starts from.
            (None, Some(o)) => {
                let base = o.get("base").and_then(|b| b.as_str()).unwrap_or("work");
                let mut t = Self::builtin(base).ok_or_else(|| {
                    OpenDanError::InvalidArgument(format!(
                        "agent.toml [session.{class}] base: unknown built-in `{base}`"
                    ))
                })?;
                t.class = class.to_string();
                t
            }
            (None, None) => {
                return Err(OpenDanError::InvalidArgument(format!(
                    "unknown session class `{class}` (built-in: work, ui, goal; others need agent.toml [session.{class}])"
                )))
            }
        };
        let Some(over) = over else {
            return Ok(t);
        };
        let bad = |key: &str| {
            OpenDanError::InvalidArgument(format!("agent.toml [session.{class}] {key}: bad value"))
        };
        let parse = |key: &str| -> Result<Option<serde_json::Value>> {
            over.get(key)
                .map(|v| serde_json::to_value(v).map_err(|_| bad(key)))
                .transpose()
        };
        if let Some(v) = over.get("turns") {
            t.turns = match (v.as_str(), v.as_integer()) {
                (Some("one"), _) => Turns::One,
                (Some("unbounded"), _) => Turns::Unbounded,
                (_, Some(n)) if n > 0 => Turns::N(n as u64),
                _ => return Err(bad("turns")),
            };
        }
        if let Some(v) = parse("completion")? {
            t.completion = serde_json::from_value(v).map_err(|_| bad("completion"))?;
        }
        if let Some(v) = parse("wait_user_msg")? {
            t.wait_user_msg = serde_json::from_value(v).map_err(|_| bad("wait_user_msg"))?;
        }
        if let Some(v) = parse("input")? {
            t.input = serde_json::from_value(v).map_err(|_| bad("input"))?;
        }
        if let Some(v) = parse("observe")? {
            t.observe = serde_json::from_value(v).map_err(|_| bad("observe"))?;
        }
        if let Some(v) = over.get("load_hints") {
            t.load_hints = v.as_bool().ok_or_else(|| bad("load_hints"))?;
        }
        if let Some(v) = over.get("default_behavior") {
            t.default_behavior = Some(
                v.as_str()
                    .ok_or_else(|| bad("default_behavior"))?
                    .to_string(),
            );
        }
        if let Some(v) = over.get("objective") {
            t.objective = Some(v.as_str().ok_or_else(|| bad("objective"))?.to_string())
                .filter(|s| !s.trim().is_empty());
        }
        if let Some(v) = over.get("default_cmd_skills") {
            t.default_cmd_skills = v
                .as_array()
                .ok_or_else(|| bad("default_cmd_skills"))?
                .iter()
                .map(|n| n.as_str().map(str::to_string).ok_or_else(|| bad("default_cmd_skills")))
                .collect::<Result<_>>()?;
            crate::state::check_cmd_skill_names(&t.default_cmd_skills).map_err(|e| {
                OpenDanError::InvalidArgument(format!("agent.toml [session.{class}] default_cmd_skills: {e}"))
            })?;
        }
        for (key, slot) in [
            ("tick_secs", &mut t.tick_secs),
            ("tick_max_secs", &mut t.tick_max_secs),
            ("max_life_secs", &mut t.max_life_secs),
        ] {
            if let Some(v) = over.get(key) {
                *slot = v
                    .as_integer()
                    .and_then(|n| u64::try_from(n).ok())
                    .ok_or_else(|| bad(key))?;
            }
        }
        for (key, slot) in [
            ("history_trigger_tokens", &mut t.history_trigger_tokens),
            ("history_target_tokens", &mut t.history_target_tokens),
        ] {
            if let Some(v) = over.get(key) {
                *slot = Some(v.as_integer().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad(key))?);
            }
        }
        if let Some(v) = over.get("waits_idle") {
            t.waits_idle = v.as_bool().ok_or_else(|| bad("waits_idle"))?;
        }
        if let Some(v) = parse("runtime_view")? {
            t.runtime_view = serde_json::from_value(v).map_err(|_| bad("runtime_view (chat | work | all)"))?;
        }
        for (key, slot) in [
            ("max_process_depth", &mut t.max_process_depth),
            ("max_sub_sessions", &mut t.max_sub_sessions),
            ("max_session_depth", &mut t.max_session_depth),
        ] {
            if let Some(v) = over.get(key) {
                *slot = v
                    .as_integer()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or_else(|| bad(key))?;
            }
        }
        if let Some(g) = t.goal.as_mut() {
            if let Some(v) = parse("budget")? {
                let budget: GoalBudget = serde_json::from_value(v)
                    .map_err(|e| OpenDanError::InvalidArgument(format!("agent.toml [session.{class}] budget: {e}")))?;
                g.budget = budget.over(&g.budget);
            }
            for (key, slot) in [
                ("min_interval_secs", &mut g.min_interval_secs),
                ("guarantee_secs", &mut g.guarantee_secs),
                ("check_every_secs", &mut g.check_every_secs),
            ] {
                if let Some(v) = over.get(key) {
                    *slot = v.as_integer().and_then(|n| u64::try_from(n).ok()).ok_or_else(|| bad(key))?;
                }
            }
            if g.check_every_secs < CHECK_MIN_EVERY_SECS {
                return Err(bad("check_every_secs (at least 60)"));
            }
            for (key, slot, min) in [
                ("early_activations", &mut g.early_activations, 0),
                ("early_multiplier", &mut g.early_multiplier, 1),
            ] {
                if let Some(v) = over.get(key) {
                    *slot = v
                        .as_integer()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|n| *n >= min)
                        .ok_or_else(|| bad(key))?;
                }
            }
            if let Some(v) = over.get("context") {
                g.context = v
                    .as_str()
                    .and_then(GoalContext::parse)
                    .ok_or_else(|| bad("context (fresh | carry)"))?;
            }
            if g.guarantee_secs > 0 && g.guarantee_secs < GUARANTEE_MIN_SECS {
                return Err(bad("guarantee_secs (0: off, otherwise at least 3600)"));
            }
            if let Some(a) = over.get("agent_budget") {
                let a = a.as_table().ok_or_else(|| bad("agent_budget"))?;
                for key in a.keys() {
                    if !matches!(key.as_str(), "window_secs" | "max_total_tokens") {
                        return Err(OpenDanError::InvalidArgument(format!(
                            "agent.toml [session.{class}.agent_budget]: unknown key `{key}`"
                        )));
                    }
                }
                if let Some(v) = a.get("window_secs") {
                    g.agent_budget.window_secs = v
                        .as_integer()
                        .and_then(|n| u64::try_from(n).ok())
                        .filter(|n| *n > 0)
                        .ok_or_else(|| bad("agent_budget.window_secs"))?;
                }
                if let Some(v) = a.get("max_total_tokens") {
                    // 0: no total.
                    let n = v.as_integer().and_then(|n| u64::try_from(n).ok()).ok_or_else(|| bad("agent_budget.max_total_tokens"))?;
                    g.agent_budget.max_total_tokens = (n > 0).then_some(n);
                }
            }
            if let Some(c) = over.get("self_improve") {
                let c = c.as_table().ok_or_else(|| bad("self_improve"))?;
                for key in c.keys() {
                    if key != "enabled" {
                        return Err(OpenDanError::InvalidArgument(format!(
                            "agent.toml [session.{class}.self_improve]: unknown key `{key}`"
                        )));
                    }
                }
                if let Some(v) = c.get("enabled") {
                    g.self_improve.enabled = v.as_bool().ok_or_else(|| bad("self_improve.enabled"))?;
                }
            }
        }
        Ok(t)
    }

    /// The objective of a session of this template created without one:
    /// `agent.toml`'s, else the built-in design intent of a UI session
    /// (`group`: one bound to a group conversation).
    pub fn objective_or_default(&self, group: bool) -> String {
        match &self.objective {
            Some(o) => o.clone(),
            None if self.kind == SessionKind::Ui && group => GROUP_OBJECTIVE.to_string(),
            None if self.kind == SessionKind::Ui => UI_OBJECTIVE.to_string(),
            None => String::new(),
        }
    }

    pub fn policy(&self) -> SessionPolicy {
        SessionPolicy {
            wait_user_msg: self.wait_user_msg,
            completion: self.completion,
            observe: self.observe,
            load_hints: self.load_hints,
            max_process_depth: self.max_process_depth,
            max_sub_sessions: self.max_sub_sessions,
            max_session_depth: self.max_session_depth,
            tick_secs: self.tick_secs,
            tick_max_secs: self.tick_max_secs,
            waits_idle: self.waits_idle,
            max_life_secs: self.max_life_secs,
            runtime_view: self.runtime_view,
            reads_messages: false,
            memory: MemoryMode::Normal,
        }
    }

    /// A spec of this template. Subscriptions that need an external producer
    /// (anything but pulled session state) raise `input` to a queue; call
    /// [`SessionTemplate::settle_input`] after adding subscriptions.
    pub fn spec(&self, objective: impl Into<String>) -> SessionSpec {
        let mut spec = SessionSpec::work(objective);
        spec.kind = self.kind;
        spec.class = self.class.clone();
        spec.end_condition = match self.turns {
            Turns::One => EndCondition::default(),
            Turns::Unbounded => EndCondition {
                kind: EndConditionType::MaxTurns,
                detail: json!({ "n": u64::MAX }),
            },
            Turns::N(n) => EndCondition {
                kind: EndConditionType::MaxTurns,
                detail: json!({ "n": n }),
            },
        };
        spec.policy = self.policy();
        spec.prompt.behavior = self.default_behavior.clone();
        spec.prompt.cmd_skills = self.default_cmd_skills.clone();
        spec.prompt.history_trigger_tokens = self.history_trigger_tokens;
        spec.prompt.history_target_tokens = self.history_target_tokens;
        spec.subscriptions = self.implicit_subscriptions.clone();
        spec.input_channel = Some(self.input);
        self.settle_input(&mut spec);
        spec
    }

    /// Decide the input channel once the subscriptions are known. Session
    /// state is pulled and timers are ticked by the runner: neither needs a
    /// queue.
    pub fn settle_input(&self, spec: &mut SessionSpec) {
        let external = spec.subscriptions.iter().any(|s| {
            !matches!(
                s.source,
                SubscriptionSource::Session { .. } | SubscriptionSource::Timer { .. }
            )
        });
        spec.input_channel = Some(
            if external || spec.input_channel == Some(InputChannel::Queue) {
                InputChannel::Queue
            } else {
                self.input
            },
        );
    }
}
