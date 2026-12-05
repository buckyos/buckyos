//! Session creation, reading and posting (§4.8, §4.5).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::channel::InputChannelFactory;
use crate::error::{OpenDanError, Result};
use crate::ids;
use crate::protocol::*;
use crate::session::{render_readme, Publish, SessionDir};
use crate::state::AgentStateClient;

/// What a creator asks for. Everything not given takes the protocol default.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSpec {
    pub kind: SessionKind,
    #[serde(default = "default_class")]
    pub class: String,
    /// Explicit session id; must be unique within the agent (§4.2) — the caller owns
    /// that guarantee. Normally left empty.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Driving identity (defaults to the creator).
    #[serde(default)]
    pub driver: Option<String>,
    #[serde(default = "default_via")]
    pub via: String,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    #[serde(default)]
    pub route_key: Option<String>,
    #[serde(default)]
    pub origin: Option<Origin>,
    #[serde(default)]
    pub objective: String,
    /// A short name of the work, shown where sessions are listed (cut to
    /// [`TITLE_MAX_CHARS`]).
    #[serde(default)]
    pub title: Option<String>,
    /// The LLM usecase the session runs on, over its behaviors' own.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub end_condition: EndCondition,
    #[serde(default)]
    pub scope: Option<Scope>,
    #[serde(default)]
    pub input_policy: InputPolicy,
    #[serde(default)]
    pub acl: Acl,
    #[serde(default)]
    pub task_binding: Option<Value>,
    /// User time zone bound to the session (IANA name).
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub prompt: PromptSection,
    #[serde(default)]
    pub runtime: RuntimeSection,
    #[serde(default)]
    pub workspace: Option<WorkspaceRef>,
    #[serde(default)]
    pub artifact_id: Option<String>,
    #[serde(default)]
    pub subscriptions: Vec<Subscription>,
    #[serde(default)]
    pub extensions: BTreeMap<String, Value>,
    /// Session template policy (`session.policy`).
    #[serde(default)]
    pub policy: SessionPolicy,
    /// What the session's input queue takes. Every session gets a queue when
    /// the host has a queue client (controls always go through it); `None`
    /// here: the template did not say, msg / event inputs are taken.
    #[serde(default)]
    pub input_channel: Option<InputChannel>,
    /// Reply coordinates of a session bound to one conversation.
    #[serde(default)]
    pub outbound: Option<OutboundBinding>,
    /// Freeze the session's behaviors from the agent's catalog at creation
    /// (xAgent §6.3). A creator that cannot read the catalog leaves it to
    /// the driver's first drive.
    #[serde(default)]
    pub freeze: bool,
    /// Goal Sessions: the Goal and epoch (see [`ensure_goal_session`]).
    #[serde(default)]
    pub goal: Option<GoalBinding>,
    /// The agent's owner (DID), when the creator knows it.
    #[serde(default)]
    pub owner: Option<String>,
    /// The creator chose `prompt.cmd_skills` for this work: one the
    /// session-runtime does not meet refuses the creation instead of being
    /// left out.
    #[serde(default)]
    pub require_cmd_skills: bool,
}

/// Input channel of a session (xAgent §4.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputChannel {
    /// The queue only takes controls (`session.input_policy = none`):
    /// bootstrap material comes from `prompt.initial_inputs`, no msg can be
    /// posted later.
    None,
    /// The queue takes msg / event inputs too; the host must have a queue
    /// client.
    Queue,
}

fn default_class() -> String {
    "work".to_string()
}

fn default_via() -> String {
    "app".to_string()
}

impl SessionSpec {
    pub fn work(objective: impl Into<String>) -> Self {
        Self {
            kind: SessionKind::Work,
            class: default_class(),
            session_id: None,
            driver: None,
            via: default_via(),
            idempotency_key: None,
            route_key: None,
            origin: None,
            objective: objective.into(),
            title: None,
            model: None,
            end_condition: EndCondition::default(),
            scope: None,
            input_policy: InputPolicy::Any,
            acl: Acl::default(),
            task_binding: None,
            timezone: None,
            prompt: PromptSection::default(),
            runtime: RuntimeSection::default(),
            workspace: None,
            artifact_id: None,
            subscriptions: Vec::new(),
            extensions: BTreeMap::new(),
            policy: SessionPolicy::default(),
            input_channel: None,
            outbound: None,
            freeze: false,
            goal: None,
            owner: None,
            require_cmd_skills: false,
        }
    }
}

fn same_session_identity(c: &SessionConfig, agent_did: &str, spec: &SessionSpec, who: &str, driver: &str) -> bool {
    c.session.agent_did == agent_did
        && c.session.kind == spec.kind
        && c.session.created_by.principal == who
        && c.session.driver.principal == driver
        && c.session.idempotency_key == spec.idempotency_key
        && c.workspace == spec.workspace
        && c.runtime.runtime_id() == spec.runtime.runtime_id()
}

/// How long a node runtime found unreachable stays refused before whatever
/// needs it next asks its executor again.
pub const RUNTIME_RECHECK_MS: u64 = 5_000;

