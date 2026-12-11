//! What the WebUI's home page needs beyond the Agent State: the agent's
//! profile card, token usage by model and where a UI session's conversation
//! lives in the message system.
//!
//! - `agent.profile` / `agent.profile_set {display_name?, avatar?, bio?}`:
//!   nickname, avatar and a short introduction, the agent's `profile`
//!   record in the zone (the same one the control panel edits). Without a
//!   nickname the agent is called by its user name.
//! - `agent.msg_tunnel` / `agent.msg_tunnel_set {platform, bot_token}` /
//!   `agent.msg_tunnel_remove {platform}`: the agent's Telegram channel,
//!   kept by the control panel (`agent.get`, `agent.set_msg_tunnel`,
//!   `agent.remove_msg_tunnel`, asked with the agent's own session), and
//!   whether the owner's profile has the Telegram account a bot serves. The
//!   bot token goes in and never comes back.
//! - `usage.models`: tokens by model over the last hour, the last 24 hours
//!   and in total, summed from the sessions' `usage.jsonl`.
//! - `ui.bindings`: the conversation each UI session is bound to.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use buckyos_api::{load_agent_permission_mode, AgentId, AgentPermissionMode, AgentProfile, PikgActorKind};
use libopendan::protocol::*;
use libopendan::state::AgentStateClient;
use libopendan::{fsutil, OpenDanError, SessionDir};
use serde::Serialize;
use serde_json::{json, Value};

use crate::records::{self, AgentRecords};
use crate::skill_packages::{agent_may, recorded_risk, ActingAgent, PikgFetcher, PikgRef, SignerLookup, ZonePikgs, ZoneSigners};
use buckyos_api::pikg_trust::PikgSourceRecord;
use libopendan::skills::SkillPackage;

/// Who installs or removes skills: `who` as the service names callers, the Zone user behind it (the owner, or root),
/// whether that user is a Zone administrator (asked only when the call names a skill PIKG or an Agent calls), and the
/// owner's Agent when one calls for the owner (rule A).
pub struct SkillCaller<'a> {
    pub who: &'a str,
    pub user: Option<&'a str>,
    pub admin: bool,
    pub agent: Option<ActingAgent>,
}

impl SkillCaller<'_> {
    fn owner(&self) -> &str {
        self.user.unwrap_or(self.who)
    }

    /// Rule A when an Agent calls; the owner (or an App of theirs) is not asked here.
    fn agent_may(&self, risk: Option<buckyos_api::pikg_trust::PikgRiskLevel>, what: &str) -> Result<(), crate::skill_packages::Refusal> {
        match &self.agent {
            Some(agent) => agent_may(agent, self.owner(), self.admin, risk, what),
            None => Ok(()),
        }
    }

    /// Who the skills' audit names: the Agent that did it, else the caller.
    fn by(&self) -> &str {
        self.agent.as_ref().map(|a| a.did.as_str()).unwrap_or(self.who)
    }
}

const MAX_NAME_CHARS: usize = 64;
const MAX_BIO_CHARS: usize = 500;
const MAX_AVATAR_BYTES: usize = 128 * 1024;
const HOUR_MS: u64 = 3_600_000;

#[derive(Debug, Clone, Copy, Default, Serialize)]
struct Tokens {
    input: u64,
    output: u64,
    total: u64,
}

impl Tokens {
    fn add(&mut self, r: &UsageRecord) {
        self.input += r.input_tokens;
        self.output += r.output_tokens;
        self.total += r.total_tokens;
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
struct Windows {
    hour: Tokens,
    day: Tokens,
    all: Tokens,
}

struct UsageCache {
    len: u64,
    records: Vec<UsageRecord>,
}

pub struct Home {
    records: Arc<dyn AgentRecords>,
    /// Where a staged skill PIKG is read from (the Zone's named store).
    pikgs: Arc<dyn PikgFetcher>,
    /// Who a skill PIKG's signer is (the Zone's publishers, users and their Agents, the installer's contacts).
    signers: Arc<dyn SignerLookup>,
    /// `None` outside a zone, like `desktop_url` (the zone desktop, where
    /// MessageHub is): there is no message system to link to.
    owner_did: Option<String>,
    desktop_url: Option<String>,
    /// Parsed `usage.jsonl` by session, re-read when the file has grown.
    usage: Mutex<HashMap<String, UsageCache>>,
}

fn text_param(params: &Value, name: &str) -> Result<Option<String>, OpenDanError> {
    match params.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim().to_string())),
        Some(_) => Err(OpenDanError::InvalidArgument(format!("param `{name}` is a string"))),
    }
}

fn store_err(e: String) -> OpenDanError {
    OpenDanError::Other(format!("agent profile: {e}"))
}

