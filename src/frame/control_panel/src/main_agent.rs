//! `user.main_agent.get|set` (notepads/spider-garden-split-todo.md K14): the user's main Agent, the one that hosts
//! the user's HomeStation Goal. The choice is `users/<user>/main_agent` (`{agent_id}`); without one, or once the
//! chosen Agent is gone, it is the user's earliest created read-write Agent (ties by `agent_id`). An Agent counts
//! while its install record is neither removed nor failed. The main Agent is read-write and is not deleted
//! (notepads/personal-agent-main-agent-home-ui-todo.md A1, A2).

use crate::agent_mgr::{get_typed, get_value, list_records, reason, AgentKv, ZoneKv};
use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use buckyos_api::{
    agent_spec_key, user_main_agent_key, AgentId, AgentInstallRecord, AgentInstallState, AgentPermissionMode,
    AgentSpec, AuthTarget, MainAgentChoice, MainAgentView, TokenPrincipalKind,
};
use buckyos_kit::KVAction;
use serde_json::{json, Value};
use std::collections::HashMap;

fn counts(record: &AgentInstallRecord) -> bool {
    !matches!(record.state, AgentInstallState::Removed | AgentInstallState::Failed)
}

fn view(record: &AgentInstallRecord, explicit: bool) -> MainAgentView {
    MainAgentView {
        agent_id: Some(record.agent_id.to_string()),
        did: Some(record.agent_id.agent_did().to_string()),
        explicit,
    }
}

async fn agents_of(kv: &dyn AgentKv, user_id: &str) -> Result<Vec<AgentInstallRecord>, RPCErrors> {
    Ok(list_records(kv, Some(user_id))
        .await?
        .into_iter()
        .map(|(_, record)| record)
        .filter(counts)
        .collect())
}

/// The permission mode is in the AgentSpec, or in the install record until the spec is written.
async fn read_write(kv: &dyn AgentKv, user_id: &str, record: &AgentInstallRecord) -> bool {
    let spec = get_value::<AgentSpec>(kv, &agent_spec_key(user_id, &record.agent_id)).await;
    spec.as_ref()
        .or(record.pending_spec.as_ref())
        .is_some_and(|spec| spec.permission_mode == AgentPermissionMode::ReadWrite)
}

pub(crate) async fn main_agent_of(kv: &dyn AgentKv, user_id: &str) -> Result<MainAgentView, RPCErrors> {
    let mut agents = agents_of(kv, user_id).await?;
    if let Some(chosen) = get_typed::<MainAgentChoice>(kv, &user_main_agent_key(user_id)).await? {
        if let Some(record) = agents.iter().find(|r| r.agent_id.as_str() == chosen.agent_id) {
            return Ok(view(record, true));
        }
    }
    agents.sort_by(|a, b| (a.created_at, a.agent_id.as_str()).cmp(&(b.created_at, b.agent_id.as_str())));
    for record in &agents {
        if read_write(kv, user_id, record).await {
            return Ok(view(record, false));
        }
    }
    Ok(MainAgentView::default())
}

/// `main_agent_read_only` when the main Agent would be read-only: `agent_id` is made `mode`, or (`None`) a new
/// Agent is created as `mode` for a user who has no main Agent, so it becomes the main Agent.
pub(crate) async fn require_writable_main(
    kv: &dyn AgentKv,
    user_id: &str,
    agent_id: Option<&AgentId>,
    mode: AgentPermissionMode,
) -> Result<(), RPCErrors> {
    if mode == AgentPermissionMode::ReadWrite
        || main_agent_of(kv, user_id).await?.agent_id.as_deref() != agent_id.map(AgentId::as_str)
    {
        return Ok(());
    }
    Err(reason(
        "main_agent_read_only",
        match agent_id {
            Some(agent_id) => format!(
                "{agent_id} is the main Agent of {user_id} and stays read-write: make another Agent the main Agent first"
            ),
            None => format!("{user_id} has no main Agent, so the new Agent becomes it and must be read-write"),
        },
    ))
}

/// `main_agent_undeletable` for the main Agent: another Agent is made the main Agent before it is deleted.
pub(crate) async fn require_not_main(kv: &dyn AgentKv, user_id: &str, agent_id: &AgentId) -> Result<(), RPCErrors> {
    if main_agent_of(kv, user_id).await?.agent_id.as_deref() == Some(agent_id.as_str()) {
        return Err(reason(
            "main_agent_undeletable",
            format!("{agent_id} is the main Agent of {user_id}: make another Agent the main Agent before deleting it"),
        ));
    }
    Ok(())
}