/// The one place a session's working runtime is chosen (runtime lifecycle
/// TODO §0.3): where its `shell` runs. A chat (UI session) always runs on
/// the agent's private runtime (M1); any other session takes an explicit
/// choice, else the parent's frozen runtime, else the private runtime —
/// the owner's default runtime never decides it. The workspace never takes
/// part: it keeps its own runtime and directory. The choice is frozen into
/// `runtime.frozen` before anything else happens; a registered runtime that
/// is not usable now is refused, never replaced.
pub async fn freeze_runtime(agent: &dyn AgentStateClient, spec: &mut SessionSpec) -> Result<()> {
    let explicit = spec
        .runtime
        .requirement
        .runtime_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .map(|id| canonical_runtime(id).to_string());
    let inherited = spec
        .runtime
        .frozen
        .as_ref()
        .filter(|f| f.selected_by == RuntimeSelection::Inherited)
        .map(|f| f.runtime_id.clone());
    let chat = spec.kind == SessionKind::Ui;
    let (runtime_id, selected_by) = match (explicit, inherited) {
        (Some(e), _) => (e, RuntimeSelection::Explicit),
        (None, Some(i)) if !chat => (i, RuntimeSelection::Inherited),
        _ => (PRIVATE_RUNTIME.to_string(), RuntimeSelection::Private),
    };
    let frozen = match crate::runtime::lookup_rechecked(agent, &runtime_id).await? {
        Some(record) => {
            if record.lifecycle == RuntimeLifecycle::Retired {
                return Err(OpenDanError::Bind(format!(
                    "runtime `{runtime_id}` is retired (withdrawn, expired or unregistered); it is kept for its history only"
                )));
            }
            if !record.usable() {
                return Err(OpenDanError::Bind(format!(
                    "runtime `{runtime_id}` is not available: {}; the work can run on the private runtime, or the owner opens `{runtime_id}` in the runtime directory",
                    record
                        .last_error
                        .clone()
                        .unwrap_or_else(|| format!("{:?}", record.availability))
                )));
            }
            // A read-only grant hosts no work that writes (R-U11): a plan
            // or an exploration may still run there.
            if record.grant.read_only() && spec.kind == SessionKind::Work && !behavior_reads_only(agent, spec).await {
                return Err(OpenDanError::Bind(format!(
                    "runtime `{runtime_id}` grants this agent read-only operations ({:?}); work that writes runs on the private runtime or a runtime with write operations",
                    record.grant.ops
                )));
            }
            if record.connector.is_node() {
                crate::runtime::check_node_placement(agent, &record).await?;
            }
            FrozenRuntime {
                runtime_id: record.runtime_id.clone(),
                connector: record.connector.clone(),
                revision: record.revision,
                selected_by,
                caps: record.caps.clone(),
                grant: record.grant.clone(),
            }
        }
        // A host that registered no runtimes (tests, bare `xagent`): only
        // the agent's own environment exists, declared as the container is.
        None if runtime_id == PRIVATE_RUNTIME => FrozenRuntime {
            runtime_id: PRIVATE_RUNTIME.into(),
            connector: RuntimeConnector::Native { aliases: Vec::new(), computer: None },
            revision: 0,
            selected_by,
            caps: RuntimeCaps {
                platform: RuntimePlatform::local(),
                baseline: buckyos_api::RuntimeBaseline::Extended,
                ..Default::default()
            },
            grant: RuntimeGrant::private(),
        },
        None => {
            return Err(OpenDanError::Bind(format!(
                "runtime `{runtime_id}` is not registered (see `runtime list`)"
            )))
        }
    };
    // A template's declared runtime kind must not contradict the choice.
    if let Some(kind) = spec
        .prompt
        .llm_context
        .get("runtime")
        .and_then(|r| r.get("kind"))
        .and_then(Value::as_str)
    {
        let node_kind = kind == agent_tool::runtime::node::REMOTE_NODE_KIND;
        if node_kind != frozen.is_node() {
            return Err(OpenDanError::InvalidArgument(format!(
                "the template declares runtime kind `{kind}`, which cannot run on runtime `{}`",
                frozen.runtime_id
            )));
        }
    }
    // The private runtime needs no identity requirement (its native runtime
    // derives its own id); every other runtime is required by id at the
    // binding.
    spec.runtime.requirement.runtime_id = if frozen.connector.is_native() {
        None
    } else {
        Some(frozen.runtime_id.clone())
    };
    spec.runtime.frozen = Some(frozen);
    Ok(())
}

/// Whether the session's entry behavior only reads (a plan, an
/// exploration): decided by the catalog's `capabilities.workspace`.
async fn behavior_reads_only(agent: &dyn AgentStateClient, spec: &SessionSpec) -> bool {
    match spec.prompt.behavior.as_deref() {
        Some(b) => agent
            .behaviors()
            .get(b)
            .await
            .ok()
            .flatten()
            .and_then(|b| b.capabilities.workspace)
            == Some(WorkspaceAccess::ReadOnly),
        None => false,
    }
}