impl Home {
    pub fn new(records: Arc<dyn AgentRecords>, owner_did: Option<String>, desktop_url: Option<String>) -> Self {
        Self {
            records,
            pikgs: Arc::new(ZonePikgs),
            signers: Arc::new(ZoneSigners),
            owner_did,
            desktop_url,
            usage: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(test)]
    fn with_pikgs(mut self, pikgs: Arc<dyn PikgFetcher>) -> Self {
        self.pikgs = pikgs;
        self
    }

    #[cfg(test)]
    fn with_signers(mut self, signers: Arc<dyn SignerLookup>) -> Self {
        self.signers = signers;
        self
    }

    /// The profile card.
    pub async fn profile(&self, agent: &dyn AgentStateClient) -> Result<Value, OpenDanError> {
        let profile = records::profile(self.records.as_ref()).await.map_err(store_err)?;
        let display_name = parse_did(agent.agent_did())
            .ok()
            .and_then(|did| AgentId::from_agent_did(&did).ok())
            .map(|id| profile.resolved_display_name(&id))
            .unwrap_or_else(|| agent.agent_id().to_string());
        let zone_agent_id = self.owner_did.as_ref().and_then(|_| panel_agent_id(agent).ok());
        let read_only = zone_agent_id.is_some() && runtime_read_only().await;
        Ok(json!({
            "agent_did": agent.agent_did(),
            "agent_id": agent.agent_id(),
            "display_name": display_name,
            "avatar": profile.avatar,
            "bio": profile.bio.unwrap_or_default(),
            "owner_did": self.owner_did,
            "desktop_url": self.desktop_url,
            "zone_agent_id": zone_agent_id,
            "read_only": read_only,
        }))
    }

    /// Change the fields that are present; an empty string clears one (the
    /// name falls back to the agent's user name).
    pub async fn set_profile(&self, params: &Value) -> Result<(), OpenDanError> {
        let mut profile = records::profile(self.records.as_ref()).await.map_err(store_err)?;
        apply_profile(&mut profile, params)?;
        records::set_profile(self.records.as_ref(), &profile)
            .await
            .map_err(store_err)
    }

    /// The agent's Telegram channel as the control panel keeps it, and whether the owner's profile names the Telegram
    /// account a bot serves. The bot token stays with the control panel.
    pub async fn msg_tunnel(&self, agent: &dyn AgentStateClient) -> Result<Value, OpenDanError> {
        let agent_id = panel_agent_id(agent)?;
        let entry = control_panel("agent.get", json!({ "agent_id": agent_id })).await?;
        let owner = entry["owner_user_id"].as_str().unwrap_or_default();
        Ok(tunnel_view(&agent_id, &entry, owner_has_telegram(owner).await?))
    }

    /// Binds the Telegram bot of `bot_token` (checked with Telegram by the control panel), replacing a bound one.
    pub async fn set_msg_tunnel(&self, agent: &dyn AgentStateClient, params: &Value) -> Result<Value, OpenDanError> {
        let platform = telegram_param(params)?;
        let bot_token = required(params, "bot_token")?;
        let agent_id = panel_agent_id(agent)?;
        control_panel("agent.set_msg_tunnel", json!({ "agent_id": agent_id, "platform": platform, "bot_token": bot_token })).await?;
        self.msg_tunnel(agent).await
    }

    pub async fn remove_msg_tunnel(&self, agent: &dyn AgentStateClient, params: &Value) -> Result<Value, OpenDanError> {
        let platform = telegram_param(params)?;
        let agent_id = panel_agent_id(agent)?;
        control_panel("agent.remove_msg_tunnel", json!({ "agent_id": agent_id, "platform": platform })).await?;
        self.msg_tunnel(agent).await
    }

    fn session_usage(&self, entry: &RegistryEntry) -> Vec<UsageRecord> {
        let Ok(sd) = SessionDir::open(&entry.location) else {
            return Vec::new();
        };
        let len = fsutil::file_len(&sd.file(USAGE_FILE)).unwrap_or(0);
        let mut cache = self.usage.lock().expect("usage cache");
        match cache.get(&entry.session_id) {
            Some(c) if c.len == len => c.records.clone(),
            _ => {
                let records = sd.usage().unwrap_or_default();
                cache.insert(
                    entry.session_id.clone(),
                    UsageCache {
                        len,
                        records: records.clone(),
                    },
                );
                records
            }
        }
    }

    /// Tokens by model, most used first. Only Rounds recorded in
    /// `usage.jsonl` count: sessions older than that file have none.
    pub async fn usage_models(&self, agent: &dyn AgentStateClient) -> Result<Value, OpenDanError> {
        let now = libopendan::now_ms();
        let mut models: BTreeMap<String, Windows> = BTreeMap::new();
        let mut since_ms: Option<u64> = None;
        for entry in agent.sessions().query(&RegistryQuery::default()).await? {
            for r in self.session_usage(&entry) {
                let w = models.entry(r.model.clone()).or_default();
                w.all.add(&r);
                if r.at_ms + 24 * HOUR_MS >= now {
                    w.day.add(&r);
                }
                if r.at_ms + HOUR_MS >= now {
                    w.hour.add(&r);
                }
                since_ms = Some(since_ms.map_or(r.at_ms, |s| s.min(r.at_ms)));
            }
        }
        let mut models: Vec<(String, Windows)> = models.into_iter().collect();
        models.sort_by(|a, b| b.1.all.total.cmp(&a.1.all.total).then(a.0.cmp(&b.0)));
        Ok(json!({
            "now_ms": now,
            "since_ms": since_ms,
            "models": models
                .into_iter()
                .map(|(model, w)| json!({ "model": model, "hour": w.hour, "day": w.day, "all": w.all }))
                .collect::<Vec<_>>(),
        }))
    }

    /// The conversation of every UI session: the peer (or group) its
    /// replies go to and the conversation's session there.
    pub async fn ui_bindings(&self, agent: &dyn AgentStateClient) -> Result<Value, OpenDanError> {
        let query = RegistryQuery {
            kind: Some(SessionKind::Ui),
            ..Default::default()
        };
        let mut out = Vec::new();
        for entry in agent.sessions().query(&query).await? {
            let outbound = SessionDir::open(&entry.location)
                .and_then(|sd| sd.config())
                .ok()
                .and_then(|cfg| cfg.channels.outbound);
            if let Some(o) = outbound {
                out.push(json!({
                    "session_id": entry.session_id,
                    "to": o.to,
                    "to_session": o.to_session,
                    "kind": o.kind,
                }));
            }
        }
        Ok(json!(out))
    }

    /// The runtimes assigned to this agent (`AgentSettings.runtimes`) and the
    /// owner's default: the one in effect (`default_runtime_id`, the private
    /// runtime while the configured one is switched off) and the one the
    /// owner configured.
    pub async fn runtime_settings(&self, agent: &dyn AgentStateClient) -> Result<Value, OpenDanError> {
        let settings = records::settings(self.records.as_ref()).await.map_err(store_err)?;
        let default = agent.runtimes().lookup(settings.effective_default_runtime()).await?
            .map(|r| r.runtime_id).unwrap_or_else(|| settings.effective_default_runtime().into());
        Ok(json!({
            "runtimes": settings.runtimes,
            "default_runtime_id": default,
            "configured_default_runtime_id": settings.default_runtime_id,
        }))
    }

    /// The settings key a runtime id names (`None`: the private runtime,
    /// which has no entry) and whether it is the private runtime under one
    /// of its names (the owner's machine, when the service runs natively).
    async fn settings_key(agent: &dyn AgentStateClient, runtime_id: &str) -> Result<(Option<String>, bool), OpenDanError> {
        if is_private_runtime(runtime_id) {
            return Ok((None, true));
        }
        Ok(match agent.runtimes().lookup(runtime_id).await?.map(|r| r.connector) {
            Some(RuntimeConnector::Native { aliases, .. }) => (aliases.first().cloned(), true),
            _ => (Some(runtime_id.to_string()), false),
        })
    }

    /// `runtimes.impact {runtime_id}`: what switching a runtime off or
    /// removing it touches. `blocking`: sessions that started run on it and
    /// it is usable, so switching it off would cut them off: it cannot be
    /// switched off or removed now.
    pub async fn runtime_impact(&self, agent: &dyn AgentStateClient, params: &Value) -> Result<Value, OpenDanError> {
        let asked = required(params, "runtime_id")?;
        let record = agent.runtimes().lookup(&asked).await?.ok_or_else(|| OpenDanError::NotFound(format!("runtime {asked}")))?;
        let id = record.runtime_id.clone();
        let open: Vec<RegistryEntry> = agent
            .sessions()
            .query(&RegistryQuery::default())
            .await?
            .into_iter()
            .filter(|e| e.status.run_state != RunState::Finished)
            .collect();
        let on_it: Vec<&RegistryEntry> = open
            .iter()
            .filter(|e| e.runtime_id.as_deref().is_some_and(|r| record.names(r)))
            .collect();
        let running: Vec<&str> = on_it
            .iter()
            .filter(|e| record.usable() && e.status.run_state != RunState::Created)
            .map(|e| e.session_id.as_str())
            .collect();
        let sessions: Vec<Value> = on_it
            .iter()
            .map(|e| json!({
                "session_id": e.session_id,
                "kind": e.kind,
                "class": e.class,
                "title": e.title.clone().unwrap_or_else(|| e.objective.clone()),
                "run_state": e.status.run_state,
            }))
            .collect();
        let mut todos = Vec::new();
        for e in &open {
            let Ok(sd) = SessionDir::open(&e.location) else { continue };
            let Ok(list) = libopendan::todos::store_of(&sd).load() else { continue };
            for t in list.todos.iter().filter(|t| {
                !t.status.is_terminal() && t.running().is_none() && t.runtime_id.as_deref().is_some_and(|r| record.names(r))
            }) {
                todos.push(json!({ "session_id": e.session_id, "todo_id": t.todo_id, "title": t.title, "status": t.status }));
            }
        }
        let workspaces: Vec<Value> = agent
            .workspaces()
            .query(&WorkspaceQuery::default())
            .await?
            .into_iter()
            .filter(|w| record.names(&w.location.runtime_id))
            .map(|w| json!({ "workspace_id": w.workspace_id, "name": w.name, "directory": w.location.directory, "lifecycle": w.lifecycle }))
            .collect();
        Ok(json!({
            "runtime_id": id,
            "owner_default": record.default,
            "blocking": !running.is_empty(),
            "running_sessions": running,
            "active_sessions": sessions,
            "pending_todos": todos,
            "workspaces": workspaces,
            "usage": record.usage,
        }))
    }

    /// A runtime is not taken away from sessions in progress on it.
    async fn not_in_use(&self, agent: &dyn AgentStateClient, runtime_id: &str, verb: &str) -> Result<(), OpenDanError> {
        let impact = self.runtime_impact(agent, &json!({ "runtime_id": runtime_id })).await?;
        let sessions: Vec<&str> = impact["running_sessions"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if sessions.is_empty() {
            return Ok(());
        }
        Err(OpenDanError::InvalidArgument(format!(
            "sessions_in_progress: runtime `{runtime_id}` has {} session(s) in progress ({}); stop them or let them finish, then {verb}",
            sessions.len(),
            sessions.join(", ")
        )))
    }

    /// `runtimes.settings_set {runtime_id, enabled?, default?}`:
    /// whether this agent uses a runtime it was assigned, and the owner's
    /// default. What a runtime allows is its own configuration and is not
    /// changed here; assigning a runtime is the control panel's
    /// (`agent.update`). A default that is switched off keeps its place.
    /// Returns the new settings.
    pub async fn set_runtime_settings(&self, agent: &dyn AgentStateClient, params: &Value) -> Result<buckyos_api::AgentSettings, OpenDanError> {
        let invalid = |m: String| OpenDanError::InvalidArgument(m);
        let mut settings = records::settings(self.records.as_ref()).await.map_err(store_err)?;
        let asked = required(params, "runtime_id")?;
        let (key, private) = Self::settings_key(agent, &asked).await?;
        if let Some(enabled) = params.get("enabled").and_then(Value::as_bool) {
            if private {
                if !enabled {
                    return Err(invalid(format!("`{asked}` is the agent's private runtime: it is always on")));
                }
            } else {
                let key = key.clone().unwrap_or_default();
                let entry = settings.runtimes.get(&key).cloned().ok_or_else(|| {
                    invalid(format!("runtime `{key}` is not assigned to this agent; the owner assigns runtimes in the runtime directory (control panel `agent.update`)"))
                })?;
                if entry.enabled && !enabled {
                    self.not_in_use(agent, &key, "switch it off").await?;
                }
                if !entry.enabled && enabled && matches!(entry.target, buckyos_api::AgentRuntimeTarget::Executor { .. }) {
                    // A device is used by one agent at a time: only the
                    // control panel sees the owner's other agents.
                    enable_through_control_panel(&key).await?;
                    settings = records::settings(self.records.as_ref()).await.map_err(store_err)?;
                } else if let Some(entry) = settings.runtimes.get_mut(&key) {
                    entry.enabled = enabled;
                }
            }
        }
        if let Some(default) = params.get("default").and_then(Value::as_bool) {
            let key = key.clone().unwrap_or_else(|| buckyos_api::CONTAINER_RUNTIME_ID.to_string());
            if default {
                settings.default_runtime_id = Some(key).filter(|k| k != buckyos_api::CONTAINER_RUNTIME_ID);
            } else if settings.default_runtime_id.as_deref() == Some(&key) {
                settings.default_runtime_id = None;
            }
        }
        settings.validate_runtimes().map_err(invalid)?;
        records::set_settings(self.records.as_ref(), &settings)
            .await
            .map_err(store_err)?;
        Ok(settings)
    }

    /// `runtimes.remove {runtime_id}`: take an assigned runtime
    /// away from this agent. Its record is kept as `retired` for its
    /// history; the runtime itself stays in the owner's directory and can
    /// be assigned again. Returns the new settings.
    pub async fn remove_runtime(&self, agent: &dyn AgentStateClient, params: &Value) -> Result<buckyos_api::AgentSettings, OpenDanError> {
        let asked = required(params, "runtime_id")?;
        let (key, private) = Self::settings_key(agent, &asked).await?;
        if private {
            return Err(OpenDanError::InvalidArgument(format!("`{asked}` is the agent's private runtime: it cannot be removed")));
        }
        let key = key.unwrap_or_default();
        let mut settings = records::settings(self.records.as_ref()).await.map_err(store_err)?;
        if !settings.runtimes.contains_key(&key) {
            return Err(OpenDanError::InvalidArgument(format!("runtime `{key}` is not assigned to this agent")));
        }
        self.not_in_use(agent, &key, "remove it").await?;
        settings.runtimes.remove(&key);
        if settings.default_runtime_id.as_deref() == Some(&key) {
            settings.default_runtime_id = None;
        }
        settings.validate_runtimes().map_err(OpenDanError::InvalidArgument)?;
        records::set_settings(self.records.as_ref(), &settings)
            .await
            .map_err(store_err)?;
        Ok(settings)
    }

    /// `skills.status`: every work skill as the owner sees it — scope, on or off, the platforms it declares, and the
    /// extension package each of its commands comes from and whether the Zone has it. Nothing is probed: whether a
    /// command is on a machine is found out when it runs. The package catalog is the Zone's: an Agent that cannot
    /// reach it lists the commands without their packages.
    pub async fn skills_status(&self, agent: &dyn AgentStateClient) -> Result<Value, OpenDanError> {
        let skills = agent.behaviors().skills(Some(SkillKind::Work)).await?;
        let zone = zone_ext_packages().await;
        let reports: Vec<Value> = skills
            .iter()
            .map(|s| {
                json!({
                    "name": s.name,
                    "scope": s.scope,
                    "enabled": s.enabled,
                    "off": s.why_off(),
                    "requires": s.requires,
                    "platforms": s.platforms,
                    "commands": libopendan::skills::command_sources(&s.commands, &zone),
                })
            })
            .collect();
        Ok(json!({"skills": reports}))
    }

    /// The package of a call: a staged skill PIKG this service reads itself (`pikg`), a draft on the AgentRoot
    /// (`draft`), or one sent whole (`package`: a directory or a catalog entry, never a PIKG's facts).
    async fn skill_package(&self, agent: &dyn AgentStateClient, params: &Value, caller: &SkillCaller<'_>) -> Result<(SkillPackage, Option<String>), OpenDanError> {
        if let Some(slug) = text_param(params, "draft")?.filter(|s| !s.is_empty()) {
            return Ok((libopendan::skills::read_draft(&skills_root(agent)?, &slug)?, Some(slug)));
        }
        if let Some(pikg) = PikgRef::of(params)? {
            if !caller.admin {
                return Err(OpenDanError::Forbidden(format!(
                    "[install:admin_required] {} is not a Zone administrator; only an administrator, or their Agent, installs a skill package on an Agent of theirs (a draft of the Agent's own is the owner's)",
                    caller.owner()
                )));
            }
            let source: PikgSourceRecord = match params.get("source") {
                None | Some(Value::Null) => PikgSourceRecord::default(),
                Some(v) => serde_json::from_value(v.clone()).map_err(|e| OpenDanError::InvalidArgument(format!("param `source`: {e}")))?,
            };
            let actor = if caller.agent.is_some() { PikgActorKind::Agent } else { PikgActorKind::Admin };
            let package = crate::skill_packages::read(self.pikgs.as_ref(), self.signers.as_ref(), &pikg, source, caller.user, actor).await?;
            return Ok((package, None));
        }
        let package = serde_json::from_value(params.get("package").cloned().unwrap_or(Value::Null))
            .map_err(|e| OpenDanError::InvalidArgument(format!("param `package`: {e}")))?;
        Ok((package, None))
    }

    async fn plan_of(
        agent: &dyn AgentStateClient,
        package: &SkillPackage,
        draft: Option<&str>,
    ) -> Result<libopendan::skills::InstallPlan, OpenDanError> {
        let root = skills_root(agent)?;
        let mut plan = libopendan::skills::plan(&root, package)?;
        // What the agent wrote about its own draft is part of what the owner reads before saying yes.
        if let Some(slug) = draft {
            let meta: Value = fsutil::read_json_opt(&root.join(libopendan::skills::DRAFTS_DIR).join(slug).join(libopendan::skills::DRAFT_META))?.unwrap_or(Value::Null);
            if let Some(risk) = meta.get("risk").and_then(Value::as_str).filter(|r| !r.trim().is_empty()) {
                plan.risk.findings.push(libopendan::skills::SkillFinding {
                    code: "author_note".into(),
                    level: "low".into(),
                    place: slug.to_string(),
                    note: risk.trim().to_string(),
                });
            }
        }
        Ok(plan)
    }

    /// `skills.install_plan`: what installing a package (a staged skill PIKG, a draft, or one sent whole) would do,
    /// what a reader should know before saying yes, the version rule's answer and the package's levels, and the
    /// extension package each command of its manuals comes from (`command_sources`). Nothing is written. A skill PIKG is read for a Zone administrator (or their Agent) only. Asked by an Agent, what keeps it
    /// from installing the package itself is a blocker (rule A: `password_required`, `session_not_allowed`,
    /// `admin_required`): the owner installs it.
    pub async fn skills_install_plan(&self, agent: &dyn AgentStateClient, params: &Value, caller: &SkillCaller<'_>) -> Result<Value, OpenDanError> {
        let (package, draft) = self.skill_package(agent, params, caller).await?;
        let mut plan = Self::plan_of(agent, &package, draft.as_deref()).await?;
        if let Err(refusal) = caller.agent_may(package.pikg.as_ref().map(|f| f.trust.risk_level), &format!("installing {} {}", plan.identity, plan.version)) {
            let refusal = crate::skill_packages::with_signing_hint(refusal, package.pikg.as_ref().map(|f| &f.trust));
            plan.blockers.push(refusal.blocker(&plan.identity));
        }
        let zone = zone_ext_packages().await;
        let command_sources: Vec<Value> = plan
            .skills
            .iter()
            .filter(|s| s.meta.kind == SkillKind::Work)
            .map(|s| json!({"name": s.meta.name, "commands": libopendan::skills::command_sources(&s.meta.commands, &zone)}))
            .collect();
        let mut out = serde_json::to_value(&plan).map_err(|e| OpenDanError::Other(e.to_string()))?;
        out["command_sources"] = json!(command_sources);
        Ok(out)
    }

    /// `skills.install` (the owner; a skill PIKG also a Zone administrator, or a read-write Agent of theirs when its
    /// risk level is not high — rule A): install what the plan said. Installing is copying the package's text files
    /// onto the AgentRoot; new sessions take the skills from then on. A draft is gone once it is installed.
    pub async fn skills_install(&self, agent: &dyn AgentStateClient, params: &Value, caller: &SkillCaller<'_>) -> Result<Value, OpenDanError> {
        let (package, draft) = self.skill_package(agent, params, caller).await?;
        caller
            .agent_may(package.pikg.as_ref().map(|f| f.trust.risk_level), &format!("installing {} {}", package.identity(), package.version))
            .map_err(|r| crate::skill_packages::with_signing_hint(r, package.pikg.as_ref().map(|f| &f.trust)).error())?;
        let root = skills_root(agent)?;
        let plan = Self::plan_of(agent, &package, draft.as_deref()).await?;
        let given = text_param(params, "plan_digest")?.unwrap_or_default();
        if given != plan.plan_digest {
            return Err(OpenDanError::InvalidArgument(format!(
                "plan_digest `{given}` is not the plan of this package ({}): ask for the plan again (`skills.install_plan`) and confirm what it says",
                plan.plan_digest
            )));
        }
        let replace = params.get("replace").and_then(Value::as_bool).unwrap_or(false);
        let accepted = libopendan::skills::Accepted {
            level: plan.risk.level.clone(),
            plan_digest: plan.plan_digest.clone(),
            acting_agent: caller.agent.as_ref().map(|a| a.did.clone()),
        };
        // The record names the person who confirmed (rule 3), not the App session they used, and the Agent that acted
        // for them.
        let report = libopendan::skills::install(&root, &package, replace, caller.owner(), Some(&accepted))?;
        log::info!(
            "skills: {} {} ({}) installed by {}, risk {}: {}{}",
            report.identity,
            report.version,
            report.digest,
            caller.by(),
            plan.risk.level,
            report.skills.iter().map(|s| format!("{}:{}", s.kind.as_str(), s.name)).collect::<Vec<_>>().join(", "),
            if report.removed.is_empty() { String::new() } else { format!("; removed {}", report.removed.join(", ")) }
        );
        if let Some(slug) = &draft {
            libopendan::skills::discard_draft(&root, slug, caller.who, true)?;
        }
        let restored = self.restore(&root, report.removed.iter().filter_map(|k| k.split_once(':')).filter_map(|(kind, name)| Some((SkillKind::parse(kind)?, name))));
        let mut out = serde_json::to_value(&report).map_err(|e| OpenDanError::Other(e.to_string()))?;
        out["plan"] = json!(plan);
        if !restored.is_empty() {
            out["restored"] = json!(restored);
        }
        Ok(out)
    }

    /// `skills.remove` (the owner; a read-write Agent of a Zone administrator when what it removes came from a skill
    /// PIKG whose recorded risk level is not high — rule A): one installed skill (`kind`, `name`), or every skill a
    /// package installed (`app_id`: the AppId of a skill PIKG; for a directory or a draft, its package name). An agent
    /// package's skill a removed one had taken the place of comes back.
    pub async fn skills_remove(&self, agent: &dyn AgentStateClient, params: &Value, caller: &SkillCaller<'_>) -> Result<Value, OpenDanError> {
        let root = skills_root(agent)?;
        let who = caller.by();
        if let Some(app_id) = text_param(params, "app_id")?.filter(|s| !s.is_empty()) {
            if caller.agent.is_some() {
                let what = format!("removing {app_id}");
                let risk = recorded_risk(&root, |_, r| r.identity() == app_id, &what)?;
                caller.agent_may(risk, &what).map_err(|r| r.error())?;
            }
            let removed = libopendan::skills::remove_package(&root, &app_id, who)?;
            log::info!("skills: package {app_id} removed by {who}: {}", removed.iter().map(|s| format!("{}:{}", s.kind.as_str(), s.name)).collect::<Vec<_>>().join(", "));
            let restored = self.restore(&root, removed.iter().map(|s| (s.kind, s.name.as_str())));
            return Ok(json!({ "app_id": app_id, "removed": removed, "restored": restored }));
        }
        let (kind, name) = skill_ref(params)?;
        if caller.agent.is_some() {
            let id = libopendan::skills::key(kind, &name);
            let what = format!("removing {id}");
            let risk = recorded_risk(&root, |k, _| k == id, &what)?;
            caller.agent_may(risk, &what).map_err(|r| r.error())?;
        }
        let removed = libopendan::skills::remove(&root, kind, &name, who)?;
        log::info!("skills: {}:{name} removed by {who}", kind.as_str());
        let restored = self.restore(&root, [(kind, name.as_str())]);
        let mut out = json!(removed);
        if !restored.is_empty() {
            out["restored"] = json!(restored);
        }
        Ok(out)
    }

    /// The agent package's own skills put back in place of removed ones (`<kind>:<name>`), by the Loader's rootfs.
    fn restore<'a>(&self, root: &std::path::Path, removed: impl IntoIterator<Item = (SkillKind, &'a str)>) -> Vec<String> {
        removed
            .into_iter()
            .filter_map(|(kind, name)| match crate::rootfs::restore_builtin_skill(root, kind, name) {
                Ok(true) => Some(libopendan::skills::key(kind, name)),
                Ok(false) => None,
                Err(e) => {
                    log::warn!("skills: the agent package's {}:{name} was not restored: {e}", kind.as_str());
                    None
                }
            })
            .collect()
    }

