use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path};

use buckyos_api::{
    aiws_node_account_and_roots, aiws_node_profile_active, aiws_node_profile_id,
    get_buckyos_api_runtime,
    node_control::{lookup_os_user_by_uid, OsUser},
    node_settings_key, AgentId, AgentRuntimeTarget, ExecutorProfile, ExecutorSettings,
    NodeSettings, AIWS_NODE_PROFILE_OPS,
};
use buckyos_kit::KVAction;
use kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use name_lib::DeviceInfo;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agent_mgr::{get_value, load_agent_settings, reason, AgentKv, ZoneKv};
use crate::agent_runtimes::{can_run_aiws, zone_owner};
use crate::{ControlPanelServer, RpcAuthPrincipal};

pub(crate) fn may_manage(p: &RpcAuthPrincipal) -> bool {
    crate::terminal::owner_session(p) && crate::user_mgr::require_control_panel_admin(p).is_ok()
}

pub(crate) fn local_ood(node: &str, did: &str, info: &DeviceInfo) -> bool {
    cfg!(target_os = "linux")
        && info.os == "linux"
        && info.device_doc.device_type == "ood"
        && info.device_doc.id.to_string() == did
        && get_buckyos_api_runtime().ok().is_some_and(|api| {
            api.device_config
                .as_ref()
                .is_some_and(|local| local.name == node && local.id == info.device_doc.id)
        })
}

#[derive(Deserialize)]
struct Change {
    node_id: String,
    node_did: String,
    agent_id: String,
    runtime_id: String,
    workspace_id: String,
    profile_id: String,
    account: String,
    repos: Vec<String>,
    isolated: bool,
    enabled: bool,
}