/// Create a session directory under `parent_dir` (any location, §4.1),
/// create its kmsg input queue, and register it in the Agent State.
///
/// Idempotent for the same `(agent, creator, idempotency_key)`: a retry
/// finishes a half-done creation (directory exists → registration still
/// happens).
pub async fn create_session(
    parent_dir: &Path,
    spec: SessionSpec,
    agent: &dyn AgentStateClient,
    who: &str,
    channels: &dyn InputChannelFactory,
) -> Result<SessionDir> {
    let mut spec = spec;
    if spec.kind == SessionKind::Goal && (spec.goal.is_none() || spec.session_id.is_none()) {
        return Err(OpenDanError::InvalidArgument(
            "goal sessions are created by the host for a goal (`xagent goal create`, kRPC goals.create)".into(),
        ));
    }
    if spec.kind == SessionKind::Ui && spec.route_key.is_none() {
        // Not bound to a mailbox (a local dialogue): a route of its own.
        spec.route_key = Some(match &spec.idempotency_key {
            Some(k) => format!("local:{k}"),
            None => format!("local:{}", uuid::Uuid::new_v4().simple()),
        });
    }
    let agent_did = agent.agent_did().to_string();
    if spec.require_cmd_skills {
        crate::state::check_named_skills(agent.behaviors(), &spec.prompt.cmd_skills).await?;
    }
    freeze_runtime(agent, &mut spec).await?;
    // The entry behavior may only read the workspace (a plan): its binding
    // is narrowed, the grant it hands on to its sub sessions is not.
    let read_only = match (&spec.workspace, spec.prompt.behavior.as_deref()) {
        (Some(_), Some(b)) => agent
            .behaviors()
            .get(b)
            .await
            .ok()
            .flatten()
            .and_then(|b| b.capabilities.workspace)
            == Some(WorkspaceAccess::ReadOnly),
        _ => false,
    };
    let sid = match &spec.session_id {
        Some(s) => {
            ids::validate_session_id(s)?;
            s.clone()
        }
        None => {
            let key = ids::session_identity_key(
                spec.kind,
                &agent_did,
                who,
                spec.idempotency_key.as_deref(),
                spec.route_key.as_deref(),
            )?;
            agent.sessions().reserve_id(spec.kind, &key, Some(parent_dir)).await?
        }
    };
    let driver = spec.driver.clone().unwrap_or_else(|| who.to_string());
    if let Some(frozen) = &spec.runtime.frozen {
        if let Err(e) = agent
            .runtimes()
            .note_usage(&frozen.runtime_id, &RuntimeUsageEvent::Session { session_id: sid.clone() })
            .await
        {
            log::debug!("runtime {} usage not noted: {e}", frozen.runtime_id);
        }
    }
    if spec.prompt.initial_inputs.len() > MAX_PENDING_INPUTS {
        return Err(OpenDanError::InvalidArgument(format!(
            "prompt.initial_inputs holds at most {MAX_PENDING_INPUTS} records"
        )));
    }
    for i in &spec.prompt.initial_inputs {
        i.validate()?;
        if !matches!(i.input, SessionInput::Msg(_)) {
            return Err(OpenDanError::InvalidArgument(
                "prompt.initial_inputs only takes msg records".into(),
            ));
        }
    }
    let controls_only = spec.input_channel == Some(InputChannel::None);
    if controls_only {
        spec.input_policy = InputPolicy::None;
    }
    let queue_client = match spec.input_channel {
        Some(InputChannel::Queue) => Some(channels.queue_client().ok_or_else(|| {
            OpenDanError::Channel("the session takes input but the host has no queue client".into())
        })?),
        _ => channels.queue_client(),
    };
    if queue_client.is_some()
        && !controls_only
        && !spec.policy.reads_messages
        && !spec.prompt.initial_inputs.is_empty()
    {
        return Err(OpenDanError::InvalidArgument(
            "prompt.initial_inputs is the bootstrap material of a session whose queue takes no msg; post to the queue instead".into(),
        ));
    }

    // Input queue: created by the creator (usually the driver's app), other
    // apps may post (control / msg). "Already exists" counts as success.
    let mut inputs = Vec::new();
    if let Some(client) = queue_client {
        let (app, owner) = ids::parse_app_principal(&driver)
            .unwrap_or_else(|| ("opendan".to_string(), "unknown".to_string()));
        let queue =
            crate::channel::kmsg::ensure_queue(&client, &ids::queue_name(&agent_did, &sid), &app, &owner)
                .await?;
        let subscriber = ids::subscriber_id(&agent_did, &sid);
        crate::channel::kmsg::ensure_subscription(
            &client,
            &queue,
            &subscriber,
            &owner,
            &app,
            buckyos_api::msg_queue::SubPosition::Earliest,
        )
        .await?;
        inputs.push(InputSourceConfig::Kmsg {
            id: "q".to_string(),
            queue,
            subscriber,
        });
    }
    let wake_event = ids::wake_event(agent.agent_id(), &sid);

    let mut config = SessionConfig {
        schema: SESSION_CONFIG_SCHEMA.to_string(),
        config_rev: 1,
        session: SessionSection {
            session_id: sid.clone(),
            agent_did: agent_did.clone(),
            kind: spec.kind,
            class: spec.class.clone(),
            created_at_ms: crate::now_ms(),
            created_by: CreatedBy {
                principal: who.to_string(),
                via: spec.via.clone(),
            },
            driver: DriverRef {
                principal: driver.clone(),
            },
            idempotency_key: spec.idempotency_key.clone(),
            route_key: spec.route_key.clone(),
            origin: spec.origin.clone(),
            objective: spec.objective.clone(),
            title: spec.title.as_deref().and_then(clip_title),
            model: spec.model.clone(),
            end_condition: spec.end_condition.clone(),
            scope: spec.scope.clone(),
            input_policy: spec.input_policy,
            acl: spec.acl.clone(),
            task_binding: spec.task_binding.clone(),
            timezone: spec.timezone.clone(),
            policy: spec.policy.clone(),
            goal: spec.goal.clone(),
            owner: spec.owner.clone(),
        },
        prompt: spec.prompt.clone(),
        runtime: spec.runtime.clone(),
        workspace: spec.workspace.clone(),
        workspace_binding: crate::runtime::resolve_workspace(agent, spec.workspace.as_ref())
            .await?
            .map(|b| WorkspaceBinding {
                access: if read_only { WorkspaceAccess::ReadOnly } else { b.access },
                ..b
            }),
        artifact_id: spec.artifact_id.clone(),
        subscriptions: spec.subscriptions.clone(),
        route_group: None,
        channels: Channels {
            inputs,
            outbound: spec.outbound.clone(),
            wake_event: Some(wake_event.clone()),
        },
        extensions: spec.extensions.clone(),
    };
    if spec.freeze {
        match crate::state::freeze_config(&mut config, agent.behaviors(), who).await {
            Ok(()) => {}
            // A wrong behavior / entry mode is the creator's error.
            Err(e @ OpenDanError::InvalidArgument(_)) => return Err(e),
            Err(e) => log::info!(
                "session {sid}: behaviors not frozen at creation ({e}); the driver freezes them"
            ),
        }
    }
    if spec.require_cmd_skills {
        if let Some(unmet) = config
            .prompt
            .frozen
            .as_ref()
            .filter(|f| !f.unavailable_cmd_skills.is_empty())
        {
            return Err(OpenDanError::InvalidArgument(format!(
                "cmd_skills not available on runtime `{}`: {}; choose another runtime for this work or other manuals",
                config.runtime.runtime_id(),
                unmet
                    .unavailable_cmd_skills
                    .iter()
                    .map(|u| format!("{} ({})", u.name, u.reason))
                    .collect::<Vec<_>>()
                    .join("; ")
            )));
        }
    }
    let created = WorklogBody::Created {
        session_id: sid.clone(),
        kind: spec.kind.as_str().to_string(),
        by: who.to_string(),
        objective: spec.objective.clone(),
        at_ms: crate::now_ms(),
        model: spec.model.clone(),
    };
    let readme = render_readme(&config);
    // ACL: no file-level ACL exists yet (§1.5); `acl` is recorded only.
    let (sd, publish) = SessionDir::publish_new(parent_dir, &config, created, &readme)?;
    // The host counts what work was created with (`skills_state.json` `usage`): the manuals it froze, or none. A plan
    // only chooses for its Todos and is not counted.
    if publish != Publish::AlreadyExists && spec.kind == SessionKind::Work {
        if let Some(frozen) = config.prompt.frozen.as_ref().filter(|_| !config.prompt.entry_takes_candidates()) {
            let names: Vec<String> = frozen.cmd_skills.iter().map(|c| c.name.clone()).collect();
            if let Err(e) = agent.behaviors().note_skills_frozen(&names, &sid).await {
                log::warn!("session {sid}: skill usage not counted: {e}");
            }
        }
    }
    let existing = sd.config()?;
    if publish == Publish::AlreadyExists
        && !((spec.idempotency_key.is_some() || spec.kind == SessionKind::Ui)
            && same_session_identity(&existing, &agent_did, &spec, who, &driver))
    {
        return Err(OpenDanError::SessionIdConflict(sid));
    }
    let canonical = crate::canonical_path(sd.path()).unwrap_or_else(|_| sd.path().to_path_buf());
    let entry = RegistryEntry {
        session_id: sid.clone(),
        kind: existing.session.kind,
        class: existing.session.class.clone(),
        created_by: existing.session.created_by.clone(),
        idempotency_key: existing.session.idempotency_key.clone(),
        route_key: existing.session.route_key.clone(),
        driver: existing.session.driver.clone(),
        location: canonical.display().to_string(),
        input_queue: existing.channels.kmsg().map(|(_, q, _)| q.to_string()),
        wake_event: existing.channels.wake_event.clone(),
        agent_access: existing.session.acl.agent_access,
        origin: existing.session.origin.clone(),
        // What the session may do with its workspace: its binding's access.
        workspace: existing.workspace.clone().map(|w| WorkspaceRef {
            access: existing
                .workspace_binding
                .as_ref()
                .map(|b| b.access)
                .unwrap_or(w.access),
            ..w
        }),
        artifact_id: existing.artifact_id.clone(),
        objective: existing.session.objective.clone(),
        title: existing.session.title.clone(),
        scope: existing.session.scope.clone(),
        goal_id: existing
            .session
            .goal
            .as_ref()
            .map(|g| g.goal_id.clone())
            .or_else(|| {
                existing
                    .session
                    .origin
                    .as_ref()
                    .and_then(|o| o.goal.as_ref())
                    .map(|g| g.goal_id.clone())
            }),
        runtime_id: existing.runtime.frozen.as_ref().map(|f| f.runtime_id.clone()),
        runtime_unavailable: None,
        status: SessionStatus::created(crate::now_ms()),
        unreachable: false,
        location_rev: 0,
    };
    agent.sessions().register(entry, who).await?;
    // A parent's attention to its sub sessions is implicit: its runner
    // reads them from the registry by `origin.parent_session` (xAgent §4.14).
    Ok(sd)
}