    /// The owner's other skill methods, all on the AgentRoot files.
    pub async fn skills_call(&self, agent: &dyn AgentStateClient, method: &str, params: &Value, who: &str) -> Result<Value, OpenDanError> {
        use libopendan::skills;
        let root = skills_root(agent)?;
        let out = |v: Value| Ok(v);
        match method {
            "skills.state" => out(json!(skills::load_state(&root)?)),
            "skills.ui_get" => out(json!(skills::ui_skills(&root)?)),
            "skills.ui_set" => {
                let names: Option<Vec<String>> = serde_json::from_value(params.get("names").cloned().unwrap_or(Value::Null))
                    .map_err(|e| OpenDanError::InvalidArgument(format!("param `names`: {e}")))?;
                out(json!(skills::set_ui_skills(&root, names, who)?))
            }
            "skills.set_enabled" => {
                let (kind, name) = skill_ref(params)?;
                let enabled = params.get("enabled").and_then(Value::as_bool).ok_or_else(|| OpenDanError::InvalidArgument("param `enabled` is true | false".into()))?;
                let reason = text_param(params, "reason")?;
                out(json!(skills::set_enabled(&root, kind, &name, enabled, reason.as_deref(), who)?))
            }
            "skills.self_improve_set" => {
                let duty = required(params, "duty")?;
                let enabled = params.get("enabled").and_then(Value::as_bool).ok_or_else(|| OpenDanError::InvalidArgument("param `enabled` is true | false".into()))?;
                let state = skills::set_duty(&root, &duty, enabled, who)?;
                log::info!("skills: self improvement duty {duty} switched {} by {who}", if enabled { "on" } else { "off" });
                out(json!({ "self_improve": state.self_improve }))
            }
            "skills.drafts" => out(json!(skills::list_drafts(&root)?)),
            "skills.draft_file" => {
                let slug = required(params, "slug")?;
                let file = required(params, "file")?;
                out(json!({ "text": skills::read_draft_file(&root, &slug, &file)? }))
            }
            "skills.draft_discard" => {
                let slug = required(params, "slug")?;
                skills::discard_draft(&root, &slug, who, false)?;
                out(json!({ "discarded": slug }))
            }
            other => Err(OpenDanError::InvalidArgument(format!("unknown method `{other}`"))),
        }
    }