fn valid_workspace(id: &str) -> bool {
    id.starts_with("ws_")
        && (4..=128).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn repositories(repos: &[String]) -> Option<String> {
    if !(1..=50).contains(&repos.len()) {
        return None;
    }
    let mut normalized = Vec::new();
    for repo in repos {
        let (owner, name) = repo.split_once('/')?;
        if owner.len() > 39
            || !owner.as_bytes().first()?.is_ascii_alphanumeric()
            || !owner
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            || name.len() > 100
            || name.starts_with(['.', '-'])
            || name.is_empty()
            || name.contains("..")
            || name.ends_with('.')
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        {
            return None;
        }
        normalized.push(repo.to_ascii_lowercase());
    }
    normalized.sort();
    normalized.dedup();
    Some(normalized.join(","))
}

struct Target {
    id: String,
    account: String,
    profile: ExecutorProfile,
}

fn target(
    executor: &ExecutorSettings,
    node: &str,
    agent: &str,
    workspace: &str,
    isolated: bool,
    lookup: fn(u32) -> Option<OsUser>,
) -> Option<Target> {
    if !valid_workspace(workspace) {
        return None;
    }
    let (run_as, roots) = aiws_node_account_and_roots(executor, agent, isolated)?;
    let user = lookup(run_as.uid)?;
    if user.uid != run_as.uid
        || user.gid != run_as.gid
        || user.uid == 0
        || user.gid == 0
        || user.name.is_empty()
        || !user.home.is_absolute()
        || user.home.parent().is_none()
        || user.home.components().any(|c| c == Component::ParentDir)
    {
        return None;
    }
    let id = aiws_node_profile_id(node, agent, workspace, isolated);
    let root = user.home.join(".buckyos-aiws").join(&id);
    if !roots
        .iter()
        .any(|dir| Path::new(dir).is_absolute() && root.starts_with(dir))
    {
        return None;
    }
    let profile = ExecutorProfile {
        run_as: Some(run_as),
        workdir_roots: vec![root.to_str()?.into()],
        principals: vec![agent.into()],
        ops: AIWS_NODE_PROFILE_OPS.to_vec(),
        env: BTreeMap::from([
            ("AIWS_WORKSPACES".into(), workspace.into()),
            (
                "AIWS_ISOLATED".into(),
                if isolated { "1" } else { "0" }.into(),
            ),
        ]),
    };
    Some(Target {
        id,
        account: user.name,
        profile,
    })
}

pub(crate) fn options(
    executor: &ExecutorSettings,
    node: &str,
    agent: &str,
    workspace: &str,
    manage: bool,
) -> Option<Vec<Value>> {
    setup_options(
        executor,
        node,
        agent,
        workspace,
        manage,
        lookup_os_user_by_uid,
    )
}

fn setup_options(
    executor: &ExecutorSettings,
    node: &str,
    agent: &str,
    workspace: &str,
    manage: bool,
    lookup: fn(u32) -> Option<OsUser>,
) -> Option<Vec<Value>> {
    executor.validate().ok()?;
    let choices: Vec<_> = [false, true].into_iter().filter_map(|isolated| {
        let mut t = target(executor, node, agent, workspace, isolated, lookup)?;
        let repos: Vec<_> = match executor.profiles.get(&t.id) {
            Some(existing) => {
                let csv = existing.env.get("AIWS_REPOS")?;
                t.profile.env.insert("AIWS_REPOS".into(), csv.clone());
                if existing != &t.profile || !aiws_node_profile_active(executor, node, &t.id, existing) {
                    return None;
                }
                csv.split(',').collect()
            }
            None if manage => vec![],
            None => return None,
        };
        Some(json!({"profile_id": t.id, "account": t.account, "isolated": isolated, "repos": repos, "manage": manage}))
    }).collect();
    (!choices.is_empty()).then_some(choices)
}

fn stale() -> RPCErrors {
    reason(
        "aiws_node_changed",
        "refresh the node, Agent assignment and workspace permissions",
    )
}

fn patch(
    raw: &str,
    agent: &str,
    change: &Change,
    lookup: fn(u32) -> Option<OsUser>,
) -> Result<Option<String>, RPCErrors> {
    let mut value: Value = serde_json::from_str(raw).map_err(|_| stale())?;
    let settings: NodeSettings = serde_json::from_value(value.clone()).map_err(|_| stale())?;
    let executor = settings.executor.ok_or_else(stale)?;
    executor.validate().map_err(|_| stale())?;
    let mut t = target(
        &executor,
        &change.node_did,
        agent,
        &change.workspace_id,
        change.isolated,
        lookup,
    )
    .ok_or_else(stale)?;
    if t.id != change.profile_id || t.account != change.account {
        return Err(stale());
    }
    let repos = repositories(&change.repos)
        .ok_or_else(|| reason("invalid_repos", "expected 1-50 owner/repo names"))?;
    t.profile.env.insert("AIWS_REPOS".into(), repos);
    if !aiws_node_profile_active(&executor, &change.node_did, &t.id, &t.profile) {
        return Err(stale());
    }
    match executor.profiles.get(&t.id) {
        Some(existing) if existing != &t.profile => return Err(stale()),
        Some(_) if !change.enabled => {
            value["executor"]["profiles"]
                .as_object_mut()
                .ok_or_else(stale)?
                .remove(&t.id);
        }
        None if change.enabled => value["executor"]["profiles"][&t.id] = json!(t.profile),
        _ => return Ok(None),
    }
    Ok(Some(value.to_string()))
}

impl ControlPanelServer {
    pub(crate) async fn handle_node_aiws_job_set(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        if !may_manage(principal) {
            return Err(RPCErrors::NoPermission(
                "requires the owner's Control Panel session".into(),
            ));
        }
        let change: Change = serde_json::from_value(req.params)
            .map_err(|e| RPCErrors::ParseRequestError(e.to_string()))?;
        let kv = ZoneKv::connect().await?;
        let owner = &principal.username;
        if zone_owner(&kv).await.as_ref() != Some(owner) {
            return Err(RPCErrors::NoPermission("requires the zone owner".into()));
        }
        let agent = AgentId::parse(&change.agent_id).map_err(|_| stale())?;
        let settings = load_agent_settings(&kv, owner, &agent)
            .await?
            .ok_or_else(stale)?;
        settings.validate_runtimes().map_err(|_| stale())?;
        let (id, runtime) = settings.node_runtime(&change.node_id).ok_or_else(stale)?;
        if !settings.enabled
            || id != change.runtime_id
            || !matches!(&runtime.target, AgentRuntimeTarget::Node {node_did, ..} if *node_did == change.node_did)
            || !can_run_aiws(&kv, owner, &agent).await
        {
            return Err(stale());
        }
        let info = get_value::<DeviceInfo>(&kv, &format!("devices/{}/info", change.node_id))
            .await
            .ok_or_else(stale)?;
        if !local_ood(&change.node_id, &change.node_did, &info) {
            return Err(stale());
        }
        let key = node_settings_key(&change.node_id);
        let (raw, version) = kv.get(&key).await?.ok_or_else(stale)?;
        if let Some(next) = patch(
            &raw,
            &agent.agent_did().to_string(),
            &change,
            lookup_os_user_by_uid,
        )? {
            kv.exec_tx(
                HashMap::from([(key.clone(), KVAction::Update(next))]),
                Some((key, version)),
            )
            .await?;
            if let Err(error) =
                crate::user_mgr::refresh_rbac_by_scheduler("node AIWS profile changed").await
            {
                log::warn!("scheduler refresh after AIWS profile change failed: {error}");
            }
        }
        Ok(RPCResponse::new(
            RPCResult::Success(json!({"enabled": change.enabled})),
            req.seq,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buckyos_api::{AuthMethod, ExecutorOp, TokenPrincipalKind, UserType};

    const DID: &str = "did:web:jarvis.test.example";
    const NODE: &str = "did:web:ood1.test.example";

    fn user(uid: u32) -> Option<OsUser> {
        let name = match uid {
            1000 => "developer",
            1001 => "builder",
            _ => return None,
        };
        Some(OsUser {
            name: name.into(),
            uid,
            gid: uid,
            home: format!("/home/{name}").into(),
        })
    }

    fn node() -> Value {
        json!({
            "unchanged": true,
            "executor": {
                "enabled": true,
                "owner_agents": {
                    "enabled": true, "workdir_roots": ["/"], "ops": [],
                    "run_as": {"uid": 1000, "gid": 1000}
                }
            }
        })
    }

    fn request(isolated: bool) -> Change {
        Change {
            node_id: "ood1".into(),
            node_did: NODE.into(),
            agent_id: "jarvis.test.example".into(),
            runtime_id: "host".into(),
            workspace_id: "ws_test".into(),
            profile_id: aiws_node_profile_id(NODE, DID, "ws_test", isolated),
            account: if isolated { "builder" } else { "developer" }.into(),
            repos: vec!["Acme/One".into(), "acme/one".into(), "a/two".into()],
            isolated,
            enabled: true,
        }
    }

    #[test]
    fn aiws_node_only_owner_control_panel_user_session() {
        let mut p = RpcAuthPrincipal {
            username: "alice".into(),
            owner_user_id: "alice".into(),
            owner_did: "did:bns:alice".into(),
            is_user_session: true,
            is_control_panel_session: true,
            authenticated_app_id: "system:control-panel".into(),
            principal_kind: TokenPrincipalKind::User,
            user_type: UserType::Admin,
            agent_permission_mode: None,
            session: Default::default(),
        };
        assert!(may_manage(&p));
        p.is_control_panel_session = false;
        assert!(!may_manage(&p));
        p.is_control_panel_session = true;
        p.session.auth_method = Some(AuthMethod::AppAccessToken);
        assert!(!may_manage(&p));
        p.session.auth_method = None;
        p.owner_user_id = "other".into();
        assert!(!may_manage(&p));
    }

    #[test]
    fn aiws_node_create_revoke_scopes_and_preserves_policy() {
        let original = node();
        let mut change = request(false);
        let raw = patch(&original.to_string(), DID, &change, user)
            .unwrap()
            .unwrap();
        let next: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(next["unchanged"], true);
        assert_eq!(
            next["executor"]["owner_agents"],
            original["executor"]["owner_agents"]
        );
        let settings: NodeSettings = serde_json::from_value(next).unwrap();
        let executor = settings.executor.unwrap();
        executor.validate().unwrap();
        let profile = &executor.profiles[&change.profile_id];
        assert_eq!(profile.principals, [DID]);
        assert_eq!(profile.env["AIWS_REPOS"], "a/two,acme/one");
        assert_eq!(profile.env["AIWS_WORKSPACES"], "ws_test");
        assert_eq!(profile.env["AIWS_ISOLATED"], "0");
        assert_eq!(
            profile.workdir_roots,
            [format!(
                "/home/developer/.buckyos-aiws/{}",
                change.profile_id
            )]
        );
        assert!(!profile.ops.contains(&ExecutorOp::Exec));
        assert!(patch(&raw, DID, &change, user).unwrap().is_none());
        change.repos.push("owner/other".into());
        assert!(patch(&raw, DID, &change, user).is_err());
        change.enabled = false;
        assert!(patch(&raw, DID, &change, user).is_err());
        change.repos.pop();
        let removed = patch(&raw, DID, &change, user).unwrap().unwrap();
        let removed: Value = serde_json::from_str(&removed).unwrap();
        assert_eq!(removed["executor"]["profiles"], json!({}));
    }

    #[test]
    fn aiws_node_separate_account_required_for_coding() {
        let mut data = node();
        let change = request(true);
        assert!(patch(&data.to_string(), DID, &change, user).is_err());
        data["executor"]["profiles"]["aiws-coding"] = json!({
            "run_as": {"uid":1001,"gid":1001}, "workdir_roots": ["/home/builder"],
            "principals": [DID], "ops": ["open_stream"], "env":{"AIWS_ISOLATED":"1"}
        });
        let github = request(false);
        let first = patch(&data.to_string(), DID, &github, user)
            .unwrap()
            .unwrap();
        let second = patch(&first, DID, &change, user).unwrap().unwrap();
        let value: Value = serde_json::from_str(&second).unwrap();
        let profiles = &value["executor"]["profiles"];
        assert_eq!(profiles[&change.profile_id]["env"]["AIWS_ISOLATED"], "1");
        assert_eq!(profiles[&change.profile_id]["run_as"]["uid"], 1001);
        assert_eq!(profiles[&github.profile_id]["run_as"]["uid"], 1000);
        assert_eq!(
            profiles["aiws-coding"],
            data["executor"]["profiles"]["aiws-coding"]
        );
    }

    #[test]
    fn aiws_node_only_offers_pending_grants_to_the_owner_and_refreshes_the_exact_workspace() {
        let raw = node().to_string();
        let change = request(false);
        let list = |raw: &str, workspace: &str, manage| {
            let executor = serde_json::from_str::<NodeSettings>(raw)
                .unwrap()
                .executor
                .unwrap();
            setup_options(&executor, NODE, DID, workspace, manage, user)
        };
        assert!(list(&raw, &change.workspace_id, false).is_none());
        assert_eq!(
            list(&raw, &change.workspace_id, true).unwrap(),
            vec![json!({
                "account":"developer", "isolated":false, "manage":true, "profile_id":change.profile_id, "repos":[]
            })]
        );
        let saved = patch(&raw, DID, &change, user).unwrap().unwrap();
        assert_eq!(
            list(&saved, &change.workspace_id, false).unwrap(),
            vec![json!({
                "account":"developer", "isolated":false, "manage":false, "profile_id":change.profile_id, "repos":["a/two","acme/one"]
            })]
        );
        assert!(list(&saved, "ws_other", false).is_none());
        let mut changed: Value = serde_json::from_str(&saved).unwrap();
        changed["executor"]["owner_agents"]["run_as"] = json!({"uid":1001,"gid":1001});
        assert!(list(&changed.to_string(), &change.workspace_id, true).is_none());
    }

    #[test]
    fn aiws_node_rejects_wrong_scope_or_changed_identity() {
        let raw = node().to_string();
        for bad in [
            "*",
            "foo/*",
            "../name",
            "foo/bar,baz/bop",
            "foo/..",
            "foo/branch/name",
        ] {
            assert!(repositories(&[bad.into()]).is_none());
        }
        assert!(repositories(&vec!["foo/bar".into(); 51]).is_none());
        for bad in ["", "ws_", "ws_*", "ws_a,b", "ws_.."] {
            assert!(!valid_workspace(bad));
        }
        let mut change = request(false);
        assert!(patch(&raw, "did:bns:other", &change, user).is_err());
        assert!(patch(&raw, DID, &change, |_| None).is_err());
        change.account = "root".into();
        assert!(patch(&raw, DID, &change, user).is_err());
        change.account = "developer".into();
        change.workspace_id = "ws_other".into();
        assert!(patch(&raw, DID, &change, user).is_err());
    }
}
