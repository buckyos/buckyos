//! The Agent State service: a layer of authentication and forwarding around
//! the process's [`AgentStateClient`] (the truth stays the AgentRoot files),
//! plus what the WebUI needs to observe a session and the Loader itself.
//!
//! Besides the Agent State facade (`libopendan::state::krpc`) it serves:
//!
//! - `session.read {sid, report?, worklog?}`: registry entry, state, worklog
//!   tail, report, configuration summary, runs, hosting state. Read-only;
//!   there is no write interface to a session directory.
//! - `session.stop {sid, reason?, scope?}`, `session.pause` / `session.resume
//!   {sid, reason?}`, `session.decide {sid, decision, note?}`, `session.post
//!   {sid, text}`: the operations of the WebUI; each is a record posted to
//!   the session's input bus, nothing else. What a stop of the session means
//!   follows its kind: a Work ends, a Goal Session's Goal goes dormant, a
//!   conversation refuses (it is archived with `ui.rotate {sid}`).
//! - `session.work_tree {sid, unfinished_only?}`, `ui.conversation {peer_did,
//!   session_id?}`: what a conversation's side panel shows.
//! - `loader.status`: hosting state, modules, recent errors.
//! - `agent.profile`, `agent.profile_set`, `agent.msg_tunnel`,
//!   `agent.msg_tunnel_set`, `agent.msg_tunnel_remove`, `usage.models`,
//!   `ui.bindings`: the home page ([`crate::home`]). The message channel is
//!   the owner's: no Agent binds or unbinds one.
//! - `goals.*` of the facade, plus `goals.activate` / `goals.post` (a run
//!   opportunity / a message for a Goal); a Goal changed here is reconciled
//!   by the host right away.
//! - `browser.*`, the screen and the upload entry of the agent's browser
//!   ([`crate::browser`]).
//! - `sync.*`, the agent's sync tasks ([`libopendan::sync`]): the owner and
//!   the owner's Agent; the AI Workspace service runs and reads them
//!   (`sync.run`, `sync.get`); only the owner, signed in as themselves,
//!   enters a credential (`sync.set_secret`).
//! - `macro.*`, macros on the owner's devices ([`libopendan::macros`]): the
//!   AI Workspace service asks what a device offers (`macro.targets`) and
//!   names a run to claim (`macro.start`); no Agent starts one.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use buckyos_api::terminal_diagnostic::{DiagnosticTask, CLAIM, DISPATCH};
use buckyos_api::{
    load_agent_permission_mode, validate_verify_hub_token_claims, AgentId, AgentPermissionMode,
    AppInstanceId, AuthTarget, TokenPrincipalKind, TokenUse, AIWORKSPACE_SERVICE_NAME,
    CONTROL_PANEL_SERVICE_NAME,
};
use buckyos_http_server::{serve_http_by_rpc_handler, HttpServer, ServerError, ServerResult, StreamInfo};
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use kRPC::{RPCErrors, RPCHandler, RPCRequest, RPCResponse, RPCResult};
use libopendan::host::Supervisor;
use libopendan::protocol::*;
use libopendan::state::krpc::{error_to_wire, is_write, serve_call};
use libopendan::session_context::{is_session_method, is_session_token, SessionService};
use libopendan::state::{AgentStateClient, GoalCaller};
use libopendan::{OpenDanError, SessionDir};
use serde::Serialize;
use serde_json::{json, Value};

use crate::browser::BrowserModule;
use crate::home::{Home, SkillCaller};
use crate::skill_packages::{ActingAgent, PikgRef};
use crate::ui::UiModule;

pub const SERVICE_PATH: &str = "/kapi/opendan";
/// `who` of the AI Workspace service's own session.
pub const AIWORKSPACE_CALLER: &str = "service:aiworkspace";
pub const WEB_API_PATH: &str = "/api/opendan";

/// Who may call the service.
#[derive(Debug, Clone)]
pub enum Access {
    /// Development host outside a zone: every caller is `who`.
    Open { who: String },
    /// Callers present a BuckyOS session token issued by verify-hub; the
    /// agent's owner (through any app) and the zone's root are admitted.
    /// `trust_loopback` (local debugging only): a caller on the loopback
    /// interface without a token is the owner. A gateway on this host
    /// forwards from loopback too.
    Zone {
        owner: String,
        app_id: String,
        trust_loopback: bool,
        /// Host name of the zone: where the desktop (MessageHub) is served.
        zone_host: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleStatus {
    pub name: String,
    pub enabled: bool,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoaderError {
    pub at_ms: u64,
    pub source: String,
    pub message: String,
}

/// What the Loader shows about itself (memory only).
pub struct LoaderInfo {
    pub agent_did: String,
    pub agent_id: String,
    pub who: String,
    pub agent_root: String,
    pub started_at_ms: u64,
    pub modules: Mutex<Vec<ModuleStatus>>,
    pub errors: Mutex<Vec<LoaderError>>,
}

impl LoaderInfo {
    pub fn error(&self, source: &str, message: impl Into<String>) {
        let mut errors = self.errors.lock().expect("errors");
        errors.push(LoaderError {
            at_ms: libopendan::now_ms(),
            source: source.to_string(),
            message: message.into(),
        });
        let extra = errors.len().saturating_sub(50);
        errors.drain(..extra);
    }
}

pub struct StateService {
    pub agent: Arc<dyn AgentStateClient>,
    pub supervisor: Arc<Supervisor>,
    pub info: Arc<LoaderInfo>,
    pub ui: Option<Arc<UiModule>>,
    /// The agent's browser (`browser.*`, the screen, uploads).
    pub browser: Arc<BrowserModule>,
    /// The agent's sync tasks (`sync.*`). `None`: this host runs none.
    pub sync: Option<Arc<libopendan::sync::SyncHost>>,
    /// Runs the macros the owner opened on the owner's devices (`macro.*`). `None`: this host runs none.
    pub macros: Option<Arc<libopendan::macros::MacroHost>>,
    pub access: Access,
    pub home: Home,
    /// Session processes on other runtimes: their session tokens and
    /// methods (`libopendan::session_context`).
    pub sessions: Option<Arc<SessionService>>,
    /// The Agent's DID Object Provider (`/kapi/<agent_id>/obj`).
    pub objects: std::sync::OnceLock<buckyos_http_server::DIDObjectHttpServer<buckyos_api::KrpcObjectProvider>>,
    /// What the service needs to start a work of its own (`skills.import`). `None`: this host starts none.
    pub work: Option<WorkStarter>,
}

/// Where and as whom the service creates a work session.
pub struct WorkStarter {
    pub sessions_dir: std::path::PathBuf,
    pub channels: Arc<dyn libopendan::channel::InputChannelFactory>,
    /// Base `.llm_context` of the sessions the Loader creates.
    pub llm_context: Value,
    /// The Loader's own principal: the driver of the sessions it creates.
    pub driver: String,
}

/// A caller [`Access::verify`] admitted: `who` as the service names it (`did:bns:<user>`, `app:<app>@<user>`, a
/// zone service), and the owner's Agent behind an App identity when an Agent calls.
pub(crate) struct Caller {
    pub who: String,
    pub agent: Option<CallingAgent>,
}

/// An Agent of the owner calling with its runtime's own App identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CallingAgent {
    /// The Agent's DID (the runtime's AppId is its AgentId), else the runtime's AppInstanceId.
    pub did: String,
    /// `None`: its permission record cannot be found (only this Agent's own App identity counts as an Agent then).
    pub mode: Option<AgentPermissionMode>,
}

impl CallingAgent {
    fn of(instance: &AppInstanceId, mode: Option<AgentPermissionMode>) -> Self {
        let did = AgentId::parse(instance.app_id().as_str())
            .map(|id| id.agent_did().to_string())
            .unwrap_or_else(|_| instance.to_string());
        Self { did, mode }
    }
}

fn param<T: serde::de::DeserializeOwned>(params: &Value, name: &str) -> Result<T, OpenDanError> {
    serde_json::from_value(params.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| OpenDanError::InvalidArgument(format!("param `{name}`: {e}")))
}

impl Access {
    /// Who calls `method` with `token` from `ip_from`, if they may: the
    /// agent's owner (through any app) or the zone's root; an Agent's App
    /// identity only what [`authorize_agent_method`] lets it; the AI
    /// Workspace service only [`zone_service`]'s methods. kRPC calls, the
    /// screen's handshake and uploads all pass here (the latter two as the
    /// owner-only methods `browser.screen` / `browser.upload`).
    pub(crate) async fn caller(&self, token: Option<&str>, method: &str, ip_from: IpAddr) -> Result<String, RPCErrors> {
        self.verify(token, method, ip_from).await.map(|c| c.who)
    }

    /// [`Self::caller`], with the owner's Agent behind an App identity.
    pub(crate) async fn verify(&self, token: Option<&str>, method: &str, ip_from: IpAddr) -> Result<Caller, RPCErrors> {
        let person = |who: String| Caller { who, agent: None };
        match self {
            Access::Open { who } => Ok(person(who.clone())),
            Access::Zone {
                owner,
                app_id,
                trust_loopback,
                ..
            } => {
                if *trust_loopback && token.is_none() && ip_from.is_loopback() && method != "ui.message_status" {
                    return Ok(person(format!("did:bns:{owner}")));
                }
                let token = token.ok_or_else(|| {
                    RPCErrors::NoPermission("a session token is required".to_string())
                })?;
                let runtime = buckyos_api::get_buckyos_api_runtime()?;
                let token = runtime.verify_trusted_session_token(token).await?;
                let claims = validate_verify_hub_token_claims(&token, TokenUse::Session)?;
                if method == "ui.message_status" {
                    require_owner_desktop(&token, &claims, owner)?;
                }
                if let Some(admitted) = zone_service(claims.principal_kind, &claims.target, method) {
                    return admitted.map(person);
                }
                let user = token
                    .sub
                    .clone()
                    .ok_or_else(|| RPCErrors::InvalidToken("missing session subject".to_string()))?;
                if &user != owner && user != "root" {
                    return Err(RPCErrors::NoPermission(format!(
                        "{user} is not the owner of this agent"
                    )));
                }
                person_only(claims.principal_kind, &user, owner, method)?;
                let mut agent = None;
                if claims.principal_kind == TokenPrincipalKind::App {
                    let AuthTarget::App { app_instance_id } = &claims.target else {
                        return Err(RPCErrors::InvalidToken(
                            "an app principal requires an app target".to_string(),
                        ));
                    };
                    let client = runtime.get_system_config_client().await?;
                    let mode = load_agent_permission_mode(client.as_ref(), app_instance_id).await?;
                    authorize_agent_method(mode, app_instance_id, app_id, owner, method)?;
                    if mode.is_some() || app_instance_id.app_id().as_str() == app_id {
                        agent = Some(CallingAgent::of(app_instance_id, mode));
                    }
                }
                let who = match token.appid.as_deref().filter(|a| !a.is_empty()) {
                    Some(app) => format!("app:{app}@{user}"),
                    None => format!("did:bns:{user}"),
                };
                Ok(Caller { who, agent })
            }
        }
    }
}

impl Access {
    /// Whether the Zone user `user` is an administrator: installing a skill package is an administrator's, or their
    /// Agent's. Asked of the Control Panel (`user.list`, which it answers with its own identity): the runtime of a
    /// read-only Agent may call it, and may not read `users/<user>/settings` itself. The Zone's root is one. Outside a
    /// Zone there is nobody else.
    pub(crate) async fn is_admin(&self, user: &str) -> Result<bool, OpenDanError> {
        let Access::Zone { .. } = self else {
            return Ok(true);
        };
        if user == "root" {
            return Ok(true);
        }
        let unknown = |e: String| OpenDanError::Other(format!("cannot tell whether {user} is a Zone administrator: {e}"));
        let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| unknown(e.to_string()))?;
        let client = runtime.get_zone_service_krpc_client(CONTROL_PANEL_SERVICE_NAME).await.map_err(|e| unknown(e.to_string()))?;
        let listed = client.call("user.list", json!({})).await.map_err(|e| unknown(e.to_string()))?;
        Ok(listed_admin(&listed, user))
    }
}

/// Whether `user` is an active Zone administrator in an answer of the Control Panel's `user.list`.
fn listed_admin(listed: &Value, user: &str) -> bool {
    listed["users"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| serde_json::from_value::<buckyos_api::UserInfo>(u.clone()).ok())
        .any(|u| {
            u.user_id == user
                && matches!(u.state, buckyos_api::UserState::Active)
                && u.user_type.can_login()
                && u.user_type.is_privileged()
        })
}

/// The Zone user of a caller as [`Access::caller`] names it (`did:bns:<user>`, `app:<app>@<user>`).
pub(crate) fn user_of(who: &str) -> Option<&str> {
    who.strip_prefix("did:bns:").or_else(|| who.strip_prefix("app:").and_then(|rest| rest.rsplit_once('@')).map(|(_, user)| user))
}

impl StateService {
    pub(crate) async fn caller(&self, token: Option<&str>, method: &str, ip_from: IpAddr) -> Result<String, RPCErrors> {
        self.access.caller(token, method, ip_from).await
    }

