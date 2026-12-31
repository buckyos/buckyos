use std::collections::{BTreeMap, BTreeSet};

use serde::de::{Error, IgnoredAny, IntoDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use crate::{AgentPermissionMode, AppInstanceId};

pub const NODE_EXECUTOR_PROTOCOL_VERSION: u32 = 1;
pub const NODE_EXECUTOR_SERVICE_PORT: u16 = 3184;
/// Node gateway SOCKS5 entry for Agents opening streams to remote executors.
pub const NODE_EXECUTOR_ENTRY_PORT: u16 = 3185;
pub const NODE_EXECUTOR_LEASE_MS: u64 = 30_000;
pub const NODE_EXECUTOR_RENEW_BEFORE_MS: u64 = 20_000;
pub const NODE_EXECUTOR_GATEWAY_BLOCK: &str = "node_executor";

pub fn node_settings_key(node_id: &str) -> String {
    format!("nodes/{node_id}/settings")
}

pub fn node_config_key(node_id: &str) -> String {
    format!("nodes/{node_id}/config")
}

pub fn node_executor_resource(node_id: &str, profile_id: &str) -> String {
    format!("obj://node/{node_id}/executor/{profile_id}")
}

pub fn agent_executor_resource(executor_id: &str, profile_id: &str) -> String {
    format!("obj://executor/{executor_id}/{profile_id}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExecutorOp {
    OpenStream,
    Describe,
    Exec,
    AiwsJob,
    Read,
    Write,
    Edit,
    /// Create a directory (and missing parents inside the roots).
    Mkdir,
    /// Whether a path is a file, a directory or missing.
    Stat,
    /// Move a regular file inside the roots (atomic commit of a transfer).
    Rename,
    /// Delete a regular file inside the roots.
    Remove,
    ComputerInspect,
    ComputerObserve,
    ComputerAct,
    Query,
    Cancel,
}

impl ExecutorOp {
    pub const ALL: [ExecutorOp; 16] = [
        ExecutorOp::OpenStream,
        ExecutorOp::Describe,
        ExecutorOp::Exec,
        ExecutorOp::AiwsJob,
        ExecutorOp::Read,
        ExecutorOp::Write,
        ExecutorOp::Edit,
        ExecutorOp::Mkdir,
        ExecutorOp::Stat,
        ExecutorOp::Rename,
        ExecutorOp::Remove,
        ExecutorOp::ComputerInspect,
        ExecutorOp::ComputerObserve,
        ExecutorOp::ComputerAct,
        ExecutorOp::Query,
        ExecutorOp::Cancel,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            ExecutorOp::OpenStream => "open_stream",
            ExecutorOp::Describe => "describe",
            ExecutorOp::Exec => "exec",
            ExecutorOp::AiwsJob => "aiws_job",
            ExecutorOp::Read => "read",
            ExecutorOp::Write => "write",
            ExecutorOp::Edit => "edit",
            ExecutorOp::Mkdir => "mkdir",
            ExecutorOp::Stat => "stat",
            ExecutorOp::Rename => "rename",
            ExecutorOp::Remove => "remove",
            ExecutorOp::ComputerInspect => "computer_inspect",
            ExecutorOp::ComputerObserve => "computer_observe",
            ExecutorOp::ComputerAct => "computer_act",
            ExecutorOp::Query => "query",
            ExecutorOp::Cancel => "cancel",
        }
    }

    pub fn rbac_action(&self) -> String {
        format!("executor.{}", self.as_str())
    }

    pub fn is_mutating(&self) -> bool {
        matches!(
            self,
            ExecutorOp::Exec
                | ExecutorOp::AiwsJob
                | ExecutorOp::Write
                | ExecutorOp::Edit
                | ExecutorOp::Mkdir
                | ExecutorOp::Rename
                | ExecutorOp::Remove
                | ExecutorOp::ComputerAct
        )
    }

    pub fn is_computer(&self) -> bool {
        matches!(
            self,
            ExecutorOp::ComputerInspect | ExecutorOp::ComputerObserve | ExecutorOp::ComputerAct
        )
    }

    pub fn allowed_by(&self, mode: AgentPermissionMode) -> bool {
        mode == AgentPermissionMode::ReadWrite || !self.is_mutating()
    }
}

/// Builds of 2026-12-28 to 12-31 also had the operation `aiws_job`: it is
/// left out; any other unknown name is an error.
fn known_ops<E: Error>(names: Vec<String>) -> Result<Vec<ExecutorOp>, E> {
    names
        .into_iter()
        .filter(|name| name != "aiws_job")
        .map(|name| ExecutorOp::deserialize(name.into_deserializer()))
        .collect()
}

/// `deserialize_with` of every list of operations that is saved or comes
/// from another machine.
pub fn read_executor_ops<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<ExecutorOp>, D::Error> {
    known_ops(Vec::deserialize(deserializer)?)
}

/// ComputerUse capability of an Agent on a runtime: `none` grants no
/// Computer operation, `observe` grants inspect/observe, `control` adds act.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComputerAccess {
    #[default]
    None,
    Observe,
    Control,
}

impl ComputerAccess {
    pub fn of_ops<'a>(ops: impl IntoIterator<Item = &'a ExecutorOp>) -> Self {
        ops.into_iter().fold(ComputerAccess::None, |access, op| match op {
            ExecutorOp::ComputerAct => ComputerAccess::Control,
            ExecutorOp::ComputerObserve | ExecutorOp::ComputerInspect => access.max(ComputerAccess::Observe),
            _ => access,
        })
    }

    pub fn allows(self, op: ExecutorOp) -> bool {
        match op {
            ExecutorOp::ComputerInspect | ExecutorOp::ComputerObserve => self >= ComputerAccess::Observe,
            ExecutorOp::ComputerAct => self == ComputerAccess::Control,
            _ => true,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ComputerAccess::None => "none",
            ComputerAccess::Observe => "observe",
            ComputerAccess::Control => "control",
        }
    }
}