    /// `skills.import` (owner): keep the text where a work session can read it. The session that turns it into a draft
    /// is the caller's to start.
    pub fn skills_import_inbox(&self, agent: &dyn AgentStateClient, params: &Value) -> Result<SkillImport, OpenDanError> {
        const MAX_SOURCE_BYTES: usize = 512 * 1024;
        let text = params.get("text").and_then(Value::as_str).unwrap_or_default();
        if text.trim().is_empty() {
            return Err(OpenDanError::InvalidArgument("param `text` is the text to turn into skills".into()));
        }
        if text.len() > MAX_SOURCE_BYTES {
            return Err(OpenDanError::InvalidArgument(format!("the text is larger than {} KiB: split it", MAX_SOURCE_BYTES / 1024)));
        }
        let name = text_param(params, "name")?.filter(|n| !n.is_empty());
        if let Some(name) = &name {
            libopendan::ids::validate_session_id(name).map_err(|_| OpenDanError::InvalidArgument(format!("bad skill name `{name}`")))?;
        }
        let scope = text_param(params, "scope")?.filter(|s| !s.is_empty());
        if let Some(scope) = &scope {
            if !["work", "ui", "plan"].contains(&scope.as_str()) {
                return Err(OpenDanError::InvalidArgument(format!("scope `{scope}` is not work | ui | plan")));
            }
        }
        let id = libopendan::ids::new_runner_id();
        let inbox = format!("{}/.inbox/{id}/source.md", libopendan::skills::DRAFTS_DIR);
        fsutil::atomic_replace(&skills_root(agent)?.join(&inbox), text.as_bytes())?;
        Ok(SkillImport {
            inbox,
            name,
            scope,
            source: text_param(params, "source")?.filter(|s| !s.is_empty()),
            runtime_id: text_param(params, "runtime_id")?.filter(|s| !s.is_empty()),
        })
    }