    /// Who installs or removes skills, with whether the user behind the call is a Zone administrator when that
    /// matters: a skill PIKG is read for an administrator only, and an Agent acts only for an administrator (rule A).
    async fn skill_caller<'a>(&self, caller: &'a Caller, method: &str, params: &Value) -> Result<SkillCaller<'a>, OpenDanError> {
        let user = user_of(&caller.who);
        let agent = caller.agent.as_ref().map(|a| ActingAgent { did: a.did.clone(), read_only: a.mode != Some(AgentPermissionMode::ReadWrite) });
        let package = method != "skills.remove" && PikgRef::of(params)?.is_some();
        let admin = match user {
            Some(user) if package || agent.as_ref().is_some_and(|a| !a.read_only) => self.access.is_admin(user).await?,
            _ => false,
        };
        Ok(SkillCaller { who: &caller.who, user, admin, agent })
    }

    async fn read_session(&self, params: &Value) -> Result<Value, OpenDanError> {
        let sid: String = param(params, "sid")?;
        let report = param::<Option<bool>>(params, "report")?.unwrap_or(true);
        let worklog = param::<Option<usize>>(params, "worklog")?.unwrap_or(40).min(500);
        let view = libopendan::read_session(self.agent.as_ref(), &sid, false, report, worklog).await?;
        let mut out = serde_json::to_value(&view)
            .map_err(|e| OpenDanError::Other(format!("encode session: {e}")))?;
        if let Ok(sd) = SessionDir::open(&view.entry.location) {
            if let Ok(cfg) = sd.config() {
                out["config"] = json!({
                    "session": cfg.session,
                    "runtime": cfg.runtime,
                    "workspace": cfg.workspace,
                    "workspace_binding": cfg.workspace_binding,
                    "subscriptions": cfg.subscriptions,
                    "route_group": cfg.route_group,
                    "channels": cfg.channels,
                    "behavior": cfg.prompt.behavior,
                    "frozen": cfg.prompt.frozen.as_ref().map(|f| json!({
                        "catalog_rev": f.catalog_rev,
                        "frozen_at_ms": f.frozen_at_ms,
                        "frozen_by": f.frozen_by,
                        "behaviors": f.behaviors.keys().collect::<Vec<_>>(),
                    })),
                });
            }
            out["route_group"] = json!(libopendan::api::route_group_of(self.agent.as_ref(), &sid).await.ok().flatten());
            out["binding"] = json!(sd.binding_opt().ok().flatten());
            out["statistics"] = json!(sd.statistics().ok());
            out["runs"] = json!(sd.runs().list().unwrap_or_default());
            out["lease_holder"] = json!(sd.holder());
        }
        out["children"] = json!(self
            .agent
            .sessions()
            .children_of(&[sid.clone()])
            .await?
            .into_iter()
            .map(|e| e.session_id)
            .collect::<Vec<_>>());
        out["hosted"] = json!(self
            .supervisor
            .status()
            .into_iter()
            .find(|h| h.session_id == sid));
        Ok(out)
    }

    async fn work_cards(&self, params: &Value) -> Result<Value, OpenDanError> {
        let sid: String = param(params, "sid")?;
        let task_id: String = param(params, "task_id")?;
        let cards = libopendan::work_card::work_cards(self.agent.as_ref(), &sid, &task_id).await?;
        serde_json::to_value(&cards).map_err(|e| OpenDanError::Other(format!("encode work cards: {e}")))
    }

    /// One Turn's records (`turn`), or the whole session in commit order.
    async fn read_worklog(&self, params: &Value) -> Result<Value, OpenDanError> {
        let sid: String = param(params, "sid")?;
        let turn: Option<u64> = param(params, "turn")?;
        if turn == Some(0) {
            return Err(OpenDanError::InvalidArgument("turn must be positive".into()));
        }
        let entry = self.agent.sessions().lookup(&sid).await?
            .ok_or_else(|| OpenDanError::NotFound(format!("session {sid}")))?;
        let sd = SessionDir::open(&entry.location)?;
        let state = sd.state()?;
        let page = sd.worklog().page(
            state.worklog.committed_bytes,
            turn,
            param(params, "before")?,
            param(params, "after")?,
            param::<Option<usize>>(params, "limit")?.unwrap_or(50),
        )?;
        let complete = match turn {
            Some(turn) => state.turn_seq >= turn && state.open_turn.as_ref().is_none_or(|open| open.index != turn),
            None => state.is_finished() && page.next_after == state.worklog.committed_bytes,
        };
        let children = self.agent.sessions().children_of(&[sid.clone()]).await?;
        let links: Vec<Value> = children.iter().filter_map(|child| {
            let origin = child.origin.as_ref()?;
            Some(json!({
                "created_by_call": origin.created_by_call.as_ref()?,
                "session_id": child.session_id,
                "name": child.objective,
            }))
        }).collect();
        Ok(json!({
            "agent_did": self.agent.agent_did(),
            "session_id": sid,
            "turn": turn,
            "entries": page.entries,
            "next_before": page.next_before,
            "next_after": page.next_after,
            "committed": state.worklog.committed_bytes,
            "complete": complete,
            "task_id": turn.and_then(|turn| state.turn_tasks.iter().find(|t| t.turn == turn)).map(|t| &t.task_id),
            "children": links,
        }))
    }

    async fn post_control(
        &self,
        who: &str,
        sid: &str,
        command: ControlCommand,
    ) -> Result<Value, OpenDanError> {
        let key = format!("ctl:{}", libopendan::ids::new_runner_id());
        let index = self
            .agent
            .sessions()
            .post_input(sid, &PostedInput::control(who, key, command))
            .await?;
        self.host(sid, "control").await;
        Ok(json!({ "index": index }))
    }

    /// `skills.import`: start the work that turns the owner's text into a draft. It installs nothing; the draft waits
    /// on the Skills page.
    async fn import_skills(&self, who: &str, params: &Value) -> Result<Value, OpenDanError> {
        let starter = self
            .work
            .as_ref()
            .ok_or_else(|| OpenDanError::InvalidArgument("this host starts no work sessions: skills.import needs the Agent Loader".into()))?;
        let import = self.home.skills_import_inbox(self.agent.as_ref(), params)?;
        let template = libopendan::SessionTemplate::load("work", self.agent.agent_root())?;
        let mut spec = template.spec("Turn a text the owner handed in into skill drafts: one draft directory under skills_drafts/ with a draft.json, verified against the runtime it is for. Nothing is installed; the owner installs the draft.");
        spec.title = Some(match &import.name {
            Some(name) => format!("Import skill {name}"),
            None => "Import skill".to_string(),
        });
        spec.prompt.behavior = Some("skill_import".to_string());
        spec.prompt.cmd_skills = vec!["skill_authoring".to_string()];
        spec.require_cmd_skills = true;
        spec.prompt.llm_context = starter.llm_context.clone();
        spec.driver = Some(starter.driver.clone());
        spec.via = "opendan".to_string();
        spec.owner = Some(who.to_string());
        spec.workspace = None;
        spec.freeze = true;
        spec.prompt.initial_inputs = vec![PostedInput::text(who, self.agent.agent_did(), import.message())?];
        let sd = libopendan::create_session(&starter.sessions_dir, spec, self.agent.as_ref(), &starter.driver, starter.channels.as_ref()).await?;
        let sid = sd.sid().to_string();
        self.host(&sid, "skills.import").await;
        log::info!("skills: import {} started by {who} as session {sid}", import.inbox);
        Ok(json!({ "session_id": sid, "inbox": import.inbox }))
    }

    /// New input reached a session of this agent: make sure it is advanced
    /// (a session someone else drives is theirs to advance).
    async fn host(&self, sid: &str, reason: &str) {
        match self.supervisor.ensure_task(sid, reason).await {
            Ok(()) | Err(OpenDanError::NotDriver { .. }) => {}
            Err(e) => log::warn!("service: session {sid} not hosted: {e}"),
        }
    }

    async fn call(&self, caller: &Caller, method: &str, params: &Value) -> Result<Value, OpenDanError> {
        let who = caller.who.as_str();
        if method == "goals.delete" {
            let id: String = param(params, "goal_id")?;
            let caller = GoalCaller { principal: who.to_string(), session: param(params, "session")? };
            let deleted = self.supervisor.goal_delete(&id, &caller).await?;
            return serde_json::to_value(deleted).map_err(|e| OpenDanError::Other(format!("encode: {e}")));
        }
        if let Some(result) = serve_call(self.agent.as_ref(), who, method, params).await {
            if method == "sessions.post_input" && result.is_ok() {
                if let Ok(sid) = param::<String>(params, "sid") {
                    self.host(&sid, "input").await;
                }
            }
            if method.starts_with("goals.") && is_write(method) {
                // The host acts on the change now (its session, its epoch).
                let id = param::<String>(params, "goal_id")
                    .ok()
                    .or_else(|| result.as_ref().ok().and_then(|g| g["goal_id"].as_str().map(str::to_string)));
                if let Some(id) = id {
                    if let Err(e) = self.supervisor.goal_changed(&id).await {
                        log::warn!("service: goal {id} not reconciled yet: {e}");
                    }
                }
            }
            return result;
        }
        match method {
            "session.read" => self.read_session(params).await,
            "session.worklog" => self.read_worklog(params).await,
            "session.work_cards" => self.work_cards(params).await,
            "session.work_tree" => {
                let sid: String = param(params, "sid")?;
                let unfinished_only = param::<Option<bool>>(params, "unfinished_only")?.unwrap_or(false);
                let tree = libopendan::work_card::work_tree(self.agent.as_ref(), &sid, unfinished_only).await?;
                serde_json::to_value(&tree).map_err(|e| OpenDanError::Other(format!("encode work tree: {e}")))
            }
            "session.stop" => {
                let sid: String = param(params, "sid")?;
                let reason = param::<Option<String>>(params, "reason")?;
                let scope = param::<Option<StopScope>>(params, "scope")?.unwrap_or_default();
                let entry = self.agent.sessions().lookup(&sid).await?
                    .ok_or_else(|| OpenDanError::NotFound(format!("session {sid}")))?;
                match (scope, entry.kind) {
                    (StopScope::Session, SessionKind::Ui) => return Err(OpenDanError::InvalidArgument(format!(
                        "session {sid} is a conversation: it is not stopped. Stop the message in progress (scope: turn), or start a new conversation (ui.rotate) to drop its context"
                    ))),
                    (StopScope::Archive, _) => return Err(OpenDanError::InvalidArgument(
                        "a conversation is archived with ui.rotate".to_string(),
                    )),
                    (StopScope::Turn, _) if !entry.status.turn_open => return Err(OpenDanError::InvalidArgument(format!(
                        "session {sid} has no Turn in progress"
                    ))),
                    _ => {}
                }
                let stopped = self.post_control(who, &sid, ControlCommand::Stop { reason, scope }).await?;
                // Its command is killed without releasing: the browser it held is free now.
                self.browser.end_session(&sid);
                Ok(stopped)
            }
            "session.route_group" => {
                let sid: String = param(params, "sid")?;
                let route_group = param::<Option<String>>(params, "route_group")?
                    .map(|g| g.trim().to_string())
                    .filter(|g| !g.is_empty());
                self.agent.sessions().lookup(&sid).await?
                    .ok_or_else(|| OpenDanError::NotFound(format!("session {sid}")))?;
                self.post_control(who, &sid, ControlCommand::RouteGroup { route_group }).await
            }
            "session.pause" | "session.resume" => {
                let sid: String = param(params, "sid")?;
                let reason = param::<Option<String>>(params, "reason")?;
                let command = if method == "session.pause" {
                    ControlCommand::Pause { reason }
                } else {
                    ControlCommand::Resume { reason }
                };
                self.post_control(who, &sid, command).await
            }
            "ui.conversation" => {
                let peer: String = param(params, "peer_did")?;
                let session = param::<Option<String>>(params, "session_id")?;
                crate::ui::conversation(self.agent.as_ref(), &peer, session.as_deref()).await
            }
            "ui.message_status" => {
                let ui = self.ui.as_ref().ok_or_else(|| {
                    OpenDanError::InvalidArgument("this host has no message tunnel".into())
                })?;
                ui.message_status(
                    param(params, "peer_did")?,
                    param(params, "session_id")?,
                    param(params, "msg_id")?,
                ).await
            }
            "ui.rotate" => {
                let sid: String = param(params, "sid")?;
                let ui = self.ui.as_ref().ok_or_else(|| {
                    OpenDanError::InvalidArgument("this host has no message tunnel: there is no conversation to rotate".into())
                })?;
                ui.rotate(&sid, who).await
            }
            "session.decide" => {
                let sid: String = param(params, "sid")?;
                let decision: String = param(params, "decision")?;
                if !matches!(decision.as_str(), "accept" | "discard") {
                    return Err(OpenDanError::InvalidArgument(
                        "decision is accept | discard".to_string(),
                    ));
                }
                let note = param::<Option<String>>(params, "note")?;
                self.post_control(
                    who,
                    &sid,
                    ControlCommand::Decide {
                        decision,
                        by: who.to_string(),
                        note,
                    },
                )
                .await
            }
            "session.post" => {
                let sid: String = param(params, "sid")?;
                let text: String = param(params, "text")?;
                let input = PostedInput::text(who, self.agent.agent_did(), text)?;
                let index = self.agent.sessions().post_input(&sid, &input).await?;
                self.host(&sid, "input").await;
                Ok(json!({ "index": index, "key": input.key }))
            }
            "agent.profile" => self.home.profile(self.agent.as_ref()).await,
            "agent.profile_set" => {
                self.home.set_profile(params).await?;
                self.home.profile(self.agent.as_ref()).await
            }
            "agent.msg_tunnel" => self.home.msg_tunnel(self.agent.as_ref()).await,
            "agent.msg_tunnel_set" => self.home.set_msg_tunnel(self.agent.as_ref(), params).await,
            "agent.msg_tunnel_remove" => self.home.remove_msg_tunnel(self.agent.as_ref(), params).await,
            "usage.models" => self.home.usage_models(self.agent.as_ref()).await,
            "ui.bindings" => self.home.ui_bindings(self.agent.as_ref()).await,
            "home.workspaces" => self.home.workspaces(self.agent.as_ref()).await,
            "home.summary" => self.home.summary(self.agent.as_ref()).await,
            "memory.overview" => self.home.memory_overview(self.agent.as_ref()).await,
            "memory.list" => self.home.memory_list(self.agent.as_ref(), params).await,
            "memory.read" => self.home.memory_read(self.agent.as_ref(), params).await,
            "memory.forget" => self.home.memory_forget(self.agent.as_ref(), params, who).await,
            "deliveries.recent" => self.home.deliveries_recent(self.agent.as_ref(), params).await,
            "skills.status" => self.home.skills_status(self.agent.as_ref()).await,
            "skills.install_plan" | "skills.install" | "skills.remove" => {
                let caller = self.skill_caller(caller, method, params).await?;
                match method {
                    "skills.install" => self.home.skills_install(self.agent.as_ref(), params, &caller).await,
                    "skills.install_plan" => self.home.skills_install_plan(self.agent.as_ref(), params, &caller).await,
                    _ => self.home.skills_remove(self.agent.as_ref(), params, &caller).await,
                }
            }
            "skills.import" => self.import_skills(who, params).await,
            "skills.state" | "skills.ui_get" | "skills.ui_set" | "skills.set_enabled" | "skills.drafts" | "skills.draft_file"
            | "skills.draft_discard" | "skills.self_improve_set" => {
                self.home.skills_call(self.agent.as_ref(), method, params, who).await
            }
            "runtimes.settings" => self.home.runtime_settings(self.agent.as_ref()).await,
            "runtimes.impact" => self.home.runtime_impact(self.agent.as_ref(), params).await,
            "runtimes.settings_set" | "runtimes.remove" => {
                let settings = if method == "runtimes.remove" {
                    self.home.remove_runtime(self.agent.as_ref(), params).await?
                } else {
                    self.home.set_runtime_settings(self.agent.as_ref(), params).await?
                };
                // The projection follows the settings at once (the watcher
                // would catch up later).
                if let Some(root) = crate::home::agent_root_of(self.agent.as_ref()) {
                    crate::loader::project_runtimes(self.agent.as_ref(), &root, &settings, who).await;
                    tokio::spawn(crate::loader::check_runtimes(self.agent.clone()));
                }
                self.home.runtime_settings(self.agent.as_ref()).await
            }
            m if m.starts_with("sync.") => {
                let sync = self.sync.as_ref().ok_or_else(|| {
                    OpenDanError::InvalidArgument("this host runs no sync tasks".into())
                })?;
                let trigger = if who == AIWORKSPACE_CALLER { "aiworkspace" } else { "manual" };
                libopendan::sync::call(sync, m, params, trigger).await
            }
            m if m.starts_with("macro.") => {
                let macros = self.macros.as_ref().ok_or_else(|| {
                    OpenDanError::InvalidArgument("this host runs no macros".into())
                })?;
                libopendan::macros::call(macros, m, params).await
            }
            "goals.settings" => Ok(libopendan::goal::settings_view(self.agent.agent_root())),
            "goals.settings_set" => {
                let root = crate::home::agent_root_of(self.agent.as_ref())
                    .ok_or_else(|| OpenDanError::InvalidArgument("this host has no AgentRoot".into()))?;
                let activation = param::<Option<ActivationBudget>>(params, "activation")?.unwrap_or_default();
                libopendan::goal::set_owner_activation_budget(&root, activation.clone(), who, libopendan::now_ms())?;
                log::info!("goals: activation budget of every goal set to {} by {who}", serde_json::to_string(&activation).unwrap_or_default());
                Ok(libopendan::goal::settings_view(Some(&root)))
            }
            "goals.activate" => {
                let id: String = param(params, "goal_id")?;
                let reason = param::<Option<String>>(params, "reason")?
                    .unwrap_or_else(|| format!("activated by {who}"));
                let request = param::<Option<String>>(params, "request_id")?
                    .unwrap_or_else(libopendan::ids::new_runner_id);
                let index = self.supervisor.goal_activate(&id, &request, &reason).await?;
                Ok(json!({ "index": index, "key": libopendan::goal::activate_key(&id, &request) }))
            }
            "goals.post" => {
                let id: String = param(params, "goal_id")?;
                let text: String = param(params, "text")?;
                let from = match param::<Option<String>>(params, "session")? {
                    Some(s) => format!("session:{s}"),
                    None => who.to_string(),
                };
                let (index, key) = self.supervisor.goal_feedback(&id, &text, &from).await?;
                Ok(json!({ "index": index, "key": key }))
            }
            "loader.status" => {
                let authentication = match buckyos_api::get_buckyos_api_runtime() {
                    Ok(runtime) => Some(runtime.get_authentication_status().await),
                    Err(_) => None,
                };
                Ok(json!({
                "agent_did": self.info.agent_did,
                "agent_id": self.info.agent_id,
                "who": self.info.who,
                "agent_root": self.info.agent_root,
                "started_at_ms": self.info.started_at_ms,
                "now_ms": libopendan::now_ms(),
                "authentication": authentication,
                "modules": *self.info.modules.lock().expect("modules"),
                "hosted": self.supervisor.status(),
                "ui": self.ui.as_ref().map(|u| u.status()),
                "goals": self.supervisor.goals().map(|g| g.status()),
                "errors": *self.info.errors.lock().expect("errors"),
                }))
            }
            other => Err(OpenDanError::InvalidArgument(format!("unknown method `{other}`"))),
        }
    }
}