/// Profile id the scheduler derives for an owner's Agent on a node whose
/// `owner_agents` policy is open: `agent-<12 hex of sha256(agent_did)>`.
pub fn owner_agent_profile_id(agent_did: &str) -> String {
    format!("agent-{}", &hex_lower(&Sha256::digest(agent_did.as_bytes()))[..12])
}

const AIWS_NODE_PROFILE_PREFIX: &str = "aiws-ws-";
pub const AIWS_NODE_PROFILE_OPS: [ExecutorOp; 11] = [
    ExecutorOp::OpenStream,
    ExecutorOp::Describe,
    ExecutorOp::AiwsJob,
    ExecutorOp::Query,
    ExecutorOp::Cancel,
    ExecutorOp::Mkdir,
    ExecutorOp::Stat,
    ExecutorOp::Read,
    ExecutorOp::Write,
    ExecutorOp::Rename,
    ExecutorOp::Remove,
];

pub fn aiws_node_profile_id(
    node_did: &str,
    agent_did: &str,
    workspace_id: &str,
    coding: bool,
) -> String {
    let scope = serde_json::to_vec(&(node_did, agent_did, workspace_id, coding))
        .expect("AIWS profile scope is a tuple of strings and a boolean");
    let hash = hex_lower(&Sha256::digest(scope));
    format!("{AIWS_NODE_PROFILE_PREFIX}{}", &hash[..32])
}