/// `agent_id: null` goes back to the default.
pub(crate) async fn set_main_agent(
    kv: &dyn AgentKv,
    user_id: &str,
    agent_id: Option<&AgentId>,
) -> Result<MainAgentView, RPCErrors> {
    let key = user_main_agent_key(user_id);
    let action = match agent_id {
        None => KVAction::Remove,
        Some(agent_id) => {
            let agents = agents_of(kv, user_id).await?;
            let Some(record) = agents.iter().find(|r| &r.agent_id == agent_id) else {
                return Err(reason("agent_not_found", format!("{agent_id} is not an Agent of {user_id}")));
            };
            if !read_write(kv, user_id, record).await {
                return Err(reason("main_agent_read_only", format!("{agent_id} is read-only: the main Agent is read-write")));
            }
            let raw = serde_json::to_string(&MainAgentChoice { agent_id: agent_id.to_string() })
                .map_err(|e| RPCErrors::ReasonError(e.to_string()))?;
            KVAction::Update(raw)
        }
    };
    if agent_id.is_some() || kv.get(&key).await?.is_some() {
        kv.exec_tx(HashMap::from([(key, action)]), None).await?;
    }
    main_agent_of(kv, user_id).await
}

/// Whose main Agent the caller may read (`write`: change): the user, an admin, and (reading) an Agent of the user.
pub(crate) async fn target_user(
    kv: &dyn AgentKv,
    principal: &RpcAuthPrincipal,
    requested: Option<&str>,
    write: bool,
) -> Result<String, RPCErrors> {
    let denied = || RPCErrors::NoPermission(format!("{} may not {} this main Agent", principal.username, if write { "change" } else { "read" }));
    match principal.principal_kind {
        TokenPrincipalKind::User => {
            let user = requested.unwrap_or(&principal.username).to_string();
            if user != principal.username && !principal.user_type.is_privileged() {
                return Err(denied());
            }
            Ok(user)
        }
        TokenPrincipalKind::App if !write => {
            let Ok(AuthTarget::App { app_instance_id }) = AuthTarget::from_canonical_key(&principal.authenticated_app_id) else {
                return Err(denied());
            };
            let owner = app_instance_id.owner_user_id();
            let Ok(agent_id) = AgentId::parse(app_instance_id.app_id().as_str()) else {
                return Err(denied());
            };
            if owner != principal.owner_user_id || requested.is_some_and(|user| user != owner) {
                return Err(denied());
            }
            if !agents_of(kv, owner).await?.iter().any(|r| r.agent_id == agent_id) {
                return Err(denied());
            }
            Ok(owner.to_string())
        }
        _ => Err(denied()),
    }
}

fn user_param(req: &RPCRequest) -> Result<Option<String>, RPCErrors> {
    match req.params.get("user_id") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(user)) if !user.trim().is_empty() => Ok(Some(user.trim().to_string())),
        Some(_) => Err(RPCErrors::ParseRequestError("user_id must be a user id".into())),
    }
}

impl ControlPanelServer {
    pub(crate) async fn handle_user_main_agent_get(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let kv = ZoneKv::connect().await?;
        let user = target_user(&kv, principal, user_param(&req)?.as_deref(), false).await?;
        let main = main_agent_of(&kv, &user).await?;
        Ok(RPCResponse::new(RPCResult::Success(json!(main)), req.seq))
    }