/// A Zone service's own session (a System or Device principal for a system
/// service): the AI Workspace service runs and reads the sync tasks behind
/// its data sources (`sync.run`, `sync.get`), asks for the devices a macro may
/// use and hands over its runs (`macro.targets`, `macro.start`); nothing else
/// here is open to a Zone service. `None`: not the AI Workspace service.
fn zone_service(kind: TokenPrincipalKind, target: &AuthTarget, method: &str) -> Option<Result<String, RPCErrors>> {
    let AuthTarget::System { service_id } = target else {
        return None;
    };
    if !matches!(kind, TokenPrincipalKind::System | TokenPrincipalKind::Device) || service_id.as_str() != AIWORKSPACE_SERVICE_NAME {
        return None;
    }
    Some(if matches!(method, "sync.run" | "sync.get" | "macro.targets" | "macro.start") {
        Ok(AIWORKSPACE_CALLER.to_string())
    } else {
        Err(RPCErrors::NoPermission(format!(
            "the AI Workspace service calls sync.run, sync.get, macro.targets and macro.start of an Agent, not {method}"
        )))
    })
}

/// Methods only the owner calls signed in as themselves (no App, no Agent,
/// not root): entering a sync task's credentials.
fn person_only(kind: TokenPrincipalKind, user: &str, owner: &str, method: &str) -> Result<(), RPCErrors> {
    if method == "sync.set_secret" && (kind != TokenPrincipalKind::User || user != owner) {
        return Err(RPCErrors::NoPermission(
            "sync.set_secret is the owner's own: only the owner, signed in as themselves, enters a credential (the data source's properties in the AI Workspace)".to_string(),
        ));
    }
    Ok(())
}