/// What a reader gets back (§4.8 `read_session`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionView {
    pub entry: RegistryEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SessionState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worklog: Vec<WorklogEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Read a session through the registry. `agent_side` readers honour
/// `agent_access = status_only`. Worklog tails are read backwards from the
/// committed end only.
pub async fn read_session(
    agent: &dyn AgentStateClient,
    sid: &str,
    agent_side: bool,
    with_report: bool,
    worklog_tail: usize,
) -> Result<SessionView> {
    let entry = agent
        .sessions()
        .lookup(sid)
        .await?
        .ok_or_else(|| OpenDanError::NotFound(format!("session {sid}")))?;
    let mut view = SessionView {
        entry: entry.clone(),
        state: None,
        report: None,
        worklog: Vec::new(),
        note: None,
    };
    if agent_side && entry.agent_access == AgentAccess::StatusOnly {
        view.note = Some("session exposes its status only (agent_access = status_only)".into());
        return Ok(view);
    }
    let sd = match SessionDir::open(&entry.location) {
        Ok(sd) => sd,
        Err(e) => {
            view.note = Some(format!("session directory not readable: {e}"));
            return Ok(view);
        }
    };
    let state = sd.state()?;
    if with_report {
        view.report = sd.report();
    }
    if worklog_tail > 0 {
        view.worklog = sd
            .worklog()
            .recent(state.worklog.committed_bytes, worklog_tail)?
            .into_iter()
            .map(|(_, e)| e)
            .collect();
    }
    view.state = Some(state);
    Ok(view)
}

/// Which records of a session's worklog [`read_session_records`] returns.
#[derive(Debug, Clone, Default)]
pub struct RecordRange {
    /// Only this Turn's.
    pub turn: Option<u64>,
    /// From this position on (a page's `next_after`), else from the start.
    pub after: Option<u64>,
    /// The ones before this position (a page's `next_before`).
    pub before: Option<u64>,
    /// At most this many (1-200).
    pub limit: usize,
}

/// A page of a session's original records. Positions and Turn numbers never
/// change: the worklog only grows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRecords {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    pub records: Vec<WorklogEntry>,
    /// Where to go on (`None`: nothing follows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_after: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_before: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Read a session's records by Turn and position, as an agent-side reader
/// (`agent_access = status_only` is honoured).
pub async fn read_session_records(
    agent: &dyn AgentStateClient,
    sid: &str,
    range: &RecordRange,
) -> Result<SessionRecords> {
    let entry = agent
        .sessions()
        .lookup(sid)
        .await?
        .ok_or_else(|| OpenDanError::NotFound(format!("session {sid}")))?;
    let mut out = SessionRecords {
        session_id: sid.to_string(),
        turn: range.turn,
        records: Vec::new(),
        next_after: None,
        next_before: None,
        note: None,
    };
    if entry.agent_access == AgentAccess::StatusOnly {
        out.note = Some("session exposes its status only (agent_access = status_only)".into());
        return Ok(out);
    }
    let sd = SessionDir::open(&entry.location)?;
    let committed = sd.state()?.worklog.committed_bytes;
    let limit = range.limit.clamp(1, 200);
    if let Some(before) = range.before {
        let page = sd.worklog().page(committed, range.turn, Some(before), None, limit)?;
        out.records = page.entries;
        out.next_before = page.next_before;
        return Ok(out);
    }
    // One page reads a bounded stretch: go on until it holds something.
    let mut after = range.after.unwrap_or(0);
    loop {
        let page = sd
            .worklog()
            .page(committed, range.turn, None, Some(after), limit - out.records.len())?;
        let past = range.turn.is_some_and(|t| {
            page.entries.is_empty() && out.records.last().and_then(|e| e.body.turn()) == Some(t)
        });
        out.records.extend(page.entries);
        let stuck = page.next_after == after;
        after = page.next_after;
        if out.records.len() >= limit || after >= committed || stuck || past {
            break;
        }
    }
    out.next_after = (after < committed && out.records.len() >= limit).then_some(after);
    Ok(out)
}

/// Post a record to a session's input bus through the registry (anyone
/// with write access to its queue). Publishes the wake event when a waker
/// is configured. `input_full` (64 pending records) and `queue_missing`
/// (the driver recreates a lost queue) are retryable.
pub async fn post_input(agent: &dyn AgentStateClient, sid: &str, input: &PostedInput) -> Result<u64> {
    agent.sessions().post_input(sid, input).await
}

/// Where a sub session works.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubWorkspace {
    #[default]
    Inherit,
    None,
    Id(String),
}