    pub(crate) async fn handle_user_main_agent_set(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = match req.params.get("agent_id") {
            None => return Err(RPCErrors::ParseRequestError("agent_id is required (null: back to the default)".into())),
            Some(Value::Null) => None,
            Some(Value::String(raw)) => Some(AgentId::parse(raw.trim()).map_err(|_| reason("agent_not_found", raw))?),
            Some(_) => return Err(RPCErrors::ParseRequestError("agent_id is an Agent id or null".into())),
        };
        let kv = ZoneKv::connect().await?;
        let user = target_user(&kv, principal, user_param(&req)?.as_deref(), true).await?;
        let main = set_main_agent(&kv, &user, agent_id.as_ref()).await?;
        Ok(RPCResponse::new(RPCResult::Success(json!(main)), req.seq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_mgr::new_agent_spec;
    use crate::exclusive_invite::tests::MemKv;
    use crate::PrincipalSession;
    use buckyos_api::{
        agent_install_record_key, AgentCreateStep, AgentTemplateSource, AppId, AppInstanceId, UserType,
        AGENT_SPEC_SCHEMA_VERSION,
    };
    use name_lib::DID;
    use ndn_lib::ObjId;

    const ZONE: &str = "test.buckyos.io";

    fn agent(name: &str) -> AgentId {
        AgentId::parse(format!("{name}.{ZONE}")).unwrap()
    }

    fn put_agent(kv: &MemKv, owner: &str, name: &str, created_at: u64, state: AgentInstallState) -> AgentId {
        put_agent_as(kv, owner, name, created_at, state, AgentPermissionMode::ReadWrite)
    }

    fn put_agent_as(
        kv: &MemKv,
        owner: &str,
        name: &str,
        created_at: u64,
        state: AgentInstallState,
        mode: AgentPermissionMode,
    ) -> AgentId {
        let id = agent(name);
        let (_, public_key) = name_lib::generate_ed25519_key_pair();
        let owner_did = DID::from_str(&format!("did:web:{owner}.{ZONE}")).unwrap();
        let spec = new_agent_spec(&id, owner, owner_did, serde_json::from_value(public_key).unwrap(), mode).unwrap();
        let record = AgentInstallRecord {
            schema_version: AGENT_SPEC_SCHEMA_VERSION,
            agent_id: id.clone(),
            agent_doc_object_id: ObjId::new_by_raw("agentdoc".to_string(), vec![1; 32]),
            target_app_instance_id: AppInstanceId::new(AppId::parse(id.as_str()).unwrap(), owner).unwrap(),
            service_name: "www".into(),
            generation: 1,
            state,
            step: AgentCreateStep::Done,
            last_error: None,
            idempotency_key: name.into(),
            request_fingerprint: name.into(),
            pending_spec: Some(spec),
            runtime_task_id: None,
            tunnel_state: Default::default(),
            template_id: "jarvis".into(),
            template_source: AgentTemplateSource::Bundled,
            template_app_did: DID::from_str("did:web:jarvis.buckyos.io").unwrap(),
            template_app_doc_object_id: ObjId::new_by_raw("appdoc".to_string(), vec![2; 32]),
            template_version: "0.1.0".into(),
            created_at,
            updated_at: created_at,
        };
        kv.put(&agent_install_record_key(owner, &id), &record);
        id
    }

    /// The spec is written (bound) with `mode`, as `agent.update {permission_mode}` leaves it.
    fn bind_as(kv: &MemKv, owner: &str, id: &AgentId, mode: AgentPermissionMode) {
        let key = agent_install_record_key(owner, id);
        let mut record: AgentInstallRecord = kv.read(&key);
        let mut spec = record.pending_spec.take().unwrap();
        spec.permission_mode = mode;
        kv.put(&agent_spec_key(owner, id), &spec);
        kv.put(&key, &record);
    }

    fn principal(user: &str, kind: TokenPrincipalKind, user_type: UserType, app: &str) -> RpcAuthPrincipal {
        RpcAuthPrincipal {
            username: user.into(),
            owner_user_id: user.into(),
            authenticated_app_id: app.into(),
            user_type,
            owner_did: format!("did:bns:{user}"),
            is_user_session: kind == TokenPrincipalKind::User,
            is_control_panel_session: false,
            principal_kind: kind,
            agent_permission_mode: None,
            session: PrincipalSession::default(),
        }
    }

    fn user(name: &str) -> RpcAuthPrincipal {
        principal(name, TokenPrincipalKind::User, UserType::User, "system:control-panel")
    }

    #[tokio::test]
    async fn the_default_is_the_earliest_agent_and_a_choice_lasts_while_it_exists() {
        let kv = MemKv::default();
        assert_eq!(main_agent_of(&kv, "alice").await.unwrap(), MainAgentView::default());
        let second = put_agent(&kv, "alice", "second", 200, AgentInstallState::Ready);
        let b = put_agent(&kv, "alice", "bbb", 100, AgentInstallState::Ready);
        let a = put_agent(&kv, "alice", "aaa", 100, AgentInstallState::Ready);
        put_agent(&kv, "alice", "early", 50, AgentInstallState::Failed);
        put_agent(&kv, "alice", "gone", 10, AgentInstallState::Removed);
        put_agent(&kv, "bob", "bobs", 1, AgentInstallState::Ready);
        let main = main_agent_of(&kv, "alice").await.unwrap();
        assert_eq!(main.agent_id.as_deref(), Some(a.as_str()), "the same time: by agent id");
        assert_eq!(main.did, Some(a.agent_did().to_string()));
        assert!(!main.explicit);

        let main = set_main_agent(&kv, "alice", Some(&second)).await.unwrap();
        assert_eq!((main.agent_id.as_deref(), main.explicit), (Some(second.as_str()), true));
        assert!(kv.has(&user_main_agent_key("alice")));
        for refused in [agent("bobs"), agent("gone"), agent("early"), agent("nobody")] {
            assert!(set_main_agent(&kv, "alice", Some(&refused)).await.is_err(), "{refused}");
        }
        // Deleted: the default again; null forgets the choice.
        put_agent(&kv, "alice", "second", 200, AgentInstallState::Removed);
        assert_eq!(main_agent_of(&kv, "alice").await.unwrap().agent_id.as_deref(), Some(a.as_str()));
        set_main_agent(&kv, "alice", Some(&b)).await.unwrap();
        let main = set_main_agent(&kv, "alice", None).await.unwrap();
        assert_eq!((main.agent_id.as_deref(), main.explicit), (Some(a.as_str()), false));
        assert!(!kv.has(&user_main_agent_key("alice")));
        set_main_agent(&kv, "carol", None).await.unwrap();
        kv.put(&user_main_agent_key("alice"), &json!({ "agent": b.as_str() }));
        assert!(main_agent_of(&kv, "alice").await.is_err(), "an unreadable choice is not taken for none");
    }

    #[tokio::test]
    async fn a_read_only_agent_is_never_the_main_agent() {
        let kv = MemKv::default();
        let reader = put_agent_as(&kv, "alice", "reader", 10, AgentInstallState::Provisioning, AgentPermissionMode::ReadOnly);
        assert_eq!(main_agent_of(&kv, "alice").await.unwrap(), MainAgentView::default());
        let first = put_agent(&kv, "alice", "first", 20, AgentInstallState::Ready);
        let second = put_agent(&kv, "alice", "second", 30, AgentInstallState::Ready);
        assert_eq!(main_agent_of(&kv, "alice").await.unwrap().agent_id.as_deref(), Some(first.as_str()));
        let refused = set_main_agent(&kv, "alice", Some(&reader)).await.unwrap_err().to_string();
        assert!(refused.contains("main_agent_read_only:"), "{refused}");
        assert!(!kv.has(&user_main_agent_key("alice")));

        // `second` is chosen, then the earliest one is made read-only: back to the default, it is skipped.
        set_main_agent(&kv, "alice", Some(&second)).await.unwrap();
        bind_as(&kv, "alice", &first, AgentPermissionMode::ReadOnly);
        let main = set_main_agent(&kv, "alice", None).await.unwrap();
        assert_eq!((main.agent_id.as_deref(), main.explicit), (Some(second.as_str()), false));
        let refused = set_main_agent(&kv, "alice", Some(&first)).await.unwrap_err().to_string();
        assert!(refused.contains("main_agent_read_only:"), "{refused}");
    }

    #[tokio::test]
    async fn the_user_an_admin_and_the_users_agents_may_read_it() {
        let kv = MemKv::default();
        let jarvis = put_agent(&kv, "alice", "jarvis", 1, AgentInstallState::Ready);
        put_agent(&kv, "bob", "bobs", 1, AgentInstallState::Ready);
        let alice = user("alice");
        let admin = principal("root", TokenPrincipalKind::User, UserType::Admin, "system:control-panel");
        let own_agent = principal("alice", TokenPrincipalKind::App, UserType::User, &format!("app:{}@alice", jarvis.as_str()));
        let bobs_agent = principal("bob", TokenPrincipalKind::App, UserType::Admin, &format!("app:{}@bob", agent("bobs").as_str()));
        let app = principal("alice", TokenPrincipalKind::App, UserType::User, "app:buckyos_filebrowser@alice");
        let device = principal("alice", TokenPrincipalKind::Device, UserType::User, "system:node");

        assert_eq!(target_user(&kv, &alice, None, false).await.unwrap(), "alice");
        assert_eq!(target_user(&kv, &alice, Some("alice"), true).await.unwrap(), "alice");
        assert!(target_user(&kv, &alice, Some("bob"), false).await.is_err());
        assert!(target_user(&kv, &user("bob"), Some("alice"), true).await.is_err());
        assert_eq!(target_user(&kv, &admin, Some("alice"), true).await.unwrap(), "alice");
        assert_eq!(target_user(&kv, &own_agent, None, false).await.unwrap(), "alice");
        assert_eq!(target_user(&kv, &own_agent, Some("alice"), false).await.unwrap(), "alice");
        // An Agent reads, never changes; only its own user's, even when that user is an admin.
        assert!(target_user(&kv, &own_agent, None, true).await.is_err());
        assert!(target_user(&kv, &bobs_agent, Some("alice"), false).await.is_err());
        for other in [&app, &device] {
            assert!(target_user(&kv, other, None, false).await.is_err());
        }
        // An Agent that was deleted is nobody's.
        put_agent(&kv, "alice", "jarvis", 1, AgentInstallState::Removed);
        assert!(target_user(&kv, &own_agent, None, false).await.is_err());
    }
}