fn require_owner_desktop(
    token: &kRPC::RPCSessionToken,
    claims: &buckyos_api::ValidatedTokenClaims,
    owner: &str,
) -> Result<(), RPCErrors> {
    if claims.principal_kind != TokenPrincipalKind::User
        || !matches!(&claims.target, AuthTarget::System { service_id } if service_id.as_str() == CONTROL_PANEL_SERVICE_NAME)
        || token.sub.as_deref() != Some(owner)
        || buckyos_api::token_is_external(token)
        || buckyos_api::token_session_ceiling(token)?.restricted
    {
        return Err(RPCErrors::NoPermission("ui.message_status requires the owner's Desktop session".into()));
    }
    Ok(())
}

fn authorize_agent_method(
    mode: Option<AgentPermissionMode>,
    caller: &AppInstanceId,
    target_app_id: &str,
    target_owner: &str,
    method: &str,
) -> Result<(), RPCErrors> {
    let agent = mode.is_some() || caller.app_id().as_str() == target_app_id;
    // Rule A: a read-write Agent of the owner installs and removes skill packages for the owner, on itself or on
    // another of the owner's Agents (the service then checks the package and its risk level); a read-only Agent never.
    if is_package_method(method) && agent {
        if mode == Some(AgentPermissionMode::ReadWrite) && caller.owner_user_id() == target_owner {
            return Ok(());
        }
        return Err(RPCErrors::NoPermission(format!(
            "[install:session_not_allowed] {method}: only a read-write Agent of the owner installs or removes skill packages; a read-only Agent asks its owner or one of the owner's read-write Agents"
        )));
    }
    // What else changes which skills an Agent has is the owner's: no Agent — this one included, whatever its
    // permission mode — switches skills, sets the UI manuals, imports a text or discards a draft.
    if is_owner_only(method) && agent {
        return Err(RPCErrors::NoPermission(if method.starts_with("memory.") {
            format!("{method} is the owner's: an Agent does not delete what an Agent remembers (the Memory page, as the owner)")
        } else if method.starts_with("browser.") {
            format!("{method} is the owner's: watching an Agent's browser, taking it over and handing it back is what its user does (the Agent Browser app)")
        } else if method.starts_with("sync.") {
            format!("{method} is the owner's: an Agent never handles the credentials of a sync task (the owner enters them in the data source's properties)")
        } else if method == "goals.delete" {
            format!("{method} is the owner's: an Agent archives a Goal, the owner deletes it (the Agent's home page)")
        } else if method == "goals.settings_set" {
            format!("{method} is the owner's: how many tokens the Agent's goals may spend is the owner's to give")
        } else if method == "macro.start" {
            format!("{method} is the AI Workspace service's: an Agent asks for a run of a macro in the workspace (`buckyos aiws macro-run`)")
        } else if method.starts_with("agent.msg_tunnel") {
            format!("{method} is the owner's: an Agent does not bind or unbind its message channel (Edit profile on the Agent's home page)")
        } else {
            format!("{method} is the owner's: an Agent does not change which skills an Agent has (the Skills page, or `buckyos skill` as the owner)")
        }));
    }
    // What another Agent may do on this one, reading included, stops at what is this Agent's own.
    if is_own_only(method) && mode.is_some() && caller.app_id().as_str() != target_app_id {
        return Err(RPCErrors::NoPermission(format!(
            "{method} is the owner's and this Agent's own: what the owner did in an Agent's browser (the pages looked at, the sites signed in to) is not another Agent's"
        )));
    }
    if mode != Some(AgentPermissionMode::ReadOnly) || is_read(method) {
        return Ok(());
    }
    if caller.app_id().as_str() == target_app_id
        && caller.owner_user_id() == target_owner
        && method != "agent.profile_set"
        && (is_write(method) || is_operation(method))
    {
        return Ok(());
    }
    Err(RPCErrors::NoPermission(format!(
        "read-only Agent cannot call {method} on this Agent"
    )))
}