/// What a session asks for when it hands a piece of work to a sub session
/// (xAgent §4.11). A sub session is an ordinary session whose
/// `origin.parent_session` names its parent.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubSessionSpec {
    pub objective: String,
    /// A short name of the work (cut to [`TITLE_MAX_CHARS`]).
    #[serde(default)]
    pub title: Option<String>,
    /// First inputs (text messages from the agent itself).
    #[serde(default)]
    pub msgs: Vec<String>,
    /// Data objects attached to the first message.
    #[serde(default)]
    pub attachments: Vec<(String, Option<String>)>,
    /// The LLM usecase the sub session runs on (`None`: its behavior's
    /// model; never inherited from the parent).
    #[serde(default)]
    pub model: Option<String>,
    /// Attach an excerpt of the parent's last `n` dialogue records.
    #[serde(default)]
    pub context_recent: usize,
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub behavior: Option<String>,
    /// The sub session's cmd_skills, chosen now (at most
    /// [`MAX_CMD_SKILLS`]). `None`: a Work parent's frozen choice (the
    /// manuals still installed and on; a plan freezes none, so its Todos
    /// take only what it names), else the template's default.
    #[serde(default)]
    pub cmd_skills: Option<Vec<String>>,
    #[serde(default)]
    pub workspace: SubWorkspace,
    /// Explicit runtime id requirement (`None`: inherit the parent's
    /// runtime configuration).
    #[serde(default)]
    pub runtime_id: Option<String>,
    #[serde(default)]
    pub report: ReportMode,
    /// The sub session takes msg input and may wait for it.
    #[serde(default)]
    pub interactive: bool,
    /// The sub session takes its parent's msg / event inputs (a Todo's
    /// updates); it still never waits for input.
    #[serde(default)]
    pub queued: bool,
    /// Messages reach the sub session while it works
    /// (`SessionPolicy.reads_messages`); it still never waits for one.
    #[serde(default)]
    pub reads_messages: bool,
    /// `(run_id, call_id)` of the creating tool call: the idempotency key.
    #[serde(default)]
    pub call: Option<(String, String)>,
    /// Idempotency key when there is no call identity.
    #[serde(default)]
    pub key: Option<String>,
}

/// An objective longer than this is logged: it is meant to be one or two
/// sentences of the result, with the details in the first message.
pub const OBJECTIVE_NOTE_CHARS: usize = 600;

/// Most a dialogue excerpt carries (prompt review TODO P1-7, Q4: by length,
/// not by time): the latest records that fit, each cut to
/// [`EXCERPT_RECORD_CHARS`].
pub const EXCERPT_MAX_CHARS: usize = 3_000;
pub const EXCERPT_RECORD_CHARS: usize = 600;

/// Last `n` dialogue records of a session (what the user and the agent said),
/// oldest first, at most [`EXCERPT_MAX_CHARS`]: a labelled excerpt, not the
/// session's context. What the host added is left out — background lines,
/// hand-overs (`<process_result>`), format corrections, control notes — and
/// of a structured reply only its `reply` text is kept.
pub fn dialogue_excerpt(sd: &SessionDir, n: usize) -> Result<String> {
    if n == 0 {
        return Ok(String::new());
    }
    let state = sd.state()?;
    let mut lines = Vec::new();
    let mut used = 0usize;
    let mut r = sd.worklog().reverse(state.worklog.committed_bytes, 0)?;
    while lines.len() < n {
        let Some((_, e)) = r.next_json::<WorklogEntry>()? else {
            break;
        };
        let (role, text) = match e.body {
            WorklogBody::UserMessage { content, .. } => ("user", excerpt_user_text(&content)),
            WorklogBody::AssistantMessage { assistant, .. } => ("assistant", excerpt_reply_text(&assistant)),
            WorklogBody::Step { assistant, correction: false, .. } => ("assistant", excerpt_reply_text(&assistant)),
            _ => continue,
        };
        let Some(text) = text else {
            continue;
        };
        let mut cut: String = text.chars().take(EXCERPT_RECORD_CHARS).collect();
        if cut.len() < text.len() {
            cut.push('…');
        }
        let line = format!("[{role}] {cut}");
        if used + line.len() > EXCERPT_MAX_CHARS && !lines.is_empty() {
            break;
        }
        used += line.len() + 1;
        lines.push(line);
    }
    lines.reverse();
    Ok(lines.join("\n"))
}

/// What a person said in an input: without the background block, the
/// hand-over of a returned sub context and the host's own corrections and
/// notes (`None`: nothing is left).
fn excerpt_user_text(content: &str) -> Option<String> {
    let mut text = content.to_string();
    for (open, close) in [
        ("<<background_context>>", "<</background_context>>"),
        ("<process_result", "</process_result>"),
        ("<plan_todos", "</plan_todos>"),
    ] {
        while let Some(at) = text.find(open) {
            let end = text[at..].find(close).map(|e| at + e + close.len()).unwrap_or(text.len());
            text.replace_range(at..end, "");
        }
    }
    let text: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("<context_switch "))
        .collect();
    let text = text.join("\n");
    let host = ["Your reply does not meet the required format", "[control]", "[outcome"];
    (!text.is_empty() && !host.iter().any(|h| text.starts_with(h))).then_some(text)
}

/// What the agent said: the `reply` of a structured reply (one without a
/// reply — a routing decision — says nothing to the user), else the text.
fn excerpt_reply_text(assistant: &str) -> Option<String> {
    let text = assistant.trim();
    if text.is_empty() {
        return None;
    }
    let body = text
        .strip_prefix("```json")
        .and_then(|t| t.strip_suffix("```"))
        .unwrap_or(text)
        .trim();
    if body.starts_with('{') {
        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(body) {
            return m
                .get("reply")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(str::to_string);
        }
    }
    Some(text.to_string())
}

/// The routing group in force for a session and the session that set it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteGroupRef {
    pub group_id: String,
    pub session_id: String,
}

/// The routing group in force for `sid`: its own `route_group`, else the
/// nearest one along `origin.parent_session`. Read at every call, so a
/// parent's change reaches the sub sessions it already has.
pub async fn route_group_of(agent: &dyn AgentStateClient, sid: &str) -> Result<Option<RouteGroupRef>> {
    let mut cur = Some(sid.to_string());
    let mut depth = 0;
    while let Some(id) = cur {
        depth += 1;
        if depth > 33 {
            break;
        }
        let Some(entry) = agent.sessions().lookup(&id).await? else {
            break;
        };
        let cfg = SessionDir::open(&entry.location)?.config()?;
        if let Some(group_id) = cfg.route_group.filter(|g| !g.is_empty()) {
            return Ok(Some(RouteGroupRef { group_id, session_id: id }));
        }
        cur = entry.origin.and_then(|o| o.parent_session);
    }
    Ok(None)
}

/// Nesting depth of `sid` below its root session.
async fn session_depth(agent: &dyn AgentStateClient, entry: &RegistryEntry) -> Result<usize> {
    let mut depth = 0;
    let mut cur = entry.origin.as_ref().and_then(|o| o.parent_session.clone());
    while let Some(p) = cur {
        depth += 1;
        if depth > 32 {
            break;
        }
        cur = agent
            .sessions()
            .lookup(&p)
            .await?
            .and_then(|e| e.origin.and_then(|o| o.parent_session));
    }
    Ok(depth)
}

