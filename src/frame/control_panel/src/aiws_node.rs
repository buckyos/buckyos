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