/// Installing and removing skills: the owner's, and for a skill package also a read-write Agent's of the owner (rule
/// A; the Agent service decides by the package).
fn is_package_method(method: &str) -> bool {
    matches!(method, "skills.install" | "skills.remove")
}

/// Methods only the owner calls (never an Agent's own App identity): which skills the Agent has (but a skill package,
/// [`is_package_method`]), deleting what the Agent remembers (cognitions change only through consolidation; an Agent
/// does not delete them on the owner's behalf), the user's side of the Agent's browser (`browser.screen` is the
/// screen's handshake, not a kRPC method), the Agent's message channel (a bot token is a credential) and deleting a
/// Goal (an Agent archives its Goals; deleting one takes its history and sessions with it).
fn is_owner_only(method: &str) -> bool {
    matches!(
        method,
        "skills.set_enabled"
            | "skills.ui_set"
            | "skills.import"
            | "skills.draft_discard"
            | "skills.self_improve_set"
            | "memory.forget"
            | "goals.delete"
            | "goals.settings_set"
            | "browser.take_over"
            | "browser.hand_back"
            | "browser.hand_to_agent"
            | "browser.bind_default"
            | "browser.upload"
            | "browser.download_export"
            | "browser.clear_profile"
            | "browser.visits_set_enabled"
            | "browser.visits_clear"
            | "browser.screen"
            | "sync.set_secret"
            | "macro.start"
            | "agent.msg_tunnel_set"
            | "agent.msg_tunnel_remove"
    )
}

/// Methods of an Agent no other Agent of the owner calls, whatever its permission mode: the owner's, and the Agent's
/// own. What the owner did in its browser: the pages looked at, the sites signed in to, what the browser keeps.
fn is_own_only(method: &str) -> bool {
    matches!(
        method,
        "browser.visits"
            | "browser.things"
            | "browser.sign_ins"
            | "browser.sign_in_report"
            | "browser.sign_out_site"
            | "browser.storage"
    )
}

fn is_read(method: &str) -> bool {
    matches!(
        method,
        "agent.info"
            | "sessions.lookup"
            | "sessions.query"
            | "sessions.children_of"
            | "activity.active"
            | "perception.last_seq"
            | "perception.cursor"
            | "perception.backlog"
            | "perception.read"
            | "cognition.query"
            | "cognition.read"
            | "artifacts.head"
            | "artifacts.version"
            | "artifacts.versions"
            | "artifacts.list"
            | "workspaces.lookup"
            | "workspaces.query"
            | "workspaces.list"
            | "workspaces.runtime_impact"
            | "runtimes.list"
            | "runtimes.lookup"
            | "behaviors.identity"
            | "behaviors.get"
            | "behaviors.list"
            | "behaviors.revision"
            | "behaviors.cmd_skill"
            | "skills.list"
            | "skills.install_plan"
            | "skills.state"
            | "skills.ui_get"
            | "skills.drafts"
            | "skills.draft_file"
            | "skills.status"
            | "runtimes.ext_tools"
            | "goals.list"
            | "goals.get"
            | "goals.revision"
            | "goals.changes"
            | "goals.state"
            | "goals.epoch_state"
            | "goals.activations"
            | "goals.schedule"
            | "goals.stats"
            | "goals.jobs"
            | "goals.job_runs"
            | "goals.job_log"
            | "goals.check_script"
            | "goals.settings"
            | "memory.status"
            | "notify.state"
            | "notify.list"
            | "session.read"
            | "session.worklog"
            | "session.work_cards"
            | "session.work_tree"
            | "ui.conversation"
            | "ui.message_status"
            | "agent.profile"
            | "agent.msg_tunnel"
            | "usage.models"
            | "ui.bindings"
            | "home.workspaces"
            | "home.summary"
            | "memory.overview"
            | "memory.list"
            | "memory.read"
            | "deliveries.recent"
            | "runtimes.settings"
            | "runtimes.impact"
            | "loader.status"
            | "browser.status"
            | "browser.page_hint"
            | "browser.visits"
            | "browser.things"
            | "browser.sign_ins"
            | "browser.storage"
            | "sync.list"
            | "sync.get"
            | "sync.runs"
            | "macro.targets"
    )
}