/// Idempotency key of a sub session: its creating call, or the explicit
/// key (`None`: neither, every creation is a new session).
fn sub_session_key(parent_sid: &str, sub: &SubSessionSpec) -> Option<String> {
    match (&sub.call, &sub.key) {
        (Some((run, call)), _) => Some(format!("sub:{}", ids::h(&[parent_sid, run, call]))),
        (None, Some(k)) => Some(format!("sub:{}", ids::h(&[parent_sid, k]))),
        (None, None) => None,
    }
}

/// The id [`create_sub_session`] gives the sub session `sub` of
/// `parent_sid` created by `who` — known before it exists, so a creator can
/// record it first and find it again after a crash. Needs an idempotency
/// identity (`sub.call` or `sub.key`).
pub async fn sub_session_id(
    agent: &dyn AgentStateClient,
    who: &str,
    parent_sid: &str,
    sub: &SubSessionSpec,
) -> Result<String> {
    let key = sub_session_key(parent_sid, sub).ok_or_else(|| {
        OpenDanError::InvalidArgument("a sub session id is only known for a creating call or a key".into())
    })?;
    let class = sub.class.clone().unwrap_or_else(|| "work".to_string());
    let template = crate::template::SessionTemplate::load(&class, agent.agent_root())?;
    let key = ids::session_identity_key(template.kind, agent.agent_did(), who, Some(&key), None)?;
    let parent = agent.sessions().lookup(parent_sid).await?
        .ok_or_else(|| OpenDanError::NotFound(format!("parent session {parent_sid}")))?;
    agent.sessions().reserve_id(template.kind, &key, Path::new(&parent.location).parent()).await
}

/// Apply `accept | discard` to a finished Work that has no input queue,
/// where no drive would ever apply a posted decision: under the session's
/// own lock, by its driver (`who`). The artifact version, when there is
/// one, is decided first. Returns the new acceptance.
pub async fn decide_unqueued(
    agent: &dyn AgentStateClient,
    who: &str,
    sid: &str,
    decision: &str,
    note: Option<&str>,
) -> Result<Acceptance> {
    let entry = agent
        .sessions()
        .lookup(sid)
        .await?
        .ok_or_else(|| OpenDanError::NotFound(format!("session {sid}")))?;
    let sd = SessionDir::open(&entry.location)?;
    let holder = HolderInfo {
        runner_id: ids::new_runner_id(),
        principal: who.to_string(),
        host: Some(crate::runtime::native_host_id()),
        pid: std::process::id(),
        runtime_id: None,
    };
    let lease = match sd.acquire(holder)? {
        crate::lock::Acquire::Acquired(l) => l,
        crate::lock::Acquire::Busy(info) => {
            return Err(OpenDanError::Busy {
                resource: format!("session:{sid}"),
                holder: info.and_then(|i| serde_json::to_value(i).ok()),
            })
        }
    };
    let result = decide_locked(agent, &sd, &lease, who, decision, note).await;
    lease.release();
    result
}

