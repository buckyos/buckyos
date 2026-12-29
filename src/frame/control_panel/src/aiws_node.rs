use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

use buckyos_api::{
    aiws_node_account_and_roots, aiws_node_directory_id, aiws_node_profile_active,
    aiws_node_profile_id, aiws_node_profile_is_coding, get_buckyos_api_runtime, node_settings_key,
    AgentId, AgentRuntimeTarget, AiwsNodeDirectory, ExecutorProfile, ExecutorRunAs,
    ExecutorSettings, NodeSettings, AIWS_NODE_PROFILE_OPS,
};
use buckyos_kit::KVAction;
use kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use name_lib::DeviceInfo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent_mgr::{get_value, load_agent_settings, reason, AgentKv, ZoneKv};
use crate::agent_runtimes::{can_run_aiws, zone_owner};
use crate::{ControlPanelServer, RpcAuthPrincipal};

pub(crate) fn may_manage(p: &RpcAuthPrincipal) -> bool {
    crate::terminal::owner_session(p) && crate::user_mgr::require_control_panel_admin(p).is_ok()
}

pub(crate) fn local_ood(node: &str, did: &str, info: &DeviceInfo) -> bool {
    let os = match std::env::consts::OS {
        "macos" => "apple",
        "linux" => "linux",
        "windows" => "windows",
        _ => return false,
    };
    info.os == os
        && info.device_doc.device_type == "ood"
        && info.device_doc.id.to_string() == did
        && get_buckyos_api_runtime().ok().is_some_and(|api| {
            api.device_config
                .as_ref()
                .is_some_and(|local| local.name == node && local.id == info.device_doc.id)
        })
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum JobKind {
    Github,
    Coding,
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
    previous_repos: Option<Vec<String>>,
    expected_root: Option<String>,
    kind: Option<JobKind>,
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

type AccountLookup = fn(Option<&ExecutorRunAs>) -> Option<(String, PathBuf)>;

fn local_account(run_as: Option<&ExecutorRunAs>) -> Option<(String, PathBuf)> {
    let user = match run_as {
        Some(id) => {
            let user = buckyos_api::node_control::lookup_os_user_by_uid(id.uid)?;
            if user.uid != id.uid || user.gid != id.gid {
                return None;
            }
            user
        }
        #[cfg(target_os = "macos")]
        None => buckyos_api::node_control::current_os_user()?,
        #[cfg(windows)]
        None => return buckyos_api::node_control::aiws_windows_user(),
        #[cfg(not(any(target_os = "macos", windows)))]
        None => return None,
    };
    (user.uid != 0 && user.gid != 0).then_some((user.name, user.home))
}

struct Target {
    id: String,
    account: String,
    isolated: bool,
    profile: ExecutorProfile,
    directory_id: String,
    directory: AiwsNodeDirectory,
}

fn target(
    executor: &ExecutorSettings,
    node: &str,
    agent: &str,
    workspace: &str,
    kind: JobKind,
    lookup: AccountLookup,
) -> Option<Target> {
    if !valid_workspace(workspace) {
        return None;
    }
    let coding = kind == JobKind::Coding;
    let policy = aiws_node_account_and_roots(executor, agent, coding)?;
    let (account, home) = lookup(policy.run_as)?;
    if account.is_empty()
        || !home.is_absolute()
        || home.parent().is_none()
        || home.components().any(|c| c == Component::ParentDir)
    {
        return None;
    }
    let id = aiws_node_profile_id(node, agent, workspace, coding);
    let directory_id = aiws_node_directory_id(node, workspace, coding);
    let parent = home.join(".buckyos-aiws");
    let directory = match executor.aiws_dirs.get(&directory_id) {
        Some(registered) => registered.clone(),
        None => {
            let mut legacy = executor.profiles.iter().filter(|(key, previous)| {
                previous
                    .env
                    .get("AIWS_WORKSPACES")
                    .is_some_and(|s| s == workspace)
                    && aiws_node_profile_is_coding(node, key, previous) == Some(coding)
            });
            match legacy.next() {
                Some((key, previous)) => {
                    if legacy.next().is_some()
                        || previous.workdir_roots[0] != parent.join(key).to_str()?
                    {
                        return None;
                    }
                    AiwsNodeDirectory::V1 {
                        root: previous.workdir_roots[0].clone(),
                        run_as: previous.run_as.clone(),
                        legacy_agent: Some(previous.principals[0].clone()),
                    }
                }
                None => AiwsNodeDirectory::V1 {
                    root: parent.join(&directory_id).to_str()?.into(),
                    run_as: policy.run_as.cloned(),
                    legacy_agent: None,
                },
            }
        }
    };
    let name = directory.name(node, workspace, coding);
    let AiwsNodeDirectory::V1 { root, run_as, .. } = &directory;
    if run_as.as_ref() != policy.run_as
        || root != parent.join(&name).to_str()?
        || !policy
            .roots
            .iter()
            .any(|dir| Path::new(dir).is_absolute() && Path::new(root).starts_with(dir))
    {
        return None;
    }
    let mut env = BTreeMap::from([
        ("AIWS_WORKSPACES".into(), workspace.into()),
        (
            "AIWS_ISOLATED".into(),
            u8::from(policy.isolated).to_string(),
        ),
    ]);
    if coding && !policy.isolated {
        env.insert("AIWS_JOB_KIND".into(), "coding".into());
    }
    if name != id {
        env.insert("AIWS_DIRECTORY".into(), name);
    }
    let profile = ExecutorProfile {
        run_as: policy.run_as.cloned(),
        workdir_roots: vec![root.clone()],
        principals: vec![agent.into()],
        ops: AIWS_NODE_PROFILE_OPS.to_vec(),
        env,
    };
    Some(Target {
        id,
        account,
        isolated: policy.isolated,
        profile,
        directory_id,
        directory,
    })
}

pub(crate) fn options(
    executor: &ExecutorSettings,
    node: &str,
    agent: &str,
    workspace: &str,
    manage: bool,
) -> Option<Vec<Value>> {
    setup_options(executor, node, agent, workspace, manage, local_account)
}

fn setup_options(
    executor: &ExecutorSettings,
    node: &str,
    agent: &str,
    workspace: &str,
    manage: bool,
    lookup: AccountLookup,
) -> Option<Vec<Value>> {
    executor.validate().ok()?;
    let choices: Vec<_> = [JobKind::Github, JobKind::Coding]
        .into_iter()
        .filter_map(|kind| {
            let mut t = target(executor, node, agent, workspace, kind, lookup)?;
            let repos: Vec<_> = match executor.profiles.get(&t.id) {
                Some(existing) => {
                    let csv = existing.env.get("AIWS_REPOS")?;
                    t.profile.env.insert("AIWS_REPOS".into(), csv.clone());
                    if existing != &t.profile
                        || !aiws_node_profile_active(executor, node, &t.id, existing)
                    {
                        return None;
                    }
                    csv.split(',').collect()
                }
                None if manage => vec![],
                None => return None,
            };
            let mut option = json!({
                "profile_id": t.id,
                "workdir_root": t.profile.workdir_roots[0],
                "legacy": matches!(t.directory, AiwsNodeDirectory::V1 { legacy_agent: Some(_), .. }),
                "account": t.account,
                "kind": kind,
                "isolated": t.isolated,
                "repos": repos,
                "manage": manage,
            });
            if manage && !repos.is_empty() && !executor.aiws_dirs.contains_key(&t.directory_id) {
                option["needs_registration"] = json!(true);
            }
            Some(option)
        })
        .collect();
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
    lookup: AccountLookup,
) -> Result<Option<String>, RPCErrors> {
    let mut value: Value = serde_json::from_str(raw).map_err(|_| stale())?;
    let settings: NodeSettings = serde_json::from_value(value.clone()).map_err(|_| stale())?;
    let mut executor = settings.executor.ok_or_else(stale)?;
    executor.validate().map_err(|_| stale())?;
    let mut t = target(
        &executor,
        &change.node_did,
        agent,
        &change.workspace_id,
        change.kind.unwrap_or(if change.isolated {
            JobKind::Coding
        } else {
            JobKind::Github
        }),
        lookup,
    )
    .ok_or_else(stale)?;
    if t.id != change.profile_id
        || t.account != change.account
        || t.isolated != change.isolated
        || change
            .expected_root
            .as_ref()
            .is_some_and(|root| root != &t.profile.workdir_roots[0])
    {
        return Err(stale());
    }
    let repos = repositories(&change.repos)
        .ok_or_else(|| reason("invalid_repos", "expected 1-50 owner/repo names"))?;
    t.profile.env.insert("AIWS_REPOS".into(), repos);
    let registering = executor
        .aiws_dirs
        .insert(t.directory_id.clone(), t.directory.clone())
        .is_none();
    if !aiws_node_profile_active(&executor, &change.node_did, &t.id, &t.profile) {
        return Err(stale());
    }
    match (executor.profiles.get(&t.id), &change.previous_repos) {
        (Some(existing), Some(reviewed)) if change.enabled => {
            let previous = repositories(reviewed).ok_or_else(stale)?;
            let mut before = t.profile.clone();
            before.env.insert("AIWS_REPOS".into(), previous.clone());
            let next = &t.profile.env["AIWS_REPOS"];
            if existing != &before
                || previous
                    .split(',')
                    .any(|repo| !next.split(',').any(|r| repo == r))
            {
                return Err(stale());
            }
            value["executor"]["profiles"][&t.id] = json!(t.profile);
        }
        (_, Some(_)) => return Err(stale()),
        (Some(existing), _) if existing != &t.profile => return Err(stale()),
        (Some(_), _) if !change.enabled => {
            value["executor"]["profiles"]
                .as_object_mut()
                .ok_or_else(stale)?
                .remove(&t.id);
        }
        (None, _) if change.enabled => value["executor"]["profiles"][&t.id] = json!(t.profile),
        (Some(_), _) if registering => (),
        _ => return Ok(None),
    }
    if registering {
        value["executor"]["aiws_dirs"][&t.directory_id] = json!(t.directory);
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
        if let Some(next) = patch(&raw, &agent.agent_did().to_string(), &change, local_account)? {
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

    fn homes() -> PathBuf {
        if cfg!(windows) {
            r"C:\Users".into()
        } else {
            "/home".into()
        }
    }

    fn user(run_as: Option<&ExecutorRunAs>) -> Option<(String, PathBuf)> {
        let name = match run_as {
            Some(ExecutorRunAs {
                uid: 1000,
                gid: 1000,
            }) => "developer",
            Some(ExecutorRunAs {
                uid: 1001,
                gid: 1001,
            }) => "builder",
            None => "desktop",
            _ => return None,
        };
        Some((name.into(), homes().join(name)))
    }

    fn node() -> Value {
        json!({
            "unchanged": true,
            "executor": {
                "enabled": true,
                "owner_agents": {
                    "enabled": true, "workdir_roots": [homes()], "ops": [],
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
            kind: None,
            previous_repos: None,
            expected_root: None,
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

    #[cfg(target_os = "linux")]
    #[test]
    fn aiws_node_never_uses_the_daemon_or_root_on_a_linux_ood() {
        assert!(local_account(None).is_none());
        assert!(local_account(Some(&ExecutorRunAs { uid: 0, gid: 0 })).is_none());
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
            [homes()
                .join("developer")
                .join(".buckyos-aiws")
                .join(aiws_node_directory_id(NODE, "ws_test", false))
                .to_str()
                .unwrap()]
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
    fn aiws_node_can_share_an_identity_without_sharing_grants_or_claiming_isolation() {
        for desktop in [false, true] {
            let mut data = node();
            let mut github = request(false);
            if desktop {
                data["executor"]["owner_agents"]["run_as"] = Value::Null;
                github.account = "desktop".into();
            }
            let first = patch(&data.to_string(), DID, &github, user)
                .unwrap()
                .unwrap();
            let mut dev = request(true);
            dev.account.clone_from(&github.account);
            dev.kind = Some(JobKind::Coding);
            assert!(patch(&first, DID, &dev, user).is_err());
            dev.isolated = false;
            let second = patch(&first, DID, &dev, user).unwrap().unwrap();
            let executor = serde_json::from_str::<NodeSettings>(&second)
                .unwrap()
                .executor
                .unwrap();
            let gh = &executor.profiles[&github.profile_id];
            let coding = &executor.profiles[&dev.profile_id];
            assert_eq!(gh.run_as, coding.run_as);
            assert_eq!(coding.run_as.is_none(), desktop);
            assert_ne!(gh.workdir_roots, coding.workdir_roots);
            assert_eq!(coding.env["AIWS_ISOLATED"], "0");
            assert_eq!(coding.env["AIWS_JOB_KIND"], "coding");
            assert!(!gh.env.contains_key("AIWS_JOB_KIND"));
            let choices = setup_options(&executor, NODE, DID, "ws_test", false, user).unwrap();
            assert_eq!(choices.len(), 2);
            assert_eq!(choices[1]["kind"], "coding");
            assert_eq!(choices[1]["isolated"], false);
            dev.kind = Some(JobKind::Github);
            assert!(patch(&second, DID, &dev, user).is_err());
            dev.kind = Some(JobKind::Coding);
            dev.enabled = false;
            let remaining = patch(&second, DID, &dev, user).unwrap().unwrap();
            let remaining: Value = serde_json::from_str(&remaining).unwrap();
            let first: Value = serde_json::from_str(&first).unwrap();
            assert_eq!(
                remaining["executor"]["profiles"],
                first["executor"]["profiles"]
            );
            assert_eq!(
                remaining["executor"]["aiws_dirs"]
                    .as_object()
                    .unwrap()
                    .len(),
                2
            );
        }
    }

    #[test]
    fn aiws_expanding_scope_requires_reviewing_the_exact_live_profile_and_directory() {
        let mut change = request(false);
        let raw = patch(&node().to_string(), DID, &change, user)
            .unwrap()
            .unwrap();
        change.previous_repos = Some(change.repos.clone());
        change.repos.push("acme/new".into());
        change.expected_root = Some("wrong".into());
        assert!(patch(&raw, DID, &change, user).is_err());
        change.expected_root = None;
        let updated = patch(&raw, DID, &change, user).unwrap().unwrap();
        let saved: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(
            saved["executor"]["profiles"][&change.profile_id]["env"]["AIWS_REPOS"],
            "a/two,acme/new,acme/one"
        );
        assert!(patch(&updated, DID, &change, user).is_err());
        change.repos = vec!["acme/new".into()];
        assert!(patch(&raw, DID, &change, user).is_err());
        assert!(patch(&node().to_string(), DID, &change, user).is_err());
    }

    #[test]
    fn aiws_directory_persists_on_revoke_and_rebind_including_legacy_worktrees() {
        let other = "did:web:other.test.example";
        for legacy in [false, true] {
            let mut change = request(true);
            change.account = "developer".into();
            change.isolated = false;
            change.kind = Some(JobKind::Coding);
            let initial = patch(&node().to_string(), DID, &change, user)
                .unwrap()
                .unwrap();
            let mut data: Value = serde_json::from_str(&initial).unwrap();
            let old = change.profile_id.clone();
            if legacy {
                data["executor"]
                    .as_object_mut()
                    .unwrap()
                    .remove("aiws_dirs");
                let profile = &mut data["executor"]["profiles"][&old];
                profile["env"]
                    .as_object_mut()
                    .unwrap()
                    .remove("AIWS_DIRECTORY");
                profile["workdir_roots"][0] =
                    json!(homes().join("developer").join(".buckyos-aiws").join(&old));
            }
            let root = data["executor"]["profiles"][&old]["workdir_roots"][0].clone();
            let executor = serde_json::from_value::<NodeSettings>(data.clone())
                .unwrap()
                .executor
                .unwrap();
            if legacy {
                let own = setup_options(&executor, NODE, DID, "ws_test", true, user).unwrap();
                assert_eq!(own[1]["needs_registration"], true);
                change.expected_root = root.as_str().map(String::from);
                change.previous_repos = Some(change.repos.clone());
                let saved = patch(&data.to_string(), DID, &change, user)
                    .unwrap()
                    .unwrap();
                let registered = serde_json::from_str::<NodeSettings>(&saved)
                    .unwrap()
                    .executor
                    .unwrap();
                assert_eq!(registered.profiles, executor.profiles);
                assert_eq!(registered.aiws_dirs.len(), 1);
                let own = setup_options(&registered, NODE, DID, "ws_test", true, user).unwrap();
                assert!(own[1].get("needs_registration").is_none());
                change.previous_repos = None;
            }
            let preview = setup_options(&executor, NODE, other, "ws_test", true, user).unwrap();
            assert_eq!(preview[1]["legacy"], legacy);
            assert_eq!(preview[1]["workdir_root"], root);
            assert_eq!(preview[1]["repos"], json!([]));
            assert!(setup_options(&executor, NODE, other, "ws_test", false, user).is_none());
            change.enabled = false;
            let removed = patch(&data.to_string(), DID, &change, user)
                .unwrap()
                .unwrap();
            change.enabled = true;
            assert!(patch(&removed, other, &change, user).is_err());
            change.profile_id = aiws_node_profile_id(NODE, other, "ws_test", true);
            change.repos = vec!["acme/one".into()];
            let restored = patch(&removed, other, &change, user).unwrap().unwrap();
            let mut executor = serde_json::from_str::<NodeSettings>(&restored)
                .unwrap()
                .executor
                .unwrap();
            assert!(!executor.profiles.contains_key(&old));
            let grant = executor.profiles[&change.profile_id].clone();
            assert_eq!(grant.workdir_roots[0], root);
            assert_eq!(grant.principals, [other]);
            assert_eq!(grant.env["AIWS_REPOS"], "acme/one");
            assert!(aiws_node_profile_active(
                &executor,
                NODE,
                &change.profile_id,
                &grant
            ));
            executor.aiws_dirs.clear();
            assert!(!aiws_node_profile_active(
                &executor,
                NODE,
                &change.profile_id,
                &grant
            ));
        }
    }

    #[test]
    fn aiws_node_honors_a_dedicated_coding_account() {
        let mut data = node();
        let change = request(true);
        assert!(patch(&data.to_string(), DID, &change, user).is_err());
        data["executor"]["profiles"]["aiws-coding"] = json!({
            "run_as": {"uid":1001,"gid":1001}, "workdir_roots": [homes().join("builder")],
            "principals": [DID], "ops": ["open_stream"], "env":{"AIWS_ISOLATED":"1"}
        });
        let github = request(false);
        let first = patch(&data.to_string(), DID, &github, user)
            .unwrap()
            .unwrap();
        let mut shared = request(true);
        shared.kind = Some(JobKind::Coding);
        shared.account = github.account.clone();
        shared.isolated = false;
        assert!(patch(&first, DID, &shared, user).is_err());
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
        let path = |coding| {
            homes()
                .join("developer")
                .join(".buckyos-aiws")
                .join(aiws_node_directory_id(NODE, "ws_test", coding))
        };
        assert!(list(&raw, &change.workspace_id, false).is_none());
        assert_eq!(
            list(&raw, &change.workspace_id, true).unwrap(),
            vec![
                json!({
                    "account":"developer", "kind":"github", "workdir_root":path(false), "legacy":false, "isolated":false, "manage":true, "profile_id":change.profile_id, "repos":[]
                }),
                json!({
                    "account":"developer", "kind":"coding", "workdir_root":path(true), "legacy":false, "isolated":false, "manage":true, "profile_id":request(true).profile_id, "repos":[]
                })
            ]
        );
        let saved = patch(&raw, DID, &change, user).unwrap().unwrap();
        assert_eq!(
            list(&saved, &change.workspace_id, false).unwrap(),
            vec![json!({
                "account":"developer", "kind":"github", "workdir_root":path(false), "legacy":false, "isolated":false, "manage":false, "profile_id":change.profile_id, "repos":["a/two","acme/one"]
            })]
        );
        assert!(list(&saved, "ws_other", false).is_none());
        let mut changed: Value = serde_json::from_str(&saved).unwrap();
        changed["executor"]["owner_agents"]["run_as"] = json!({"uid":1001,"gid":1001});
        assert!(list(&changed.to_string(), &change.workspace_id, false).is_none());
        let choices = list(&changed.to_string(), &change.workspace_id, true).unwrap();
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0]["kind"], "coding");
        assert_eq!(choices[0]["account"], "builder");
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