fn has_aiws_id(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|hash| {
        hash.len() == 32
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub fn is_aiws_node_profile_id(id: &str) -> bool {
    has_aiws_id(id, AIWS_NODE_PROFILE_PREFIX)
}

pub fn aiws_node_directory_id(node_did: &str, workspace: &str, coding: bool) -> String {
    let scope = serde_json::to_vec(&(node_did, workspace, coding))
        .expect("AIWS directory scope is a tuple of strings and a boolean");
    let hash = hex_lower(&Sha256::digest(scope));
    format!("aiws-dir-{}", &hash[..32])
}

pub fn is_aiws_node_directory_id(id: &str) -> bool {
    has_aiws_id(id, "aiws-dir-")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "schema", deny_unknown_fields)]
pub enum AiwsNodeDirectory {
    #[serde(rename = "aiws.directory/1")]
    V1 {
        root: String,
        run_as: Option<ExecutorRunAs>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        legacy_agent: Option<String>,
    },
}

impl AiwsNodeDirectory {
    pub fn name(&self, node: &str, workspace: &str, coding: bool) -> String {
        match self {
            Self::V1 {
                legacy_agent: Some(agent),
                ..
            } => aiws_node_profile_id(node, agent, workspace, coding),
            _ => aiws_node_directory_id(node, workspace, coding),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutorRunAs {
    pub uid: u32,
    pub gid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutorProfile {
    /// OS identity a root Unix daemon switches to. Absent on hosts that run
    /// operations as their own user and cannot switch (Windows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_as: Option<ExecutorRunAs>,
    pub workdir_roots: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// The Agents that may log in under the profile. A device joined by
    /// daemon URL keeps none in its record: the control panel fills in the
    /// one Agent the device is assigned to and switched on for.
    #[serde(default)]
    pub principals: Vec<String>,
    #[serde(deserialize_with = "read_executor_ops")]
    pub ops: Vec<ExecutorOp>,
}

impl ExecutorProfile {
    /// The most ComputerUse the profile's operations allow.
    pub fn computer(&self) -> ComputerAccess {
        ComputerAccess::of_ops(&self.ops)
    }

    pub fn ops_set(&self) -> BTreeSet<ExecutorOp> {
        self.ops.iter().copied().collect()
    }

    pub fn validate(&self, profile_id: &str) -> Result<(), String> {
        if !is_valid_profile_id(profile_id) {
            return Err(format!("invalid executor profile id `{profile_id}`"));
        }
        if self
            .run_as
            .as_ref()
            .is_some_and(|r| r.uid == 0 || r.gid == 0)
        {
            return Err(format!("profile `{profile_id}`: run_as must not be root"));
        }
        if self.workdir_roots.is_empty() {
            return Err(format!("profile `{profile_id}`: workdir_roots is empty"));
        }
        for root in &self.workdir_roots {
            if !is_absolute_node_path(root) || root.split(['/', '\\']).any(|c| c == "..") {
                return Err(format!(
                    "profile `{profile_id}`: workdir root `{root}` must be an absolute path"
                ));
            }
        }
        for key in self.env.keys() {
            if !is_valid_env_name(key) || is_forbidden_env_name(key) {
                return Err(format!(
                    "profile `{profile_id}`: env `{key}` is not allowed"
                ));
            }
        }
        if self.env.values().any(|v| v.contains('\0')) {
            return Err(format!("profile `{profile_id}`: env value contains NUL"));
        }
        if self.principals.is_empty() {
            return Err(format!("profile `{profile_id}`: principals is empty"));
        }
        for principal in &self.principals {
            if !principal.starts_with("did:") || principal.contains('*') {
                return Err(format!(
                    "profile `{profile_id}`: principal `{principal}` must be an exact Agent DID"
                ));
            }
        }
        let ops = self.ops_set();
        if ops.len() != self.ops.len() {
            return Err(format!("profile `{profile_id}`: duplicated ops"));
        }
        if !ops.contains(&ExecutorOp::OpenStream) {
            return Err(format!(
                "profile `{profile_id}`: ops must include open_stream"
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExecutorLimits {
    pub max_streams: u32,
    pub max_concurrency: u32,
    pub max_execution_ms: u64,
    pub max_output_bytes_per_stream: u64,
    pub max_file_bytes: u64,
    pub max_computer_image_bytes: u64,
    pub result_retention_secs: u64,
    pub max_records: u64,
    pub max_store_bytes: u64,
    #[serde(skip_serializing_if = "default_transfer_limit")]
    pub max_transfer_bytes: u64,
}

fn default_transfer_limit(bytes: &u64) -> bool {
    *bytes == ExecutorLimits::default().max_transfer_bytes
}

impl Default for ExecutorLimits {
    fn default() -> Self {
        Self {
            max_streams: 4,
            max_concurrency: 8,
            max_execution_ms: 3_600_000,
            max_output_bytes_per_stream: 8 * 1024 * 1024,
            max_file_bytes: 1024 * 1024,
            max_computer_image_bytes: 8 * 1024 * 1024,
            result_retention_secs: 7 * 24 * 3600,
            max_records: 100_000,
            max_store_bytes: 2 * 1024 * 1024 * 1024,
            max_transfer_bytes: 2 * 1024 * 1024 * 1024,
        }
    }
}

impl ExecutorLimits {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_streams == 0
            || self.max_concurrency == 0
            || self.max_execution_ms == 0
            || self.max_output_bytes_per_stream == 0
            || self.max_file_bytes == 0
            || self.max_computer_image_bytes == 0
            || self.result_retention_secs == 0
            || self.max_records == 0
            || self.max_store_bytes == 0
            || self.max_transfer_bytes == 0
        {
            return Err("executor limits must all be positive".to_string());
        }
        if self.max_computer_image_bytes > crate::COMPUTER_MAX_IMAGE_BYTES as u64 {
            return Err(format!(
                "max_computer_image_bytes must not exceed {}",
                crate::COMPUTER_MAX_IMAGE_BYTES
            ));
        }
        Ok(())
    }
}

/// Node policy for the Agents of the node's owner (integration TODO §0 R4):
/// whether they get a profile on this node without the administrator
/// writing one per Agent, and what that profile grants: this node as a
/// runtime. Every Agent that enabled the node gets the same profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerAgentsPolicy {
    pub enabled: bool,
    pub workdir_roots: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Operations granted at most. AIWS jobs always require an explicit grant.
    #[serde(default, deserialize_with = "read_policy_ops")]
    pub ops: Vec<ExecutorOp>,
    /// ComputerUse granted.
    #[serde(default)]
    pub computer: ComputerAccess,
    /// Form A-system nodes switch to this OS identity; desktop nodes omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_as: Option<ExecutorRunAs>,
}

/// An empty list grants every operation, so a list that only named
/// `aiws_job` keeps the control operations.
fn read_policy_ops<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<ExecutorOp>, D::Error> {
    let names = Vec::<String>::deserialize(deserializer)?;
    let listed = !names.is_empty();
    let ops = known_ops::<D::Error>(names)?;
    Ok(if listed && ops.is_empty() { vec![ExecutorOp::OpenStream] } else { ops })
}

impl OwnerAgentsPolicy {
    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        let probe = ExecutorProfile {
            run_as: self.run_as.clone(),
            workdir_roots: self.workdir_roots.clone(),
            env: self.env.clone(),
            principals: vec!["did:owner-agents".into()],
            ops: self.effective_ops(),
        };
        probe.validate("owner-agents")
    }

    /// The ops the policy grants, control ops always included.
    pub fn effective_ops(&self) -> Vec<ExecutorOp> {
        let mut ops: BTreeSet<ExecutorOp> = if self.ops.is_empty() {
            ExecutorOp::ALL.into_iter().filter(|op| *op != ExecutorOp::AiwsJob).collect()
        } else {
            self.ops.iter().copied().collect()
        };
        ops.extend([ExecutorOp::OpenStream, ExecutorOp::Describe, ExecutorOp::Query, ExecutorOp::Cancel]);
        ops.retain(|op| self.computer.allows(*op));
        ops.into_iter().collect()
    }

    /// The profile of one owner Agent on this node.
    pub fn profile_for(&self, agent_did: &str) -> ExecutorProfile {
        ExecutorProfile {
            run_as: self.run_as.clone(),
            workdir_roots: self.workdir_roots.clone(),
            env: self.env.clone(),
            principals: vec![agent_did.to_string()],
            ops: self.effective_ops(),
        }
    }
}

/// Administrator input at `nodes/<node>/settings` → `executor`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "StoredExecutorSettings")]
pub struct ExecutorSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub allowed_devices: Vec<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, ExecutorProfile>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aiws_dirs: BTreeMap<String, AiwsNodeDirectory>,
    /// Absent: the node was never initialized for the owner's Agents;
    /// `enabled = false`: the administrator closed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_agents: Option<OwnerAgentsPolicy>,
    #[serde(default)]
    pub limits: ExecutorLimits,
}

/// The settings as saved. AIWS jobs, removed on 2026-12-31, had a directory
/// registry and one profile per workspace here: both are left out, and the
/// next save drops them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredExecutorSettings {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    allowed_devices: Vec<String>,
    #[serde(default)]
    profiles: BTreeMap<String, ExecutorProfile>,
    #[serde(default, rename = "aiws_dirs")]
    _aiws_dirs: IgnoredAny,
    #[serde(default)]
    owner_agents: Option<OwnerAgentsPolicy>,
    #[serde(default)]
    limits: ExecutorLimits,
}

impl From<StoredExecutorSettings> for ExecutorSettings {
    fn from(mut stored: StoredExecutorSettings) -> Self {
        stored.profiles.retain(|id, _| !id.strip_prefix("aiws-ws-").is_some_and(|hash| hash.len() == 32));
        Self {
            enabled: stored.enabled,
            allowed_devices: stored.allowed_devices,
            profiles: stored.profiles,
            aiws_dirs: BTreeMap::new(),
            owner_agents: stored.owner_agents,
            limits: stored.limits,
        }
    }
}

impl ExecutorSettings {
    pub fn owner_agents_open(&self) -> bool {
        self.owner_agents.as_ref().is_some_and(|p| p.enabled)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        if self.profiles.is_empty() && !self.owner_agents_open() {
            return Err("executor enabled without profiles".to_string());
        }
        if let Some(policy) = &self.owner_agents {
            policy.validate()?;
        }
        // With the owner's Agents the node itself is always an allowed
        // source; the administrator may add more.
        if !(self.allowed_devices.is_empty() && self.owner_agents_open()) {
            validate_allowed_devices(&self.allowed_devices)?;
        }
        for (profile_id, profile) in &self.profiles {
            profile.validate(profile_id)?;
        }
        self.limits.validate()
    }
}

pub struct AiwsNodeAccount<'a> {
    pub run_as: Option<&'a ExecutorRunAs>,
    pub roots: &'a [String],
    pub isolated: bool,
}

pub fn aiws_node_account_and_roots<'a>(
    executor: &'a ExecutorSettings,
    agent_did: &str,
    coding: bool,
) -> Option<AiwsNodeAccount<'a>> {
    let owner = executor.owner_agents.as_ref()?;
    if !executor.enabled
        || !owner.enabled
        || !agent_did.starts_with("did:")
        || agent_did.contains('*')
        || executor.profiles.contains_key(&owner_agent_profile_id(agent_did))
        || !owner.effective_ops().contains(&ExecutorOp::Exec)
    {
        return None;
    }
    owner.validate().ok()?;
    let isolated = owner.env.get("AIWS_ISOLATED").is_some_and(|v| v == "1");
    if isolated && !coding {
        return None;
    }
    if coding && !isolated {
        if let Some(dedicated) = executor.profiles.get("aiws-coding") {
            dedicated.validate("aiws-coding").ok()?;
            let separate = dedicated.run_as.as_ref()?;
            if separate.uid == owner.run_as.as_ref()?.uid
                || dedicated.ops != [ExecutorOp::OpenStream]
                || !dedicated.principals.iter().any(|p| p == agent_did)
                || dedicated.env.get("AIWS_ISOLATED")?.as_str() != "1"
            {
                return None;
            }
            return Some(AiwsNodeAccount {
                run_as: Some(separate),
                roots: &dedicated.workdir_roots,
                isolated: true,
            });
        }
    }
    Some(AiwsNodeAccount {
        run_as: owner.run_as.as_ref(),
        roots: &owner.workdir_roots,
        isolated,
    })
}

pub fn aiws_node_profile_is_coding(
    node_did: &str,
    id: &str,
    profile: &ExecutorProfile,
) -> Option<bool> {
    let [agent] = profile.principals.as_slice() else {
        return None;
    };
    if profile.workdir_roots.len() != 1 {
        return None;
    }
    let kind = profile.env.get("AIWS_JOB_KIND").map(String::as_str);
    let coding = match (kind, profile.env.get("AIWS_ISOLATED")?.as_str()) {
        (Some("coding"), "0") | (None, "1") => true,
        (None, "0") => false,
        _ => return None,
    };
    let workspace = profile.env.get("AIWS_WORKSPACES")?;
    let repos = profile.env.get("AIWS_REPOS")?;
    if workspace.is_empty()
        || workspace.contains([',', '*'])
        || workspace.trim() != workspace
        || repos.contains('*')
        || repos.split(',').any(|repo| repo.trim().is_empty())
        || id != aiws_node_profile_id(node_did, agent, workspace, coding)
        || profile.validate(id).is_err()
        || !profile.ops.contains(&ExecutorOp::AiwsJob)
        || !profile.ops.iter().all(|op| AIWS_NODE_PROFILE_OPS.contains(op))
    {
        return None;
    }
    Some(coding)
}

pub fn aiws_node_profile_active(
    executor: &ExecutorSettings,
    node_did: &str,
    id: &str,
    profile: &ExecutorProfile,
) -> bool {
    let Some(coding) = aiws_node_profile_is_coding(node_did, id, profile) else {
        return false;
    };
    let agent = &profile.principals[0];
    let Some(account) = aiws_node_account_and_roots(executor, agent, coding) else {
        return false;
    };
    let node_path = |path: &str| {
        if path.starts_with('/') {
            std::path::PathBuf::from(path)
        } else {
            std::path::PathBuf::from(path.replace('\\', "/"))
        }
    };
    let workspace = &profile.env["AIWS_WORKSPACES"];
    let key = aiws_node_directory_id(node_did, workspace, coding);
    let name = match executor.aiws_dirs.get(&key) {
        Some(registration @ AiwsNodeDirectory::V1 { root, run_as, .. }) => {
            if root != &profile.workdir_roots[0] || run_as != &profile.run_as {
                return false;
            }
            registration.name(node_did, workspace, coding)
        }
        None => id.to_string(),
    };
    let dir = node_path(&profile.workdir_roots[0]);
    profile.run_as.as_ref() == account.run_as
        && (profile.env["AIWS_ISOLATED"] == "1") == account.isolated
        && profile.env.get("AIWS_DIRECTORY").map_or(id, String::as_str) == name
        && dir.ends_with(std::path::Path::new(".buckyos-aiws").join(name))
        && account
            .roots
            .iter()
            .any(|base| dir.starts_with(node_path(base)))
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct NodeSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor: Option<ExecutorSettings>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutorPrincipalBinding {
    pub app_instance_id: AppInstanceId,
    pub agent_generation: u64,
    pub binding_generation: u64,
    pub enabled: bool,
    pub app_installed: bool,
    pub permission_mode: AgentPermissionMode,
}

/// Scheduler-derived authorization snapshot at `nodes/<node>/config` → `executor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutorConfig {
    pub enabled: bool,
    pub revision: String,
    pub generation: u64,
    pub auth_valid_until_ms: u64,
    #[serde(default)]
    pub allowed_devices: Vec<String>,
    #[serde(default)]
    pub principal_bindings: BTreeMap<String, ExecutorPrincipalBinding>,
    #[serde(default)]
    pub profiles: BTreeMap<String, ExecutorProfile>,
    #[serde(default)]
    pub limits: ExecutorLimits,
}

impl ExecutorConfig {
    pub fn validate(&self) -> Result<(), String> {
        self.validate_execution()?;
        if self.enabled {
            validate_allowed_devices(&self.allowed_devices)?;
        }
        Ok(())
    }

    pub fn validate_execution(&self) -> Result<(), String> {
        if self.generation == 0 || !self.revision.starts_with("sha256:") {
            return Err("executor config lacks revision/generation".to_string());
        }
        if !self.enabled {
            return Ok(());
        }
        if self.profiles.is_empty() {
            return Err("executor enabled without profiles".to_string());
        }
        for (profile_id, profile) in &self.profiles {
            profile.validate(profile_id)?;
        }
        for (agent_did, binding) in &self.principal_bindings {
            if !agent_did.starts_with("did:") {
                return Err(format!("invalid principal binding key `{agent_did}`"));
            }
            if binding.agent_generation == 0 || binding.binding_generation == 0 {
                return Err(format!("principal `{agent_did}` binding lacks generation"));
            }
        }
        self.limits.validate()
    }

    pub fn is_open(&self) -> bool {
        self.enabled && !self.profiles.is_empty()
    }

    /// Operations an Agent may use on a profile, before RBAC and host capability.
    pub fn granted_ops(&self, profile_id: &str, agent_did: &str) -> BTreeSet<ExecutorOp> {
        let Some(profile) = self.profiles.get(profile_id) else {
            return BTreeSet::new();
        };
        let Some(binding) = self.principal_bindings.get(agent_did) else {
            return BTreeSet::new();
        };
        if !self.enabled
            || !binding.enabled
            || !binding.app_installed
            || !profile.principals.iter().any(|p| p == agent_did)
        {
            return BTreeSet::new();
        }
        profile
            .ops
            .iter()
            .copied()
            .filter(|op| op.allowed_by(binding.permission_mode))
            .collect()
    }
}

/// `sha256:<hex>` over the JSON encoding of an input made of ordered maps.
pub fn executor_revision<T: Serialize>(inputs: &T) -> String {
    let bytes = serde_json::to_vec(inputs).unwrap_or_default();
    format!("sha256:{}", hex_lower(&Sha256::digest(&bytes)))
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}

fn validate_allowed_devices(devices: &[String]) -> Result<(), String> {
    if devices.is_empty() {
        return Err("executor allowed_devices is empty".to_string());
    }
    for device in devices {
        if !device.starts_with("did:")
            || device.contains('*')
            || device
                .chars()
                .any(|c| c.is_whitespace() || c == '"' || c == '\\')
        {
            return Err(format!(
                "allowed device `{device}` must be an exact device DID"
            ));
        }
    }
    Ok(())
}

/// Absolute path on a node of any supported OS: `/...` or `C:\...` / `C:/...`.
/// The node checks it again against its own path rules.
pub fn is_absolute_node_path(path: &str) -> bool {
    if path.contains('\0') {
        return false;
    }
    let b = path.as_bytes();
    path.starts_with('/')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
}

pub fn is_valid_profile_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn is_valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b) if b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Set by the executor for every `exec`: the `call_id` and `run_id` the
/// operation was submitted under (never taken from `env_overrides`).
pub const ENV_EXECUTOR_CALL_ID: &str = "EXECUTOR_CALL_ID";
pub const ENV_EXECUTOR_RUN_ID: &str = "EXECUTOR_RUN_ID";

/// Identity and control-side variables never reach a worker.
pub fn is_forbidden_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    // The run and tool call a command runs for: ids, not credentials (with
    // each other an idempotency key of what the command creates, e.g. an
    // `ask_user` question).
    if matches!(upper.as_str(), "XLLM_RUN_ID" | "XLLM_CALL_ID") {
        return false;
    }
    upper.starts_with("BUCKYOS_")
        || upper.starts_with("OPENDAN_")
        || upper.starts_with("XLLM_")
        || matches!(upper.as_str(), "SESSION_TOKEN" | "APP_TOKEN")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_and_call_ids_pass_while_credentials_do_not() {
        assert!(!is_forbidden_env_name("XLLM_RUN_ID"));
        assert!(!is_forbidden_env_name("XLLM_CALL_ID"));
        assert!(is_forbidden_env_name("XLLM_TASK_ENDPOINT"));
        assert!(is_forbidden_env_name("BUCKYOS_APPCLIENT_SESSION_TOKEN"));
        assert!(is_forbidden_env_name("session_token"));
    }

    fn profile() -> ExecutorProfile {
        ExecutorProfile {
            run_as: Some(ExecutorRunAs {
                uid: 1001,
                gid: 1001,
            }),
            workdir_roots: vec!["/home/owner/ws".into()],
            env: BTreeMap::from([("PATH".into(), "/usr/bin:/bin".into())]),
            principals: vec!["did:web:jarvis.test.buckyos.io".into()],
            ops: vec![ExecutorOp::OpenStream, ExecutorOp::Exec, ExecutorOp::Read],
        }
    }

    #[test]
    fn aiws_profile_ids_bind_the_whole_scope_and_reserve_only_canonical_ids() {
        let agent = "did:web:jarvis.test.buckyos.io";
        let id = aiws_node_profile_id("did:dev:a", agent, "ws_1", false);
        assert_eq!(id, "aiws-ws-8e48db8303998e54b2535685f7ad3cba");
        assert!(is_aiws_node_profile_id(&id));
        assert!(is_valid_profile_id(&id));
        assert_ne!(id, aiws_node_profile_id("did:dev:a", agent, "ws_1", true));
        assert_ne!(id, aiws_node_profile_id("did:dev:b", agent, "ws_1", false));
        assert_ne!(id, aiws_node_profile_id("did:dev:a", agent, "ws_2", false));
        assert_ne!(
            aiws_node_profile_id("a:b", "c", "d", true),
            aiws_node_profile_id("a", "b:c", "d", true),
        );
        assert!(!is_aiws_node_profile_id(&id[..id.len() - 1]));
        assert!(!is_aiws_node_profile_id(&format!("{id}0")));
        assert!(!is_aiws_node_profile_id(&id.replace('8', "g")));
        assert!(!is_aiws_node_profile_id(&format!("aiws-ws-{}", "F".repeat(32))));
        assert!(!is_aiws_node_profile_id("aiws-coding"));
    }

    #[test]
    fn aiws_directory_ids_are_stable_for_the_device_workspace_and_role() {
        let name = aiws_node_directory_id("did:dev:a", "ws_1", false);
        assert_eq!(name, "aiws-dir-17930f89655f2d521d5364492e5172b2");
        assert!(is_aiws_node_directory_id(&name));
        assert!(!is_aiws_node_profile_id(&name));
        assert!(!is_aiws_node_directory_id(&name.to_uppercase()));
        assert_ne!(name, aiws_node_directory_id("did:dev:b", "ws_1", false));
        assert_ne!(name, aiws_node_directory_id("did:dev:a", "ws_2", false));
        assert_ne!(name, aiws_node_directory_id("did:dev:a", "ws_1", true));
    }

    #[test]
    fn aiws_roles_share_the_owner_unless_a_dedicated_policy_applies() {
        let agent = "did:web:jarvis.test.buckyos.io";
        let mut settings = ExecutorSettings {
            enabled: true,
            owner_agents: Some(OwnerAgentsPolicy {
                enabled: true,
                workdir_roots: vec!["/home/owner".into()],
                env: BTreeMap::new(),
                ops: vec![],
                computer: ComputerAccess::None,
                run_as: profile().run_as,
            }),
            ..ExecutorSettings::default()
        };
        let account = |s: &ExecutorSettings, coding| {
            aiws_node_account_and_roots(s, agent, coding)
                .map(|a| (a.run_as.map(|u| u.uid), a.roots[0].clone(), a.isolated))
        };
        for coding in [false, true] {
            assert_eq!(account(&settings, coding), Some((Some(1001), "/home/owner".into(), false)));
            let mut desktop = settings.clone();
            desktop.owner_agents.as_mut().unwrap().run_as = None;
            assert_eq!(account(&desktop, coding), Some((None, "/home/owner".into(), false)));
        }
        let mut coding = profile();
        coding.workdir_roots = vec!["/home/coding".into()];
        coding.env.insert("AIWS_ISOLATED".into(), "1".into());
        coding.ops = vec![ExecutorOp::OpenStream];
        settings.profiles.insert("aiws-coding".into(), coding);
        assert_eq!(account(&settings, true), None);
        settings.profiles.get_mut("aiws-coding").unwrap().run_as =
            Some(ExecutorRunAs { uid: 1002, gid: 1002 });
        assert_eq!(account(&settings, true), Some((Some(1002), "/home/coding".into(), true)));
        assert!(aiws_node_account_and_roots(&settings, "did:web:other", true).is_none());
        let reject = |edit: fn(&mut ExecutorProfile)| {
            let mut invalid = settings.clone();
            edit(invalid.profiles.get_mut("aiws-coding").unwrap());
            assert_eq!(account(&invalid, true), None);
        };
        reject(|p| p.run_as = None);
        reject(|p| p.run_as.as_mut().unwrap().uid = 0);
        reject(|p| p.run_as.as_mut().unwrap().gid = 0);
        reject(|p| p.ops.push(ExecutorOp::Exec));
        reject(|p| p.env.clear());
        reject(|p| p.workdir_roots.clear());
        let reject_both = |edit: fn(&mut OwnerAgentsPolicy)| {
            let mut invalid = settings.clone();
            edit(invalid.owner_agents.as_mut().unwrap());
            assert_eq!(account(&invalid, true), None);
            assert_eq!(account(&invalid, false), None);
        };
        let mut desktop = settings.clone();
        desktop.owner_agents.as_mut().unwrap().run_as = None;
        assert_eq!(account(&desktop, true), None);
        reject_both(|p| p.run_as.as_mut().unwrap().uid = 0);
        reject_both(|p| p.run_as.as_mut().unwrap().gid = 0);
        reject_both(|p| p.ops = vec![ExecutorOp::Read]);
        reject_both(|p| p.enabled = false);
        settings.profiles.insert(owner_agent_profile_id(agent), profile());
        assert_eq!(account(&settings, true), None);
        assert_eq!(account(&settings, false), None);
        settings.profiles.clear();
        settings.owner_agents.as_mut().unwrap().env.insert("AIWS_ISOLATED".into(), "1".into());
        assert_eq!(account(&settings, false), None);
        assert_eq!(account(&settings, true), Some((Some(1001), "/home/owner".into(), true)));
    }

    #[test]
    fn settings_reject_unknown_fields_and_open_profiles() {
        let raw = serde_json::json!({"enabled": true, "allowed_devices": ["did:dev:a"], "profiles": {}, "extra": 1});
        assert!(serde_json::from_value::<ExecutorSettings>(raw).is_err());

        let mut settings = ExecutorSettings {
            enabled: true,
            allowed_devices: vec!["did:dev:a".into()],
            aiws_dirs: BTreeMap::new(),
            profiles: BTreeMap::from([("dev".into(), profile())]),
            owner_agents: None,
            limits: ExecutorLimits::default(),
        };
        settings.validate().unwrap();

        settings
            .profiles
            .get_mut("dev")
            .unwrap()
            .run_as
            .as_mut()
            .unwrap()
            .uid = 0;
        assert!(settings.validate().is_err());
        settings.profiles.get_mut("dev").unwrap().run_as = None;
        settings.validate().unwrap();
        settings.profiles.get_mut("dev").unwrap().workdir_roots =
            vec![r"C:\Users\owner\ws".into(), "D:/data".into()];
        settings.validate().unwrap();
        for root in [r"C:\Users\..\ws", r"\\server\share", "C:ws", "ws"] {
            settings.profiles.get_mut("dev").unwrap().workdir_roots = vec![root.into()];
            assert!(settings.validate().is_err(), "{root}");
        }
        settings.profiles.get_mut("dev").unwrap().workdir_roots = vec!["/home/owner/ws".into()];
        settings.profiles.get_mut("dev").unwrap().principals = vec!["*".into()];
        assert!(settings.validate().is_err());
        settings.profiles.get_mut("dev").unwrap().principals =
            vec!["did:web:jarvis.test.buckyos.io".into()];
        settings
            .profiles
            .get_mut("dev")
            .unwrap()
            .env
            .insert("BUCKYOS_ROOT".into(), "/opt".into());
        assert!(settings.validate().is_err());
        settings.profiles.get_mut("dev").unwrap().env.clear();
        settings.allowed_devices.clear();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn settings_saved_with_aiws_jobs_are_read_without_them_and_saved_clean() {
        let job_profile = format!("aiws-ws-{}", "8".repeat(32));
        let owner = serde_json::json!({
            "enabled": true, "workdir_roots": ["/home/owner"], "env": {}, "computer": "none",
            "ops": ["exec", "aiws_job", "read"], "run_as": {"uid": 1001, "gid": 1001}
        });
        let saved = serde_json::json!({
            "enabled": true,
            "allowed_devices": [],
            "profiles": {
                "dev": {"workdir_roots": ["/srv"], "principals": ["did:web:a"], "ops": ["open_stream", "aiws_job", "exec"]},
                "aiws-ws-own": {"workdir_roots": ["/srv"], "principals": ["did:web:a"], "ops": ["open_stream"]},
                &job_profile: {
                    "run_as": {"uid": 1001, "gid": 1001},
                    "workdir_roots": [format!("/home/owner/.buckyos-aiws/{job_profile}")],
                    "env": {"AIWS_WORKSPACES": "ws_1", "AIWS_REPOS": "team/project", "AIWS_ISOLATED": "0"},
                    "principals": ["did:web:a"],
                    "ops": ["open_stream", "describe", "aiws_job", "query", "cancel"]
                }
            },
            "aiws_dirs": {"aiws-dir-17930f89655f2d521d5364492e5172b2": {
                "schema": "aiws.directory/1", "root": "/home/owner/.buckyos-aiws/x", "run_as": {"uid": 1001, "gid": 1001}
            }},
            "owner_agents": owner,
            "limits": {}
        });
        let settings: NodeSettings = serde_json::from_value(serde_json::json!({"executor": saved})).unwrap();
        let executor = settings.executor.as_ref().unwrap();
        executor.validate().unwrap();
        assert_eq!(executor.profiles.keys().collect::<Vec<_>>(), ["aiws-ws-own", "dev"]);
        assert_eq!(executor.profiles["dev"].ops, [ExecutorOp::OpenStream, ExecutorOp::Exec]);
        let policy = executor.owner_agents.as_ref().unwrap();
        assert_eq!(policy.ops, [ExecutorOp::Exec, ExecutorOp::Read]);
        let next = serde_json::to_string(&settings).unwrap();
        assert!(!next.contains("aiws_") && !next.contains(&job_profile), "{next}");
        assert_eq!(serde_json::from_str::<NodeSettings>(&next).unwrap(), settings);

        let mut only_jobs = saved.clone();
        only_jobs["owner_agents"]["ops"] = serde_json::json!(["aiws_job"]);
        let policy = serde_json::from_value::<ExecutorSettings>(only_jobs).unwrap().owner_agents.unwrap();
        assert!(!policy.effective_ops().contains(&ExecutorOp::Exec), "an empty list would grant everything");

        for (path, value) in [
            ("/owner_agents/ops", serde_json::json!(["exec", "job"])),
            ("/owner_agents/aiws_dirs", serde_json::json!({})),
            ("/profiles/dev/ops", serde_json::json!(["open_stream", "job"])),
            ("/profiles/dev/aiws_dirs", serde_json::json!({})),
            ("/other_dirs", serde_json::json!({})),
        ] {
            let mut invalid = saved.clone();
            let (parent, name) = path.rsplit_once('/').unwrap();
            invalid.pointer_mut(parent).unwrap()[name] = value;
            assert!(serde_json::from_value::<ExecutorSettings>(invalid).is_err(), "{path}");
        }
    }

    #[test]
    fn owner_agents_policy_opens_the_node_without_profiles_and_sets_computer() {
        let mut settings = ExecutorSettings {
            enabled: true,
            allowed_devices: vec!["did:dev:a".into()],
            aiws_dirs: BTreeMap::new(),
            profiles: BTreeMap::new(),
            owner_agents: Some(OwnerAgentsPolicy {
                enabled: true,
                workdir_roots: vec![r"C:\Users\owner".into()],
                env: BTreeMap::new(),
                ops: Vec::new(),
                computer: ComputerAccess::Observe,
                run_as: None,
            }),
            limits: ExecutorLimits::default(),
        };
        settings.validate().unwrap();
        let profile = settings
            .owner_agents
            .as_ref()
            .unwrap()
            .profile_for("did:web:jarvis.test.buckyos.io");
        assert!(profile.ops.contains(&ExecutorOp::ComputerObserve));
        assert!(!profile.ops.contains(&ExecutorOp::ComputerAct));
        assert_eq!(profile.computer(), ComputerAccess::Observe);
        let headless: Vec<ExecutorOp> = profile.ops.iter().copied().filter(|op| !op.is_computer()).collect();
        assert_eq!(ComputerAccess::of_ops(&headless), ComputerAccess::None);
        assert_eq!(ComputerAccess::of_ops(&[ExecutorOp::ComputerAct, ExecutorOp::ComputerInspect]), ComputerAccess::Control);
        assert!(profile.ops.contains(&ExecutorOp::Mkdir) && profile.ops.contains(&ExecutorOp::Stat));
        assert!(profile.ops.contains(&ExecutorOp::Rename) && profile.ops.contains(&ExecutorOp::Remove));
        assert!(!profile.ops.contains(&ExecutorOp::AiwsJob));
        profile.validate(&owner_agent_profile_id("did:web:jarvis.test.buckyos.io")).unwrap();
        settings.owner_agents.as_mut().unwrap().computer = ComputerAccess::None;
        let none = settings.owner_agents.as_ref().unwrap().profile_for("did:web:a");
        assert!(!none.ops.iter().any(|op| op.is_computer()) && none.computer() == ComputerAccess::None);

        settings.owner_agents.as_mut().unwrap().enabled = false;
        assert!(settings.validate().is_err(), "closed policy and no profiles");
        settings.owner_agents.as_mut().unwrap().workdir_roots.clear();
        settings.owner_agents.as_mut().unwrap().enabled = true;
        assert!(settings.validate().is_err(), "roots are required");
    }

    #[test]
    fn read_only_agents_lose_mutating_ops() {
        let agent = "did:web:jarvis.test.buckyos.io".to_string();
        let mut config = ExecutorConfig {
            enabled: true,
            revision: "sha256:00".into(),
            generation: 1,
            auth_valid_until_ms: 1,
            allowed_devices: vec!["did:dev:a".into()],
            principal_bindings: BTreeMap::from([(
                agent.clone(),
                ExecutorPrincipalBinding {
                    app_instance_id: "jarvis.test.buckyos.io@devtest".parse().unwrap(),
                    agent_generation: 1,
                    binding_generation: 1,
                    enabled: true,
                    app_installed: true,
                    permission_mode: AgentPermissionMode::ReadOnly,
                },
            )]),
            profiles: BTreeMap::from([("dev".into(), profile())]),
            limits: ExecutorLimits::default(),
        };
        config.validate().unwrap();
        let ops = config.granted_ops("dev", &agent);
        assert!(ops.contains(&ExecutorOp::Read));
        assert!(!ops.contains(&ExecutorOp::Exec));
        assert!(!ExecutorOp::AiwsJob.allowed_by(AgentPermissionMode::ReadOnly));
        assert!(!ExecutorOp::Rename.allowed_by(AgentPermissionMode::ReadOnly));
        assert!(!ExecutorOp::Remove.allowed_by(AgentPermissionMode::ReadOnly));

        config.principal_bindings.get_mut(&agent).unwrap().enabled = false;
        assert!(config.granted_ops("dev", &agent).is_empty());
    }

    #[test]
    fn transfer_limit_is_independent_and_default_limits_keep_the_wire_shape() {
        let mut limits: ExecutorLimits = serde_json::from_value(serde_json::json!({"max_store_bytes": 4096})).unwrap();
        assert_eq!(limits.max_transfer_bytes, 2 * 1024 * 1024 * 1024);
        assert!(serde_json::to_value(&limits).unwrap().get("max_transfer_bytes").is_none());
        limits.max_transfer_bytes = 123;
        assert_eq!(serde_json::to_value(&limits).unwrap()["max_transfer_bytes"], 123);
        limits.max_transfer_bytes = 0;
        assert!(limits.validate().is_err());
    }

    #[test]
    fn computer_image_limit_defaults_apart_from_files_and_stays_within_the_protocol_cap() {
        let limits: ExecutorLimits =
            serde_json::from_value(serde_json::json!({"max_file_bytes": 4096})).unwrap();
        assert_eq!(limits.max_computer_image_bytes, 8 * 1024 * 1024);
        limits.validate().unwrap();
        let mut limits = ExecutorLimits {
            max_computer_image_bytes: crate::COMPUTER_MAX_IMAGE_BYTES as u64,
            ..Default::default()
        };
        limits.validate().unwrap();
        limits.max_computer_image_bytes += 1;
        assert!(limits.validate().is_err());
        limits.max_computer_image_bytes = 0;
        assert!(limits.validate().is_err());
    }

    #[test]
    fn node_config_without_executor_still_parses() {
        let raw = serde_json::json!({
            "node_id": "ood1", "node_did": "did:bns:ood1",
            "kernel": {}, "apps": {}, "frame_services": {}, "state": "running"
        });
        let config: crate::NodeConfig = serde_json::from_value(raw).unwrap();
        assert!(config.executor.is_none());
    }
}