async fn decide_locked(
    agent: &dyn AgentStateClient,
    sd: &SessionDir,
    lease: &crate::lock::Lease,
    who: &str,
    decision: &str,
    note: Option<&str>,
) -> Result<Acceptance> {
    let mut s = sd.load(lease)?;
    if s.config.session.kind != SessionKind::Work || !s.state.is_finished() {
        return Err(OpenDanError::InvalidArgument(format!(
            "session {} is not a finished work session: a decision applies to a result",
            sd.sid()
        )));
    }
    let target = match decision {
        "accept" => Acceptance::Accepted,
        "discard" => Acceptance::Discarded,
        other => {
            return Err(OpenDanError::InvalidArgument(format!(
                "decide takes accept | discard, not `{other}`"
            )))
        }
    };
    if s.state.acceptance == target {
        return Ok(target);
    }
    let valid = match target {
        Acceptance::Accepted => s.state.acceptance == Acceptance::Pending,
        _ => matches!(s.state.acceptance, Acceptance::Pending | Acceptance::Accepted),
    };
    if !valid {
        return Err(OpenDanError::InvalidArgument(format!(
            "decide `{decision}` is not valid while acceptance is {:?}",
            s.state.acceptance
        )));
    }
    let mut head_after = None;
    if let Some(aid) = s.config.artifact_id.clone() {
        let holder = HolderInfo {
            runner_id: ids::new_runner_id(),
            principal: who.to_string(),
            host: Some(crate::runtime::native_host_id()),
            pid: std::process::id(),
            runtime_id: None,
        };
        let alease = match agent.locks().acquire(&format!("artifact:{aid}"), holder)? {
            crate::lock::Acquire::Acquired(l) => l,
            crate::lock::Acquire::Busy(info) => {
                return Err(OpenDanError::Busy {
                    resource: format!("artifact:{aid}"),
                    holder: info.and_then(|i| serde_json::to_value(i).ok()),
                })
            }
        };
        let ver = format!("v-{}", sd.sid());
        let r = agent.artifacts().decide(&alease, &aid, &ver, decision).await;
        alease.release();
        head_after = Some(r?.head_after);
    }
    let mut report = Value::Null;
    if target == Acceptance::Discarded {
        let r = DiscardReport {
            reverted: Vec::new(),
            workspace: if s.config.workspace.is_some() { "unsupported" } else { "none" }.into(),
            unsupported: crate::runner::side_effects_of(&s)?,
            head_moved_to: head_after,
            note: note.map(str::to_string),
        };
        report = serde_json::to_value(&r).unwrap_or(Value::Null);
        let mut result = s.state.result.clone().unwrap_or_else(|| serde_json::json!({}));
        result["discard_report"] = report.clone();
        s.state.result = Some(result);
    }
    s.state.acceptance = target;
    s.state.pending_decision = None;
    s.append_worklog(
        lease,
        vec![WorklogBody::Decide {
            decision: decision.to_string(),
            by: who.to_string(),
            report,
        }],
    )?;
    s.commit_state(lease)?;
    let status = s.status(lease.epoch());
    if let Err(e) = agent.sessions().report_state(lease, sd.sid(), status).await {
        log::warn!("report state of {}: {e}", sd.sid());
    }
    Ok(target)
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Is a Work ready to be created (architecture §3.1, §14.5; TODO G1)? One
/// mechanical check for every entry: a task to do; and for a Goal's Work
/// (N4), no second unfinished Work of the Goal with the same task, and a
/// piece of the Goal, never the Goal itself.
async fn check_ready(
    agent: &dyn AgentStateClient,
    pcfg: &SessionConfig,
    objective: &str,
    unfinished: &[RegistryEntry],
) -> Result<()> {
    let want = normalized(objective);
    if want.is_empty() {
        return Err(OpenDanError::InvalidArgument("a work session needs an objective".into()));
    }
    if let Some(b) = &pcfg.session.goal {
        if let Some(same) = unfinished.iter().find(|e| normalized(&e.objective) == want) {
            return Err(OpenDanError::InvalidArgument(format!(
                "work session {} of this goal with the same objective is still running: follow it (or stop it) instead of starting it again",
                same.session_id
            )));
        }
        if let Some(goal) = agent.goals().get(&b.goal_id).await? {
            if normalized(&goal.objective) == want {
                return Err(OpenDanError::InvalidArgument(
                    "a work session takes one bounded piece of the goal, not the goal's whole objective: give it a task it can finish and check".into(),
                ));
            }
        }
    }
    Ok(())
}


/// Create a sub session of `parent_sid`: registered with
/// `origin = {parent_session, report, created_by_call}`, driven by the
/// parent's driver, not advanced here. Idempotent for the same creating
/// call. Refused beyond the parent's `max_sub_sessions` (not finished at the
/// same time) and `max_session_depth`, and when it is not ready
/// ([`check_ready`]).
/// `usecase` is an LLM usecase of the Zone's usecase table with a model
/// (`routing.usecases`, the caller's own view). Where AICC cannot be asked
/// (no BuckyOS runtime, AICC unreachable) it is not checked.
pub async fn check_zone_usecase(usecase: &str) -> Result<()> {
    let Ok(rt) = buckyos_api::get_buckyos_api_runtime() else {
        return Ok(());
    };
    let table: buckyos_api::RoutingUsecasesResponse = match rt.get_aicc_client().await {
        Ok(client) => match client
            .routing_call(
                buckyos_api::routing_methods::ROUTING_USECASES,
                &buckyos_api::RoutingUsecasesRequest::default(),
            )
            .await
        {
            Ok(table) => table,
            Err(e) => {
                log::warn!("opendan.work_model.unchecked {usecase}: routing.usecases: {e}");
                return Ok(());
            }
        },
        Err(e) => {
            log::warn!("opendan.work_model.unchecked {usecase}: no AICC client: {e}");
            return Ok(());
        }
    };
    let row = table.rows.iter().find(|r| r.usecase == usecase && !r.removed);
    match row {
        None => Err(OpenDanError::InvalidArgument(format!(
            "--model {usecase}: the Zone has no such usecase (`buckyos ai routing` lists them)"
        ))),
        Some(r) if r.api_type != "llm" => Err(OpenDanError::InvalidArgument(format!(
            "--model {usecase}: an `{}` usecase, not an LLM one",
            r.api_type
        ))),
        Some(r) if r.coverage == buckyos_api::UsecaseCoverage::Uncovered => Err(OpenDanError::InvalidArgument(format!(
            "--model {usecase}: the Zone has no model for it ({}); the owner chooses one on the AI Center usecase page — or choose another usecase",
            r.coverage_reason.as_deref().unwrap_or("uncovered")
        ))),
        Some(_) => Ok(()),
    }
}

pub async fn create_sub_session(
    agent: &dyn AgentStateClient,
    who: &str,
    parent_sid: &str,
    sub: SubSessionSpec,
    channels: &dyn InputChannelFactory,
) -> Result<SessionDir> {
    let parent = agent
        .sessions()
        .lookup(parent_sid)
        .await?
        .ok_or_else(|| OpenDanError::NotFound(format!("parent session {parent_sid}")))?;
    let parent_dir = SessionDir::open(&parent.location)?;
    let pcfg = parent_dir.config()?;
    let key = sub_session_key(parent_sid, &sub)
        .unwrap_or_else(|| format!("sub:{}", uuid::Uuid::new_v4().simple()));
    let class = sub.class.clone().unwrap_or_else(|| "work".to_string());
    let template = crate::template::SessionTemplate::load(&class, agent.agent_root())?;
    if template.kind == SessionKind::Goal {
        return Err(OpenDanError::InvalidArgument(
            "a goal session is never a sub session: create a goal (`agent-session goal create`)".into(),
        ));
    }
    let identity_key = ids::session_identity_key(template.kind, agent.agent_did(), who, Some(&key), None)?;
    let sid = agent.sessions().reserve_id(template.kind, &identity_key, parent_dir.path().parent()).await?;
    // The same call again: the session it created, never a second one.
    if let Some(existing) = agent.sessions().lookup(&sid).await? {
        return SessionDir::open(&existing.location);
    }
    let policy = &pcfg.session.policy;
    // A Goal's Work counts for the Goal, whichever epoch created it.
    let goal_origin = match &pcfg.session.goal {
        Some(binding) => Some(crate::goal::work_admission(agent, &pcfg, &parent_dir, binding).await?),
        None => None,
    };
    let unfinished: Vec<RegistryEntry> = match &goal_origin {
        Some(g) => agent
            .sessions()
            .query(&RegistryQuery {
                goal_id: Some(g.goal_id.clone()),
                ..Default::default()
            })
            .await?
            .into_iter()
            .filter(|e| e.kind != SessionKind::Goal && e.status.run_state != RunState::Finished)
            .collect(),
        None => agent
            .sessions()
            .children_of(&[parent_sid.to_string()])
            .await?
            .into_iter()
            .filter(|e| e.status.run_state != RunState::Finished)
            .collect(),
    };
    check_ready(agent, &pcfg, &sub.objective, &unfinished).await?;
    let siblings = unfinished.len();
    if siblings >= policy.max_sub_sessions as usize {
        return Err(OpenDanError::InvalidArgument(format!(
            "session {parent_sid} already has {siblings} unfinished sub sessions (max_sub_sessions = {}); wait for one or stop it",
            policy.max_sub_sessions
        )));
    }
    let depth = session_depth(agent, &parent).await? + 1;
    if depth > policy.max_session_depth as usize {
        return Err(OpenDanError::InvalidArgument(format!(
            "sub sessions are nested {} deep (max_session_depth = {}); do the work in this session",
            depth - 1,
            policy.max_session_depth
        )));
    }
    let mut spec = template.spec(sub.objective.clone());
    spec.title = sub.title.clone();
    spec.idempotency_key = Some(key);
    spec.driver = Some(parent.driver.principal.clone());
    spec.via = format!("session:{parent_sid}");
    spec.origin = Some(Origin {
        parent_session: Some(parent_sid.to_string()),
        intent_ref: None,
        reason_messages: Vec::new(),
        report: Some(sub.report),
        created_by_call: sub.call.as_ref().map(|(run, call)| format!("{run}/{call}")),
        parent_task: parent_dir
            .state()
            .ok()
            .and_then(|s| s.open_turn_task().map(|t| t.task_id.clone()))
            .or_else(|| {
                pcfg.session
                    .origin
                    .as_ref()
                    .and_then(|o| o.parent_task.clone())
            }),
        goal: goal_origin,
    });
    spec.timezone = pcfg.session.timezone.clone();
    spec.prompt.llm_context = pcfg.prompt.llm_context.clone();
    spec.runtime = pcfg.runtime.clone();
    // The session-runtime: an explicit choice, else the parent's frozen
    // runtime is inherited — never the agent's current default, never the
    // workspace's runtime.
    spec.runtime.requirement.runtime_id = sub
        .runtime_id
        .as_deref()
        .filter(|id| *id != "inherit")
        .map(str::to_string);
    spec.runtime.frozen = match &pcfg.runtime.frozen {
        Some(f) if spec.runtime.requirement.runtime_id.is_none() => Some(FrozenRuntime {
            selected_by: RuntimeSelection::Inherited,
            ..f.clone()
        }),
        _ => None,
    };
    spec.policy.max_session_depth = policy.max_session_depth;
    if let Some(b) = sub.behavior.clone() {
        spec.prompt.behavior = Some(b);
    } else if pcfg.session.kind == SessionKind::Goal && sub.class.is_none() && spec.prompt.behavior.is_some() {
        // A Goal plans across its Activations: its Work is one bounded task
        // (TODO B4), not the class default (a plan with Todos), unless it
        // asks for a class.
        spec.prompt.behavior = Some(crate::todos::WORK_BEHAVIOR.to_string());
    }
    let objective_chars = sub.objective.chars().count();
    if objective_chars > OBJECTIVE_NOTE_CHARS {
        // Not refused (prompt review TODO Q3): noted for the prompts' review.
        log::warn!(
            "opendan.sub_session.long_objective parent={parent_sid} chars={objective_chars}: the objective is one or two sentences of the result, the details go into --msg"
        );
    }
    spec.model = agent_tool::todo_tools::work_model_arg(sub.model.clone())
        .map_err(|e| OpenDanError::InvalidArgument(e.to_string()))?;
    if let Some(model) = &spec.model {
        if let Some(b) = spec.prompt.behavior.as_deref() {
            let plan_model = agent_tool::todo_tools::NOT_A_WORK_MODEL[0];
            if let Some(cfg) = agent.behaviors().get(b).await? {
                if cfg.model.preferred.as_deref() == Some(plan_model) {
                    return Err(OpenDanError::InvalidArgument(format!(
                        "--model {model}: `{b}` is a plan, it runs on {plan_model} and chooses the model of each of its Todos; leave --model out, or create one bounded task with --behavior work_simple"
                    )));
                }
            }
        }
        check_zone_usecase(model).await?;
    }
    spec.require_cmd_skills = sub.cmd_skills.is_some();
    spec.prompt.cmd_skills = match &sub.cmd_skills {
        Some(names) => {
            crate::state::check_cmd_skill_names(names)?;
            names.clone()
        }
        // A Work hands its manuals on to the work it splits off; a UI's or
        // a Goal's own manuals are never a Work's.
        None if pcfg.session.kind == SessionKind::Work => {
            let chosen: Vec<String> = match &pcfg.prompt.frozen {
                Some(f) => f.cmd_skills.iter().map(|c| c.name.clone()).collect(),
                None => pcfg.prompt.cmd_skills.clone(),
            };
            let installed: Vec<String> = agent
                .behaviors()
                .skills(Some(SkillKind::Work))
                .await?
                .into_iter()
                .filter(|m| m.enabled && m.scope.work())
                .map(|m| m.name)
                .collect();
            chosen.into_iter().filter(|n| installed.contains(n)).collect()
        }
        None => spec.prompt.cmd_skills.clone(),
    };
    spec.freeze = spec.prompt.behavior.is_some()
        || pcfg.prompt.frozen.is_some()
        || !spec.prompt.cmd_skills.is_empty();
    // The workspace: inherited, none, or another registered workspace the
    // agent may use (its own exclusive lease and access checks apply at
    // creation); the parent's binding never changes. The grant is inherited,
    // not the parent's own narrowing (a plan reads the workspace its Todos'
    // work sessions write).
    spec.workspace = match &sub.workspace {
        SubWorkspace::Inherit => pcfg.workspace.clone(),
        SubWorkspace::None => None,
        SubWorkspace::Id(id) => Some(WorkspaceRef {
            workspace_id: id.clone(),
            access: pcfg
                .workspace
                .as_ref()
                .filter(|w| w.workspace_id == *id)
                .map(|w| w.access)
                .unwrap_or_default(),
        }),
    };
    if let Some(runtime) = spec
        .prompt
        .llm_context
        .get_mut("runtime")
        .and_then(Value::as_object_mut)
    {
        runtime.remove("workdir");
    }
    if sub.interactive {
        spec.input_channel = Some(InputChannel::Queue);
        spec.policy.wait_user_msg = WaitPolicy::Allowed;
    }
    if sub.queued || sub.reads_messages {
        spec.input_channel = Some(InputChannel::Queue);
    }
    spec.policy.reads_messages = sub.reads_messages;
    spec.policy.memory = policy.memory;
    // First inputs: messages of the agent itself.
    let me = parse_did(agent.agent_did())?;
    let mut texts = sub.msgs.clone();
    if sub.context_recent > 0 {
        let excerpt = dialogue_excerpt(&parent_dir, sub.context_recent)?;
        if !excerpt.is_empty() {
            texts.push(format!(
                "Excerpt of the parent session's recent dialogue (for reference only):\n{excerpt}"
            ));
        }
    }
    let mut first = Vec::new();
    for (i, t) in texts.iter().enumerate() {
        let mut msg = text_msg(&me, &me, t.clone());
        if i == 0 {
            for (id, name) in &sub.attachments {
                let obj_id = ndn_lib::ObjId::new(id).map_err(|e| {
                    OpenDanError::InvalidArgument(format!("attachment `{id}` is not an ObjId: {e}"))
                })?;
                msg = attach(msg, obj_id, name.clone());
            }
        }
        first.push(PostedInput::msg(who, msg, MsgDelivery::default())?);
    }
    // What it starts with is there before anyone can say more: never behind
    // a message of its queue.
    let queued = spec.input_channel == Some(InputChannel::Queue) && !sub.reads_messages;
    if !queued {
        spec.prompt.initial_inputs = first.clone();
    }
    let parent_of_dirs = parent_dir
        .path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| parent_dir.path().to_path_buf());
    let sd = create_session(&parent_of_dirs, spec, agent, who, channels).await?;
    if queued {
        for input in &first {
            agent.sessions().post_input(sd.sid(), input).await?;
        }
    }
    Ok(sd)
}