    pub async fn workspaces(&self, agent: &dyn AgentStateClient) -> Result<Value, OpenDanError> {
        let records = agent.workspaces().query(&WorkspaceQuery::default()).await?;
        Ok(json!(records.into_iter().map(|record| json!({
            "version": record.version,
            "runtime_host": record.runtime_host,
            "workspace_id": record.workspace_id,
            "name": record.name,
            "description": record.description,
            "url": record.url,
            "location": record.location,
            "usage": record.usage,
            "lifecycle": record.lifecycle,
            "availability": record.availability,
            "revision": record.revision,
            "location_revision": record.location_revision,
            "updated_at_ms": record.updated_at_ms,
            "checked_at_ms": record.checked_at_ms,
            "source_session": record.source_session,
            "conflict": record.conflict,
            "last_error": record.last_error,
        })).collect::<Vec<_>>()))
    }
}

/// A text the owner handed in to be made into skills.
pub struct SkillImport {
    /// AgentRoot-relative path of the text.
    pub inbox: String,
    pub name: Option<String>,
    pub scope: Option<String>,
    pub source: Option<String>,
    pub runtime_id: Option<String>,
}

impl SkillImport {
    /// The first message of the work that writes the draft.
    pub fn message(&self) -> String {
        let mut text = format!("Turn the text at $OPENDAN_AGENT_ROOT/{} into skill drafts for the owner to install.", self.inbox);
        if let Some(source) = &self.source {
            text.push_str(&format!("\nIt came from: {source}."));
        }
        if let Some(name) = &self.name {
            text.push_str(&format!("\nThe owner asks for the name `{name}` (the draft slug, and the skill's name when it becomes one skill)."));
        }
        if let Some(scope) = &self.scope {
            text.push_str(&format!("\nThe owner asks for a {scope} skill; say so in draft.json if the text does not fit that."));
        }
        if let Some(runtime_id) = &self.runtime_id {
            text.push_str(&format!("\nVerify its commands on runtime `{runtime_id}` (`agent-session run --runtime {runtime_id} -- command -v <cmd>`): the skill is for that machine."));
        }
        text
    }
}

fn skills_root(agent: &dyn AgentStateClient) -> Result<std::path::PathBuf, OpenDanError> {
    agent
        .agent_root()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| OpenDanError::InvalidArgument("skills are managed where the AgentRoot is".into()))
}

fn required(params: &Value, name: &str) -> Result<String, OpenDanError> {
    text_param(params, name)?.filter(|v| !v.is_empty()).ok_or_else(|| OpenDanError::InvalidArgument(format!("param `{name}` is required")))
}

fn skill_ref(params: &Value) -> Result<(SkillKind, String), OpenDanError> {
    let kind = match params.get("kind") {
        None | Some(Value::Null) => SkillKind::Work,
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| OpenDanError::InvalidArgument("param `kind` is work | plan | goal".into()))?,
    };
    Ok((kind, required(params, "name")?))
}

/// The Zone's extension packages, from control-panel's `ext_tools.status`: what each provides (its newest catalog
/// entry) and which are installed (enabled in the desired state, or active on a node: a package only the seed installed
/// has no desired record). Empty outside a Zone or when it does not answer: the packages go unnamed, nothing else.
async fn zone_ext_packages() -> libopendan::skills::ZoneExtPackages {
    let answer = async {
        let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        let client = runtime.get_zone_service_krpc_client("control-panel").await.map_err(|e| e.to_string())?;
        client.call("ext_tools.status", json!({})).await.map_err(|e| e.to_string())
    }
    .await;
    match answer {
        Ok(status) => ext_packages_of(&status),
        Err(error) => {
            log::warn!("extension package catalog unavailable: {error}");
            Default::default()
        }
    }
}

/// [`zone_ext_packages`] of one `ext_tools.status` answer. Pure.
fn ext_packages_of(status: &Value) -> libopendan::skills::ZoneExtPackages {
    let mut zone = libopendan::skills::ZoneExtPackages::default();
    for package in status["packages"].as_array().into_iter().flatten() {
        let Some(id) = package["id"].as_str() else { continue };
        if let Ok(entry) = serde_json::from_value::<buckyos_api::ExtToolsCatalogEntry>(package["latest"].clone()) {
            zone.provides.insert(id.to_string(), entry.manifest.provides.iter().map(|p| p.command.clone()).collect());
        }
        let enabled = package["desired"]["enabled"].as_bool() == Some(true);
        let active = package["nodes"].as_object().is_some_and(|nodes| nodes.values().any(|n| n["stage"] == "active"));
        if enabled || active {
            zone.installed.insert(id.to_string());
        }
    }
    zone
}