/// Methods outside the Agent State facade that change something.
fn is_operation(method: &str) -> bool {
    matches!(
        method,
        "session.stop"
            | "session.pause"
            | "session.resume"
            | "session.route_group"
            | "ui.rotate"
            | "session.decide"
            | "session.post"
            | "agent.profile_set"
            | "agent.msg_tunnel_set"
            | "agent.msg_tunnel_remove"
            | "runtimes.settings_set"
            | "runtimes.remove"
            | "skills.install"
            | "skills.remove"
            | "skills.set_enabled"
            | "skills.ui_set"
            | "skills.import"
            | "skills.draft_discard"
            | "skills.self_improve_set"
            | "goals.settings_set"
            | "goals.activate"
            | "goals.post"
            | "memory.forget"
            | "browser.ensure"
            | "browser.acquire"
            | "browser.renew"
            | "browser.release"
            | "browser.request_handover"
            | "browser.take_over"
            | "browser.hand_back"
            | "browser.hand_to_agent"
            | "browser.bind_default"
            | "browser.upload"
            | "browser.download_export"
            | "browser.clear_profile"
            | "browser.background_run"
            | "browser.visits_set_enabled"
            | "browser.visits_clear"
            | "browser.sign_in_report"
            | "browser.sign_out_site"
            | "browser.screen"
            | "sync.put"
            | "sync.set_enabled"
            | "sync.delete"
            | "sync.set_secret"
            | "sync.try"
            | "sync.run"
            | "macro.start"
    )
}

impl StateService {
    /// A call with a session token: only that session's own methods.
    async fn session_call(&self, req: &RPCRequest, token: &str) -> Result<RPCResponse, RPCErrors> {
        // Refusals in the facade's wire form: a Session process tells them
        // apart from transport failures by kind.
        let forbidden = |m: String| RPCErrors::ReasonError(error_to_wire(&OpenDanError::Forbidden(m)));
        let sessions = self
            .sessions
            .as_ref()
            .ok_or_else(|| forbidden("this host issues no session tokens".to_string()))?;
        let claims = sessions
            .authenticate(self.agent.agent_id(), token)
            .map_err(|e| forbidden(e.to_string()))?;
        if !is_session_method(&req.method) {
            return Err(forbidden(format!("a session token cannot call {}", req.method)));
        }
        log::info!("service: {} by session {}", req.method, claims.session_id);
        match sessions.call(self.agent.as_ref(), &claims, &req.method, &req.params).await {
            Ok(v) => Ok(RPCResponse::new(RPCResult::Success(v), req.seq)),
            Err(e) => Err(RPCErrors::ReasonError(error_to_wire(&e))),
        }
    }
}