/// Switch a device runtime on for this agent through the control panel,
/// which refuses while another agent of the owner has it on.
async fn enable_through_control_panel(runtime_id: &str) -> Result<(), OpenDanError> {
    let failed = |e: String| OpenDanError::Bind(format!("runtime `{runtime_id}` was not switched on: {e}"));
    let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| failed(e.to_string()))?;
    let client = runtime.get_zone_service_krpc_client("control-panel").await.map_err(|e| failed(e.to_string()))?;
    client
        .call("agent.runtime_enable", json!({ "runtime_id": runtime_id }))
        .await
        .map(|_| ())
        .map_err(|e| failed(e.to_string()))
}

const TELEGRAM: &str = "telegram";

/// The agent as the control panel names it (`agent_id` of its `agent.*` methods).
fn panel_agent_id(agent: &dyn AgentStateClient) -> Result<String, OpenDanError> {
    parse_did(agent.agent_did())
        .ok()
        .and_then(|did| AgentId::from_agent_did(&did).ok())
        .map(|id| id.to_string())
        .ok_or_else(|| OpenDanError::InvalidArgument(format!("{} has no message channel: it is not an Agent of a zone", agent.agent_did())))
}

fn telegram_param(params: &Value) -> Result<&'static str, OpenDanError> {
    match required(params, "platform")?.as_str() {
        TELEGRAM => Ok(TELEGRAM),
        other => Err(OpenDanError::InvalidArgument(format!("platform `{other}`: only telegram is supported"))),
    }
}

/// A call to the control panel with this agent's own session. Its reasons keep their code (`owner_identity_missing:
/// …`), which the WebUI words for the owner.
async fn control_panel(method: &str, params: Value) -> Result<Value, OpenDanError> {
    let failed = |e: String| OpenDanError::Other(format!("control panel {method}: {e}"));
    let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| failed(e.to_string()))?;
    let client = runtime.get_zone_service_krpc_client("control-panel").await.map_err(|e| failed(e.to_string()))?;
    client.call(method, params).await.map_err(|e| failed(e.to_string()))
}

/// Whether this runtime is a read-only Agent's, as its AgentSpec says: such a runtime does not write the agent's
/// profile, its owner asks the control panel (`agent.profile.set`). False when it cannot be told.
async fn runtime_read_only() -> bool {
    let Ok(runtime) = buckyos_api::get_buckyos_api_runtime() else { return false };
    let Ok(instance) = runtime.get_app_instance_id() else { return false };
    let Ok(client) = runtime.get_system_config_client().await else { return false };
    matches!(load_agent_permission_mode(client.as_ref(), &instance).await, Ok(Some(AgentPermissionMode::ReadOnly)))
}

/// Whether the owner's profile (`users/<owner>/profile`, its system contact) names a Telegram account.
async fn owner_has_telegram(owner: &str) -> Result<bool, OpenDanError> {
    let failed = |e: String| OpenDanError::Other(format!("owner profile: {e}"));
    let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| failed(e.to_string()))?;
    let client = runtime.get_system_config_client().await.map_err(|e| failed(e.to_string()))?;
    match client.get(&format!("users/{owner}/profile")).await {
        Ok(v) => Ok(has_telegram_account(&serde_json::from_str(&v.value).map_err(|e| failed(e.to_string()))?)),
        Err(buckyos_api::SystemConfigError::KeyNotFound(_)) => Ok(false),
        Err(e) => Err(failed(e.to_string())),
    }
}

fn has_telegram_account(profile: &Value) -> bool {
    serde_json::from_value::<buckyos_api::UserContactSettings>(profile["private_extra"]["system_contact"].clone())
        .is_ok_and(|contact| {
            contact.bindings.iter().any(|b| {
                let account = b.account_id.trim();
                b.platform == TELEGRAM && !account.strip_prefix("user:").unwrap_or(account).trim().is_empty()
            })
        })
}

/// The channel of an `agent.get` entry (whose tunnels never carry the token). `read_only`: the agent's own session may
/// not change it; the owner's session asks the control panel itself.
fn tunnel_view(agent_id: &str, entry: &Value, owner_identity: bool) -> Value {
    let bot = entry["settings"]["msg_tunnels"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|t| t["platform"] == TELEGRAM)
        .and_then(|t| t["bot_account_id"].as_str());
    json!({
        "agent_id": agent_id,
        "platform": TELEGRAM,
        "bot_account_id": bot,
        "state": entry["install"]["tunnel_state"].as_str().unwrap_or("none"),
        "owner_identity": owner_identity,
        "read_only": entry["permission_mode"] == "read_only",
    })
}

/// Where the home page reads its agent root from (for re-projection).
pub fn agent_root_of(agent: &dyn AgentStateClient) -> Option<std::path::PathBuf> {
    agent.agent_root().map(|p| p.to_path_buf())
}

fn apply_profile(profile: &mut AgentProfile, params: &Value) -> Result<(), OpenDanError> {
    let invalid = |m: String| Err(OpenDanError::InvalidArgument(m));
    let name = text_param(params, "display_name")?;
    let bio = text_param(params, "bio")?;
    let avatar = text_param(params, "avatar")?;
    if name.as_ref().is_some_and(|n| n.chars().count() > MAX_NAME_CHARS) {
        return invalid(format!("display_name is longer than {MAX_NAME_CHARS} characters"));
    }
    if bio.as_ref().is_some_and(|b| b.chars().count() > MAX_BIO_CHARS) {
        return invalid(format!("bio is longer than {MAX_BIO_CHARS} characters"));
    }
    if let Some(avatar) = &avatar {
        if avatar.len() > MAX_AVATAR_BYTES {
            return invalid(format!("avatar is larger than {} KiB", MAX_AVATAR_BYTES / 1024));
        }
        if !avatar.is_empty() && !avatar.starts_with("data:image/") {
            return invalid("avatar is an image data URL".to_string());
        }
    }
    for (field, value) in [
        (&mut profile.display_name, name),
        (&mut profile.bio, bio),
        (&mut profile.avatar, avatar),
    ] {
        if let Some(v) = value {
            *field = Some(v).filter(|s| !s.is_empty());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::LocalRecords;

    #[test]
    fn a_package_is_installed_by_the_zone_or_by_a_node() {
        let latest = |id: &str, commands: &[&str]| {
            json!({
                "manifest": {
                    "schema": buckyos_api::EXT_TOOLS_MANIFEST_SCHEMA, "id": id, "version": "1.0.0", "platforms": ["linux-x86_64"],
                    "provides": commands.iter().map(|c| json!({"command": c, "version_probe": format!("{c} --version")})).collect::<Vec<_>>(),
                },
                "pikg_digest": "sha256:00", "content_id": "", "app_id": "",
            })
        };
        let status = json!({"packages": [
            // Only the seed installed it: no desired record, active on a node.
            {"id": "ext-core", "latest": latest("ext-core", &["ffmpeg"]), "desired": null, "nodes": {"ood1": {"stage": "active"}}},
            {"id": "ext-docs", "latest": latest("ext-docs", &["pandoc"]), "desired": {"enabled": true}, "nodes": null},
            {"id": "ext-blender", "latest": latest("ext-blender", &["blender"]), "desired": null, "nodes": {"ood1": {"stage": "failed"}}},
        ]});
        let zone = ext_packages_of(&status);
        assert_eq!(zone.installed.iter().map(String::as_str).collect::<Vec<_>>(), vec!["ext-core", "ext-docs"]);
        assert!(zone.provides["ext-blender"].contains("blender"));
    }

    #[tokio::test]
    async fn profile_edits_are_checked_and_kept() {
        let records = Arc::new(LocalRecords::memory());
        let home = Home::new(records.clone(), Some("did:bns:bob".into()), None);
        home.set_profile(&json!({ "display_name": " J ", "bio": "hello", "avatar": "data:image/png;base64,AA==" }))
            .await
            .unwrap();
        let stored = records::profile(records.as_ref()).await.unwrap();
        assert_eq!(stored.display_name.as_deref(), Some("J"));
        assert_eq!(stored.bio.as_deref(), Some("hello"));

        // Absent fields stay; an empty string clears one.
        home.set_profile(&json!({ "display_name": "" })).await.unwrap();
        let stored = records::profile(records.as_ref()).await.unwrap();
        assert!(stored.display_name.is_none() && stored.avatar.is_some());

        for bad in [
            json!({ "avatar": "javascript:alert(1)" }),
            json!({ "avatar": "https://example.com/a.png" }),
            json!({ "display_name": "x".repeat(65) }),
            json!({ "bio": 1 }),
            json!({ "avatar": format!("data:image/png;base64,{}", "A".repeat(MAX_AVATAR_BYTES)) }),
        ] {
            assert!(matches!(home.set_profile(&bad).await, Err(OpenDanError::InvalidArgument(_))), "{bad}");
        }
        assert_eq!(records::profile(records.as_ref()).await.unwrap(), stored, "a refused edit changes nothing");
    }

    #[test]
    fn the_channel_is_read_from_the_control_panel_entry_without_its_token() {
        let entry = json!({
            "owner_user_id": "bob",
            "permission_mode": "read_only",
            "settings": { "msg_tunnels": [{ "platform": "telegram", "bot_account_id": "7012345678", "bot_token": "1:secret" }] },
            "install": { "tunnel_state": "bound" },
        });
        let view = tunnel_view("jarvis-bob", &entry, true);
        assert_eq!(
            view,
            json!({
                "agent_id": "jarvis-bob",
                "platform": "telegram",
                "bot_account_id": "7012345678",
                "state": "bound",
                "owner_identity": true,
                "read_only": true,
            })
        );
        let unbound = tunnel_view("jarvis-bob", &json!({ "permission_mode": "read_write", "settings": { "msg_tunnels": [] } }), false);
        assert_eq!(unbound["bot_account_id"], Value::Null);
        assert_eq!(unbound["state"], "none");
        assert_eq!(unbound["read_only"], false);

        assert_eq!(telegram_param(&json!({ "platform": "telegram" })).unwrap(), "telegram");
        for bad in [json!({}), json!({ "platform": "lark" }), json!({ "platform": 1 })] {
            assert!(matches!(telegram_param(&bad), Err(OpenDanError::InvalidArgument(_))), "{bad}");
        }
    }

    #[test]
    fn the_owner_identity_is_a_telegram_account_in_the_system_contact() {
        let profile = |bindings: Value| json!({ "private_extra": { "system_contact": { "bindings": bindings } } });
        assert!(has_telegram_account(&profile(json!([{ "platform": "telegram", "account_id": "42" }]))));
        assert!(has_telegram_account(&profile(json!([{ "platform": "telegram", "account_id": "user:42" }]))));
        assert!(!has_telegram_account(&profile(json!([{ "platform": "telegram", "account_id": " user: " }]))));
        assert!(!has_telegram_account(&profile(json!([{ "platform": "lark", "account_id": "42" }]))));
        assert!(!has_telegram_account(&json!({ "private_extra": {} })));
        assert!(!has_telegram_account(&json!({})));
    }
}

/// Rule A for skill packages, as the Agent service applies it once a caller is admitted (`service::permission_tests`
/// has the gate): the owner, or a read-write Agent of theirs acting for them, on itself or on another of their Agents.
#[cfg(test)]
mod skill_packages_by_agents {
    use super::*;
    use crate::records::LocalRecords;
    use crate::skill_packages::test_pikgs::{digest, sample, signed_sample, FixedSigners, LocalPikgs, STAGED};
    use buckyos_api::pikg_trust::{SignerDirectory, ZoneAgentSigner};
    use buckyos_api::pikg_trust::PikgRiskLevel;
    use libopendan::FsAgentStateClient;

    const OWNER: &str = "alice";
    const ITSELF: &str = "did:web:jarvis.test.buckyos.io";
    const HELPER: &str = "did:web:helper.test.buckyos.io";
    const APP_ID: &str = "hello-skills.devtest.bns.did";

    /// The Agent whose skills change: its AgentRoot and its service's home.
    struct Target {
        _dir: tempfile::TempDir,
        agent: FsAgentStateClient,
        home: Home,
    }

    fn target(did: &str) -> Target {
        let dir = tempfile::tempdir().unwrap();
        let agent = FsAgentStateClient::open(dir.path().join("agent"), did, None, None).unwrap();
        let home = Home::new(Arc::new(LocalRecords::memory()), None, None).with_pikgs(Arc::new(LocalPikgs(sample())));
        Target { _dir: dir, agent, home }
    }

    /// A target whose staged package is the sample signed by `signer`, an Agent of alice's whose key the Zone knows.
    async fn target_with_signed(did: &str, signer: &str) -> (Target, Value) {
        let mut t = target(did);
        let (pem, jwk) = name_lib::generate_ed25519_key_pair();
        let (path, signed_digest) = signed_sample(t._dir.path(), signer, &pem).await;
        let agents = vec![ZoneAgentSigner { did: signer.to_string(), owner_user_id: OWNER.to_string(), public_key: jwk["x"].as_str().unwrap().to_string() }];
        t.home = Home::new(Arc::new(LocalRecords::memory()), None, None)
            .with_pikgs(Arc::new(LocalPikgs(path)))
            .with_signers(Arc::new(FixedSigners(SignerDirectory { agents, ..Default::default() })));
        let params = json!({ "pikg": { "content_obj_id": STAGED, "pikg_digest": signed_digest }, "source": { "kind": "zone_file" } });
        (t, params)
    }

    fn root(t: &Target) -> std::path::PathBuf {
        skills_root(&t.agent).unwrap()
    }

    /// The staged sample, unsigned: medium from a Zone file, high from a message.
    fn staged(source: &str) -> Value {
        json!({ "pikg": { "content_obj_id": STAGED, "pikg_digest": digest() }, "source": { "kind": source } })
    }

    fn directory() -> Value {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/skills_pikg_sample/skills");
        json!({ "package": libopendan::skills::read_package_dir(&dir, "hello-dir", "").unwrap() })
    }

    fn owner(admin: bool) -> SkillCaller<'static> {
        SkillCaller { who: "app:control-panel@alice", user: Some(OWNER), admin, agent: None }
    }

    fn agent(did: &str, read_only: bool, owner_admin: bool) -> SkillCaller<'static> {
        SkillCaller { who: "app:agent@alice", user: Some(OWNER), admin: owner_admin, agent: Some(ActingAgent { did: did.into(), read_only }) }
    }

    async fn plan(t: &Target, params: &Value, caller: &SkillCaller<'_>) -> Result<Value, OpenDanError> {
        t.home.skills_install_plan(&t.agent, params, caller).await
    }

    /// Plan, then install what the plan said.
    async fn install(t: &Target, params: &Value, caller: &SkillCaller<'_>) -> Result<Value, OpenDanError> {
        let planned = plan(t, params, caller).await?;
        let mut params = params.clone();
        params["plan_digest"] = planned["plan_digest"].clone();
        t.home.skills_install(&t.agent, &params, caller).await
    }

    async fn remove(t: &Target, params: Value, caller: &SkillCaller<'_>) -> Result<Value, OpenDanError> {
        t.home.skills_remove(&t.agent, &params, caller).await
    }

    fn refused(result: Result<Value, OpenDanError>) -> String {
        match result {
            Err(OpenDanError::Forbidden(message)) => message,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn code(message: &str) -> &str {
        message.split_once("[install:").and_then(|(_, rest)| rest.split_once(']')).map(|(code, _)| code).unwrap_or_default()
    }

    fn blockers(plan: &Value) -> Vec<String> {
        plan["blockers"].as_array().into_iter().flatten().map(|b| b["code"].as_str().unwrap().to_string()).collect()
    }

    fn installed(t: &Target) -> Option<buckyos_api::pikg_trust::PikgInstallRecord> {
        let record = libopendan::skills::load_record(&root(t)).unwrap();
        record.installed.values().find_map(|r| r.pikg.clone())
    }

    fn last_audit_by(t: &Target) -> String {
        libopendan::skills::load_state(&root(t)).unwrap().audit.last().unwrap().by.clone()
    }

    #[tokio::test]
    async fn an_agent_installs_a_package_on_itself_unless_its_risk_is_high() {
        let t = target(ITSELF);
        let itself = agent(ITSELF, false, true);

        // High (unsigned, from a message): the plan says why, the install is refused and nothing is written.
        let high = plan(&t, &staged("message"), &itself).await.unwrap();
        assert_eq!(high["pikg"]["trust"]["risk_level"], "high");
        assert_eq!(blockers(&high), ["password_required"]);
        let message = refused(install(&t, &staged("message"), &itself).await);
        assert_eq!(code(&message), "password_required", "{message}");
        assert!(message.contains(OWNER) && message.contains("password"), "the Agent is told whom to hand it to: {message}");
        assert!(installed(&t).is_none());

        // Unsigned, from a Zone file as the Agent says: nobody here signed it, so for an Agent it counts as coming from
        // outside — high, and the Agent is told to sign what it wrote.
        let unsigned = plan(&t, &staged("zone_file"), &itself).await.unwrap();
        assert_eq!((unsigned["pikg"]["trust"]["risk_level"].as_str(), unsigned["pikg"]["trust"]["counted_as_outside"].as_bool()), (Some("high"), Some(true)));
        assert_eq!(blockers(&unsigned), ["password_required"]);
        let message = refused(install(&t, &staged("zone_file"), &itself).await);
        assert!(message.contains("buckyos pikg sign <pikg> --as-agent"), "{message}");
        assert!(installed(&t).is_none());
        // The owner's own session rates the same file medium, as before.
        let by_owner = plan(&t, &staged("zone_file"), &owner(true)).await.unwrap();
        assert_eq!(by_owner["pikg"]["trust"]["risk_level"], "medium");

        // Signed by an Agent of the Zone (the Agent signed what it wrote): self-signed, low; the Agent installs it for
        // its owner, and the record says both.
        let (t, signed) = target_with_signed(ITSELF, ITSELF).await;
        let low = plan(&t, &signed, &itself).await.unwrap();
        assert_eq!((low["pikg"]["trust"]["security_level"].as_str(), low["pikg"]["trust"]["risk_level"].as_str()), (Some("self_signed"), Some("low")), "{low}");
        assert!(blockers(&low).is_empty());
        install(&t, &signed, &itself).await.unwrap();
        let record = installed(&t).unwrap();
        assert_eq!((record.app_id.as_str(), record.risk_level), (APP_ID, PikgRiskLevel::Low));
        assert_eq!(record.signer_did.as_deref(), Some(ITSELF));
        assert_eq!(record.approved_by, OWNER, "the owner approves through their Agent");
        assert_eq!(record.acting_agent.as_deref(), Some(ITSELF));
        assert_eq!(last_audit_by(&t), ITSELF);

        // And removes it again: its recorded level is not high.
        let removed = remove(&t, json!({ "app_id": APP_ID }), &itself).await.unwrap();
        assert_eq!(removed["removed"].as_array().unwrap().len(), 2);
        assert!(installed(&t).is_none());
        assert_eq!(last_audit_by(&t), ITSELF);
    }

    #[tokio::test]
    async fn another_agent_of_the_owner_installs_onto_a_read_only_agent() {
        // What the target may do to the owner's files does not matter: its skills are its AgentRoot's.
        let (t, signed) = target_with_signed(ITSELF, HELPER).await;
        let helper = agent(HELPER, false, true);
        install(&t, &signed, &helper).await.unwrap();
        let record = installed(&t).unwrap();
        assert_eq!(record.acting_agent.as_deref(), Some(HELPER));
        assert_eq!(record.approved_by, OWNER);
        remove(&t, json!({ "kind": "work", "name": "hello" }), &helper).await.unwrap();
    }

    #[tokio::test]
    async fn a_read_only_agent_installs_and_removes_no_package() {
        let t = target(ITSELF);
        for read_only in [agent(ITSELF, true, true), agent(HELPER, true, true)] {
            let planned = plan(&t, &staged("zone_file"), &read_only).await.unwrap();
            assert_eq!(blockers(&planned), ["session_not_allowed"], "it may read the plan, which says why it cannot go on");
            let message = refused(install(&t, &staged("zone_file"), &read_only).await);
            assert_eq!(code(&message), "session_not_allowed", "{message}");
        }
        assert!(installed(&t).is_none());

        install(&t, &staged("zone_file"), &owner(true)).await.unwrap();
        for read_only in [agent(ITSELF, true, true), agent(HELPER, true, true)] {
            assert_eq!(code(&refused(remove(&t, json!({ "app_id": APP_ID }), &read_only).await)), "session_not_allowed");
            assert_eq!(code(&refused(remove(&t, json!({ "kind": "work", "name": "hello" }), &read_only).await)), "session_not_allowed");
        }
        assert!(installed(&t).is_some());
    }

    #[tokio::test]
    async fn an_agent_of_an_owner_who_is_no_administrator_is_refused() {
        let t = target(ITSELF);
        let message = refused(plan(&t, &staged("zone_file"), &agent(ITSELF, false, false)).await);
        assert_eq!(code(&message), "admin_required", "a package is not even read: {message}");
        assert_eq!(code(&refused(install(&t, &staged("zone_file"), &agent(ITSELF, false, false)).await)), "admin_required");

        install(&t, &staged("zone_file"), &owner(true)).await.unwrap();
        assert_eq!(code(&refused(remove(&t, json!({ "app_id": APP_ID }), &agent(HELPER, false, false)).await)), "admin_required");
        assert_eq!(code(&refused(plan(&t, &staged("zone_file"), &owner(false)).await)), "admin_required", "nor is the owner's own");
    }

    #[tokio::test]
    async fn the_owner_installs_what_an_agent_may_not() {
        // A high package, on an Agent whatever its permission mode: the owner confirmed it (installer dialog, CLI).
        let t = target(ITSELF);
        install(&t, &staged("message"), &owner(true)).await.unwrap();
        let record = installed(&t).unwrap();
        assert_eq!((record.risk_level, record.acting_agent.as_deref(), record.approved_by.as_str()), (PikgRiskLevel::High, None, OWNER));
        assert_eq!(last_audit_by(&t), OWNER);

        // Removing it is the owner's too: an Agent goes by the level recorded at install.
        let message = refused(remove(&t, json!({ "app_id": APP_ID }), &agent(ITSELF, false, true)).await);
        assert_eq!(code(&message), "password_required", "{message}");
        remove(&t, json!({ "app_id": APP_ID }), &owner(true)).await.unwrap();

        // A directory or a draft carries no package level: an Agent installs or removes none of it.
        assert_eq!(blockers(&plan(&t, &directory(), &agent(ITSELF, false, true)).await.unwrap()), ["password_required"]);
        assert_eq!(code(&refused(install(&t, &directory(), &agent(ITSELF, false, true)).await)), "password_required");
        install(&t, &directory(), &owner(false)).await.unwrap();
        assert_eq!(code(&refused(remove(&t, json!({ "app_id": "hello-dir" }), &agent(ITSELF, false, true)).await)), "password_required");
        assert!(matches!(remove(&t, json!({ "app_id": "nothing" }), &agent(ITSELF, false, true)).await, Err(OpenDanError::NotFound(_))));
    }
}