async fn dispatch_diagnostic(access: &Access, req: RPCRequest) -> Result<RPCResponse, RPCErrors> {
    let denied = || RPCErrors::NoPermission("invalid diagnostic ticket".into());
    let ticket = req.token.as_deref()
        .filter(|value| value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(denied)?;
    if !matches!(access, Access::Zone { .. }) || req.params != json!({}) {
        return Err(denied());
    }
    let client = buckyos_api::get_buckyos_api_runtime()?
        .get_zone_service_krpc_client(CONTROL_PANEL_SERVICE_NAME).await?;
    let task = client.call(CLAIM, json!({"ticket": ticket})).await.map_err(|_| denied())?;
    let task: DiagnosticTask = serde_json::from_value(task).map_err(|_| denied())?;
    let result = agent_tool::runtime::node::diagnostic::run(task).await;
    Ok(RPCResponse::new(RPCResult::Success(json!(result)), req.seq))
}

#[async_trait]
impl RPCHandler for StateService {
    async fn handle_rpc_call(&self, req: RPCRequest, ip_from: IpAddr) -> Result<RPCResponse, RPCErrors> {
        if req.method == DISPATCH {
            return dispatch_diagnostic(&self.access, req).await;
        }
        if let Some(token) = req.token.as_deref().filter(|t| is_session_token(t)) {
            return self.session_call(&req, token).await;
        }
        let caller = self.access.verify(req.token.as_deref(), &req.method, ip_from).await?;
        let who = caller.who.as_str();
        if (is_write(&req.method) || is_operation(&req.method)) && req.method != "browser.renew" {
            log::info!("service: {} by {who}", req.method);
        }
        if req.method.starts_with("browser.") {
            let bound = self.browser.default_session();
            // The browser's errors carry a `code` beside the facade's `kind`.
            return match crate::browser::rpc::call(&self.browser, who, req.token.as_deref(), &req.method, &req.params).await {
                Ok(v) => {
                    // A conversation that became the browser conversation takes the browser's manual.
                    let now = self.browser.default_session().filter(|now| req.method == "browser.bind_default" && Some(now) != bound.as_ref());
                    if let (Some(ui), Some(now)) = (&self.ui, now) {
                        ui.browser_bound(&now).await;
                    }
                    Ok(RPCResponse::new(RPCResult::Success(v), req.seq))
                }
                Err(e) => Err(RPCErrors::ReasonError(e.to_wire())),
            };
        }
        match self.call(&caller, &req.method, &req.params).await {
            Ok(v) => Ok(RPCResponse::new(RPCResult::Success(v), req.seq)),
            Err(e) => {
                if let OpenDanError::QueueMissing { session_id } = &e {
                    // Its driver recreates the queue when it drives the
                    // session; the caller retries.
                    self.host(session_id, "input queue missing").await;
                }
                Err(RPCErrors::ReasonError(error_to_wire(&e)))
            }
        }
    }
}

#[async_trait]
impl HttpServer for StateService {
    async fn serve_request(
        &self,
        mut req: http::Request<BoxBody<Bytes, ServerError>>,
        info: StreamInfo,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        if let Some(objects) = self.objects.get() {
            let base = objects.inner().base_path().to_string();
            let path = req.uri().path().to_string();
            let rest = [base.as_str(), &format!("{SERVICE_PATH}/obj"), &format!("{WEB_API_PATH}/obj")]
                .into_iter()
                .find_map(|prefix| path.strip_prefix(prefix).filter(|r| r.is_empty() || r.starts_with('/')))
                .map(str::to_string);
            if let Some(rest) = rest {
                let query = req.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
                if let Ok(uri) = format!("{base}{rest}{query}").parse() {
                    *req.uri_mut() = uri;
                }
                return objects.serve_request(req, info).await;
            }
        }
        // The browser's screen (a WebSocket upgrade) and uploads.
        let agent_path = format!("/kapi/{}", self.agent.agent_id());
        let mounts = [SERVICE_PATH, WEB_API_PATH, agent_path.as_str()];
        if let Some(route) = crate::browser::http::route(req.method(), req.uri().path(), &mounts) {
            return crate::browser::http::serve(self, route, req, info).await;
        }
        if *req.method() == http::Method::POST {
            return serve_http_by_rpc_handler(req, info, self).await;
        }
        // What a page needs before it can ask the zone for a session token:
        // the app it is served by (`null` outside a zone: no login).
        if *req.method() == http::Method::GET {
            let app_id = match &self.access {
                Access::Zone { app_id, .. } => Some(app_id.as_str()),
                Access::Open { .. } => None,
            };
            let body = json!({ "app_id": app_id }).to_string();
            return http::Response::builder()
                .header(http::header::CONTENT_TYPE, "application/json")
                .header(http::header::CACHE_CONTROL, "no-store")
                .body(Full::new(Bytes::from(body)).map_err(|e| match e {}).boxed())
                .map_err(|e| {
                    buckyos_http_server::server_err!(
                        buckyos_http_server::ServerErrorCode::InvalidData,
                        "{e}"
                    )
                });
        }
        Err(buckyos_http_server::server_err!(
            buckyos_http_server::ServerErrorCode::BadRequest,
            "Method not allowed"
        ))
    }

    fn id(&self) -> String {
        "opendan-agent-state".to_string()
    }

    fn http_version(&self) -> http::Version {
        http::Version::HTTP_11
    }

    fn http3_port(&self) -> Option<u16> {
        None
    }
}

#[cfg(test)]
mod permission_tests {
    use super::*;

    const OWN_APP: &str = "reader.test.buckyos.io";
    const OTHER_APP: &str = "helper.test.buckyos.io";

    #[tokio::test]
    async fn diagnostic_requires_a_ticket_and_never_accepts_a_command_from_the_caller() {
        let zone = Access::Zone {
            owner: "alice".into(), app_id: OWN_APP.into(), trust_loopback: true, zone_host: None,
        };
        let open = Access::Open { who: "alice".into() };
        for (access, token, params) in [
            (&zone, None, json!({})),
            (&zone, Some("owner.session".into()), json!({})),
            (&zone, Some("a".repeat(64)), json!({"command":"hostname"})),
            (&open, Some("a".repeat(64)), json!({})),
        ] {
            let mut request = RPCRequest::new(DISPATCH, params);
            request.token = token;
            assert!(matches!(dispatch_diagnostic(access, request).await, Err(RPCErrors::NoPermission(_))));
        }
    }

    fn authorize(mode: Option<AgentPermissionMode>, method: &str, target: &str) -> bool {
        let caller = format!("{OWN_APP}@alice").parse::<AppInstanceId>().unwrap();
        authorize_agent_method(mode, &caller, target, "alice", method).is_ok()
    }

    #[test]
    fn read_only_agent_can_observe_own_and_other_agents() {
        for method in [
            "agent.info", "sessions.lookup", "sessions.query", "sessions.children_of",
            "activity.active", "perception.last_seq", "perception.cursor", "perception.backlog",
            "perception.read", "cognition.query", "cognition.read", "artifacts.head", "artifacts.version",
            "artifacts.versions", "artifacts.list", "workspaces.lookup", "workspaces.query",
            "workspaces.list", "workspaces.runtime_impact", "runtimes.list", "runtimes.lookup",
            "behaviors.identity", "behaviors.get", "behaviors.list", "behaviors.revision",
            "behaviors.cmd_skill", "skills.list", "skills.install_plan", "skills.state", "skills.ui_get", "skills.drafts", "skills.draft_file", "skills.status", "runtimes.ext_tools", "goals.list", "goals.get", "goals.revision",
            "goals.changes", "goals.state", "goals.epoch_state", "goals.activations",
            "goals.schedule", "goals.stats", "goals.jobs", "goals.job_runs", "goals.job_log", "goals.check_script", "goals.settings", "memory.status", "notify.state", "notify.list", "session.read", "session.worklog", "session.work_cards",
            "session.work_tree", "ui.conversation",
            "home.summary", "memory.overview", "memory.list", "memory.read", "deliveries.recent",
            "agent.profile", "agent.msg_tunnel", "usage.models", "ui.bindings", "home.workspaces", "loader.status", "runtimes.settings", "runtimes.impact",
            "browser.status", "browser.page_hint", "sync.list", "sync.get", "sync.runs", "macro.targets",
        ] {
            for target in [OWN_APP, OTHER_APP] {
                assert!(authorize(Some(AgentPermissionMode::ReadOnly), method, target), "{method}");
            }
        }
    }

    #[test]
    fn read_only_agent_writes_only_its_own_state() {
        for method in [
            "sessions.reserve_id", "sessions.register", "sessions.post_input", "sessions.verify",
            "artifacts.decide", "workspaces.create",
            "workspaces.import", "workspaces.discover", "workspaces.check", "workspaces.update",
            "workspaces.archive", "workspaces.unregister", "workspaces.set_runtime_available",
            "runtimes.register", "runtimes.update", "runtimes.check", "runtimes.check_commands", "runtimes.unregister", "runtimes.note_usage",
            "goals.create", "goals.revise", "goals.set_status", "goals.reopen", "goals.restart", "goals.set_check",
            "goals.job_put", "goals.job_run", "goals.job_set_enabled", "goals.job_rollback", "goals.job_delete",
            "notify.send", "notify.cancel", "notify.answer", "skills.note_frozen", "skills.revise",
            "session.stop", "session.pause", "session.resume", "session.route_group", "ui.rotate", "sessions.delete",
            "session.decide", "session.post", "goals.activate", "goals.post",
            // Using its own browser is the Agent's own ability, whatever it may do to the owner's files.
            "browser.ensure", "browser.acquire", "browser.renew", "browser.release", "browser.request_handover",
            "browser.background_run", "browser.sign_in_report", "browser.sign_out_site",
            // Its sync tasks are the Agent's own work: it writes, tries and runs them.
            "sync.put", "sync.set_enabled", "sync.delete", "sync.try", "sync.run",
        ] {
            assert!(authorize(Some(AgentPermissionMode::ReadOnly), method, OWN_APP), "{method}");
            assert!(!authorize(Some(AgentPermissionMode::ReadOnly), method, OTHER_APP), "{method}");
        }
        let caller = format!("{OWN_APP}@bob").parse::<AppInstanceId>().unwrap();
        assert!(authorize_agent_method(
            Some(AgentPermissionMode::ReadOnly), &caller, OWN_APP, "alice", "session.post"
        ).is_err());
    }

    #[test]
    fn the_user_behind_a_caller_is_asked_whether_they_are_an_administrator() {
        assert_eq!(user_of("did:bns:alice"), Some("alice"));
        assert_eq!(user_of("app:desktop@alice"), Some("alice"));
        assert_eq!(user_of("app:jarvis.example.zone@bob"), Some("bob"));
        assert_eq!(user_of("service:aiworkspace"), None);
    }

    /// The owner on a read-only Agent: its runtime may not read `users/<owner>/settings`, so whether the owner is an
    /// administrator is the Control Panel's answer to `user.list` (a method a read-only Agent may call).
    #[test]
    fn whether_the_owner_is_an_administrator_is_the_control_panels_answer() {
        let listed = json!({ "total": 4, "users": [
            { "show_name": "Alice", "user_id": "alice", "state": "active", "user_type": "admin", "is_local": true },
            { "show_name": "bob", "user_id": "bob", "state": "active", "user_type": "user" },
            { "show_name": "carol", "user_id": "carol", "state": "suspended:left", "user_type": "admin" },
            { "show_name": "root", "user_id": "root", "state": "active", "user_type": "root" },
        ] });
        assert!(listed_admin(&listed, "alice"));
        assert!(!listed_admin(&listed, "bob"));
        assert!(!listed_admin(&listed, "carol"), "a suspended administrator installs nothing");
        assert!(!listed_admin(&listed, "root"), "root never signs in; the service counts it as one by name");
        assert!(!listed_admin(&listed, "dave"));
        assert!(!listed_admin(&json!({}), "alice"));
    }

    /// Rule A at the door: a read-write Agent of the owner installs and removes skill packages on itself and on the
    /// owner's other Agents, read-only ones included (the service then decides by the package's risk level); a
    /// read-only Agent never, on itself or on another.
    #[test]
    fn a_read_write_agent_installs_skill_packages_for_its_owner() {
        for method in ["skills.install", "skills.remove"] {
            for target in [OWN_APP, OTHER_APP] {
                assert!(authorize(Some(AgentPermissionMode::ReadWrite), method, target), "{method} on {target}");
                let refused = {
                    let caller = format!("{OWN_APP}@alice").parse::<AppInstanceId>().unwrap();
                    authorize_agent_method(Some(AgentPermissionMode::ReadOnly), &caller, target, "alice", method).unwrap_err()
                };
                assert!(refused.to_string().contains("[install:session_not_allowed]"), "{method} on {target}: {refused}");
            }
            assert!(!authorize(None, method, OWN_APP), "{method} by the Agent's own App without a permission record");
            assert!(authorize(None, method, OTHER_APP), "{method} by an App of the owner that is no Agent");
            let elsewhere = format!("{OWN_APP}@bob").parse::<AppInstanceId>().unwrap();
            assert!(authorize_agent_method(Some(AgentPermissionMode::ReadWrite), &elsewhere, OTHER_APP, "alice", method).is_err(), "another owner's Agent");
        }
        for mode in [Some(AgentPermissionMode::ReadOnly), Some(AgentPermissionMode::ReadWrite), None] {
            assert!(authorize(mode, "skills.install_plan", OTHER_APP), "anyone admitted reads a plan ({mode:?})");
        }
    }

    #[test]
    fn no_agent_changes_which_skills_an_agent_has() {
        for method in [
            "skills.set_enabled", "skills.ui_set", "skills.import",
            "skills.draft_discard", "skills.self_improve_set", "memory.forget", "goals.delete",
            // How much the Agent's goals may spend is the owner's to give.
            "goals.settings_set",
            // The user's side of the browser: an Agent neither takes its browser over nor hands it to itself.
            "browser.take_over", "browser.hand_back", "browser.hand_to_agent", "browser.bind_default", "browser.upload",
            "browser.download_export", "browser.clear_profile", "browser.screen",
            // Whether what the owner looks at is recorded, and forgetting it, is the owner's.
            "browser.visits_set_enabled", "browser.visits_clear",
            // The credentials of a sync task are entered by the owner only.
            "sync.set_secret", "macro.start",
            // So is a message channel's bot token: an Agent neither binds nor unbinds its channel.
            "agent.msg_tunnel_set", "agent.msg_tunnel_remove",
        ] {
            for mode in [Some(AgentPermissionMode::ReadOnly), Some(AgentPermissionMode::ReadWrite)] {
                for target in [OWN_APP, OTHER_APP] {
                    assert!(!authorize(mode, method, target), "{method} by an Agent ({mode:?}) on {target}");
                }
            }
            // The Agent's own App identity is an Agent even when its permission record cannot be found.
            assert!(!authorize(None, method, OWN_APP), "{method} by the Agent's own App");
            // An App of the owner that is no Agent (the desktop, the CLI's App) acts for the owner.
            assert!(authorize(None, method, OTHER_APP), "{method} by an owner App");
        }
    }

    /// What the owner did in an Agent's browser (the pages looked at, the sites signed in to, what the browser
    /// keeps) is the owner's and that Agent's, no other Agent's.
    #[test]
    fn only_the_agent_itself_reads_what_its_owner_looked_at() {
        let own = ["browser.visits", "browser.things", "browser.sign_ins", "browser.sign_in_report", "browser.sign_out_site", "browser.storage"];
        for mode in [Some(AgentPermissionMode::ReadOnly), Some(AgentPermissionMode::ReadWrite)] {
            for method in own {
                assert!(authorize(mode, method, OWN_APP), "{method}: its own ({mode:?})");
                assert!(!authorize(mode, method, OTHER_APP), "{method}: another Agent's ({mode:?})");
            }
            // What else is read of another Agent's browser stays readable.
            for method in ["browser.status", "browser.page_hint"] {
                assert!(authorize(mode, method, OTHER_APP), "{method} ({mode:?})");
            }
        }
        // The Agent's own App identity without a permission record, and an App of the owner that is no Agent.
        for method in own {
            assert!(authorize(None, method, OWN_APP) && authorize(None, method, OTHER_APP), "{method}");
        }
    }

    #[test]
    fn read_only_agent_cannot_edit_profiles_or_call_unclassified_methods() {
        for method in [
            "agent.profile_set", "goals.write_state", "goals.append_activations",
            "goals.prepare_epoch", "goals.end_epoch", "goals.write_schedule",
            "agent.future_get", "unknown",
        ] {
            for target in [OWN_APP, OTHER_APP] {
                assert!(!authorize(Some(AgentPermissionMode::ReadOnly), method, target), "{method}");
            }
        }
    }

    #[test]
    fn read_write_agents_and_normal_apps_keep_existing_access() {
        for mode in [None, Some(AgentPermissionMode::ReadWrite)] {
            for target in [OWN_APP, OTHER_APP] {
                assert!(authorize(mode, "agent.profile_set", target));
                assert!(authorize(mode, "session.post", target));
            }
        }
    }

    const SYNC_METHODS: [&str; 9] = [
        "sync.list", "sync.get", "sync.put", "sync.set_enabled", "sync.delete", "sync.set_secret", "sync.try", "sync.run",
        "sync.runs",
    ];

    fn service(name: &str) -> AuthTarget {
        AuthTarget::system(buckyos_api::SystemServiceId::parse(name).unwrap())
    }

    #[tokio::test]
    async fn message_status_is_only_for_the_owners_desktop() {
        let zone = Access::Zone {
            owner: "alice".into(), app_id: "jarvis".into(), trust_loopback: true, zone_host: None,
        };
        assert!(zone.caller(None, "ui.message_status", "127.0.0.1".parse().unwrap()).await.is_err());
        let mut token = kRPC::RPCSessionToken::from_string(r#"{"sub":"alice"}"#).unwrap();
        let mut claims = buckyos_api::ValidatedTokenClaims {
            principal_kind: TokenPrincipalKind::User,
            target: service("control-panel"),
            token_use: TokenUse::Session,
        };
        assert!(is_read("ui.message_status") && !is_operation("ui.message_status"));
        assert!(require_owner_desktop(&token, &claims, "alice").is_ok());
        assert!(require_owner_desktop(&token, &claims, "bob").is_err());
        claims.target = AuthTarget::app(format!("{OTHER_APP}@alice").parse().unwrap());
        assert!(require_owner_desktop(&token, &claims, "alice").is_err());
        claims.target = service("control-panel");
        claims.principal_kind = TokenPrincipalKind::App;
        assert!(require_owner_desktop(&token, &claims, "alice").is_err());
        claims.principal_kind = TokenPrincipalKind::User;
        buckyos_api::bind_token_ceiling(&mut token, &buckyos_api::SessionCeiling::external());
        assert!(require_owner_desktop(&token, &claims, "alice").is_err());
    }

    /// `sync.*` by caller kind: the owner calls all of them; the owner's Agent all but `sync.set_secret` (and so does
    /// root); the AI Workspace service's own session only `sync.run` and `sync.get`; no other Zone service any.
    #[test]
    fn sync_tasks_by_caller_kind() {
        use TokenPrincipalKind::*;
        for method in SYNC_METHODS {
            assert!(is_read(method) != is_operation(method), "{method} is read or an operation");
            // The owner, signed in as themselves (the Desktop, or an AI Workspace page's delegated session).
            for target in [service("control-panel"), service("aiworkspace")] {
                assert!(zone_service(User, &target, method).is_none(), "{method}: a person is no service");
                assert!(person_only(User, "alice", "alice", method).is_ok(), "{method} by the owner");
            }
            // Root and an App of the owner (an Agent included) reach everything but the credentials.
            assert_eq!(person_only(User, "root", "alice", method).is_ok(), method != "sync.set_secret", "{method} by root");
            assert_eq!(person_only(App, "alice", "alice", method).is_ok(), method != "sync.set_secret", "{method} by an App");
            for mode in [None, Some(AgentPermissionMode::ReadOnly), Some(AgentPermissionMode::ReadWrite)] {
                assert_eq!(authorize(mode, method, OWN_APP), method != "sync.set_secret", "{method} by the Agent ({mode:?})");
            }
            // The AI Workspace service's own session (a System principal; a device key's login is a Device one).
            for kind in [System, Device] {
                let admitted = zone_service(kind, &service("aiworkspace"), method).expect("the AI Workspace service");
                match method {
                    "sync.run" | "sync.get" => assert_eq!(admitted.unwrap(), AIWORKSPACE_CALLER),
                    _ => assert!(admitted.is_err(), "{method} by the AI Workspace service"),
                }
                // Any other Zone service is judged as its subject (a device: refused as no owner).
                assert!(zone_service(kind, &service("control-panel"), method).is_none(), "{method}");
            }
        }
    }

    /// `macro.*` by caller kind: the AI Workspace service asks for devices and hands over runs; the owner's Agents only
    /// look; no other Zone service any.
    #[test]
    fn macros_by_caller_kind() {
        use TokenPrincipalKind::*;
        assert!(is_read("macro.targets") && is_operation("macro.start"));
        for method in ["macro.targets", "macro.start"] {
            for kind in [System, Device] {
                assert_eq!(zone_service(kind, &service("aiworkspace"), method).unwrap().unwrap(), AIWORKSPACE_CALLER);
                assert!(zone_service(kind, &service("control-panel"), method).is_none(), "{method}");
            }
            assert!(zone_service(User, &service("aiworkspace"), method).is_none(), "{method}");
        }
        for mode in [None, Some(AgentPermissionMode::ReadOnly), Some(AgentPermissionMode::ReadWrite)] {
            assert!(!authorize(mode, "macro.start", OWN_APP), "{mode:?}");
        }
    }

    /// Every `browser.*` method of the protocol is classified: none falls through as "unclassified".
    #[test]
    fn every_browser_method_is_classified() {
        for method in [
            "browser.status", "browser.ensure", "browser.acquire", "browser.renew", "browser.release",
            "browser.request_handover", "browser.take_over", "browser.hand_back", "browser.hand_to_agent",
            "browser.bind_default", "browser.upload", "browser.download_export", "browser.clear_profile",
            "browser.background_run", "browser.page_hint", "browser.visits", "browser.things", "browser.visits_set_enabled", "browser.visits_clear",
            "browser.sign_ins", "browser.sign_in_report", "browser.sign_out_site", "browser.storage",
        ] {
            assert!(is_read(method) != is_operation(method), "{method} is read or an operation");
            assert!(!is_read(method) || !is_owner_only(method), "{method}");
            // The Agent's own App identity, whatever its permission mode, calls exactly what is not the owner's.
            for mode in [None, Some(AgentPermissionMode::ReadOnly), Some(AgentPermissionMode::ReadWrite)] {
                assert_eq!(authorize(mode, method, OWN_APP), !is_owner_only(method), "{method} by the Agent ({mode:?})");
            }
            // An App of the owner that is no Agent calls all of them.
            assert!(authorize(None, method, OTHER_APP), "{method} by an owner App");
        }
    }
}
