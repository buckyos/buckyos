use crate::{
    AgentId, AppId, AppInstanceId, AppType, DeploymentIdentity, PermissionItem, ServiceSpecConfig,
    SubPkgDesc,
};
use name_lib::{AgentDocument, DID};
use ndn_lib::{build_named_object_by_json, ObjId};
use package_lib::PackageId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const APP_REGISTRY_SCHEMA_VERSION: u32 = 1;
pub const AGENT_SPEC_SCHEMA_VERSION: u32 = 1;
pub const NODE_EXECUTION_SPEC_SCHEMA_VERSION: u32 = 1;
pub const AGENT_SETTINGS_SCHEMA_VERSION: u32 = 1;
pub const APP_REGISTRY_KEY: &str = "system/app_registry";
pub const ZONE_OWNER_USER_ID_KEY: &str = "system/zone_owner_user_id";
pub const MAX_ALLOCATABLE_APP_INDEX: u16 = 3470;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppAllocation {
    pub app_did: DID,
    pub app_name: String,
    pub allocated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppInstanceAllocation {
    pub app_id: AppId,
    pub owner_user_id: String,
    pub app_host_name: String,
    pub app_index: u16,
    pub allocated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppRegistry {
    pub schema_version: u32,
    pub next_app_index: u32,
    pub apps: BTreeMap<AppId, AppAllocation>,
    pub instances: BTreeMap<AppInstanceId, AppInstanceAllocation>,
    pub updated_at: u64,
}

impl Default for AppRegistry {
    fn default() -> Self {
        Self {
            schema_version: APP_REGISTRY_SCHEMA_VERSION,
            next_app_index: 1,
            apps: BTreeMap::new(),
            instances: BTreeMap::new(),
            updated_at: 0,
        }
    }
}

impl AppRegistry {
    pub fn validate(&self, reserved_hostnames: &BTreeSet<String>) -> Result<(), String> {
        if self.schema_version != APP_REGISTRY_SCHEMA_VERSION {
            return Err(format!(
                "unsupported AppRegistry schema_version {}",
                self.schema_version
            ));
        }
        if self.next_app_index == 0 || self.next_app_index > MAX_ALLOCATABLE_APP_INDEX as u32 + 1 {
            return Err("AppRegistry next_app_index is outside the allocatable range".into());
        }

        let mut app_names = BTreeMap::<&str, &AppId>::new();
        for (app_id, allocation) in &self.apps {
            if AppId::from_app_did(&allocation.app_did).as_ref() != Ok(app_id) {
                return Err(format!(
                    "AppRegistry app key `{app_id}` does not match app_did"
                ));
            }
            validate_dns_label(&allocation.app_name)?;
            if reserved_hostnames.contains(&allocation.app_name) {
                return Err(format!("reserved app_name `{}`", allocation.app_name));
            }
            if app_names.insert(&allocation.app_name, app_id).is_some() {
                return Err(format!("duplicate app_name `{}`", allocation.app_name));
            }
        }

        let mut hostnames = BTreeMap::<&str, &AppInstanceId>::new();
        let mut indexes = BTreeSet::new();
        for (instance_id, allocation) in &self.instances {
            if instance_id.app_id() != &allocation.app_id
                || instance_id.owner_user_id() != allocation.owner_user_id
            {
                return Err(format!(
                    "AppRegistry instance key `{instance_id}` does not match allocation"
                ));
            }
            let app = self.apps.get(&allocation.app_id).ok_or_else(|| {
                format!("AppRegistry instance `{instance_id}` references a missing app")
            })?;
            validate_dns_label(&allocation.app_host_name)?;
            if reserved_hostnames.contains(&allocation.app_host_name) {
                return Err(format!(
                    "reserved app_host_name `{}`",
                    allocation.app_host_name
                ));
            }
            if let Some(other_app_id) = app_names.get(allocation.app_host_name.as_str()) {
                if *other_app_id != &allocation.app_id || allocation.app_host_name != app.app_name {
                    return Err(format!(
                        "app_host_name `{}` conflicts with an AppName",
                        allocation.app_host_name
                    ));
                }
            }
            if hostnames
                .insert(&allocation.app_host_name, instance_id)
                .is_some()
            {
                return Err(format!(
                    "duplicate app_host_name `{}`",
                    allocation.app_host_name
                ));
            }
            if allocation.app_index == 0
                || allocation.app_index > MAX_ALLOCATABLE_APP_INDEX
                || !indexes.insert(allocation.app_index)
            {
                return Err(format!(
                    "invalid or duplicate app_index {}",
                    allocation.app_index
                ));
            }
        }
        Ok(())
    }

    pub fn allocate(
        &mut self,
        app_did: &DID,
        owner_user_id: &str,
        zone_owner_user_id: &str,
        reserved_hostnames: &BTreeSet<String>,
        allocated_at: u64,
    ) -> Result<(AppInstanceId, AppInstanceAllocation), String> {
        self.validate(reserved_hostnames)?;
        let app_id = AppId::from_app_did(app_did)?;
        if !self.apps.contains_key(&app_id) {
            let app_name = self.allocate_app_name(app_did, &app_id, reserved_hostnames)?;
            self.apps.insert(
                app_id.clone(),
                AppAllocation {
                    app_did: app_did.clone(),
                    app_name,
                    allocated_at,
                },
            );
        }
        let instance_id = AppInstanceId::new(app_id.clone(), owner_user_id)?;
        if let Some(allocation) = self.instances.get(&instance_id) {
            return Ok((instance_id, allocation.clone()));
        }
        if self.next_app_index > MAX_ALLOCATABLE_APP_INDEX as u32 {
            return Err("AppIndex capacity exhausted".into());
        }

        let app_name = self.apps[&app_id].app_name.clone();
        let owner_label = owner_dns_label(owner_user_id);
        let preferred = if owner_user_id == zone_owner_user_id {
            app_name.clone()
        } else {
            fit_dns_label(
                &format!("{app_name}-{owner_label}"),
                instance_id.to_string().as_bytes(),
            )
        };
        let app_host_name =
            self.first_available_hostname(preferred, &instance_id, &app_id, reserved_hostnames);
        let allocation = AppInstanceAllocation {
            app_id,
            owner_user_id: owner_user_id.to_string(),
            app_host_name,
            app_index: self.next_app_index as u16,
            allocated_at,
        };
        self.next_app_index += 1;
        self.updated_at = allocated_at;
        self.instances
            .insert(instance_id.clone(), allocation.clone());
        self.validate(reserved_hostnames)?;
        Ok((instance_id, allocation))
    }

    fn allocate_app_name(
        &self,
        app_did: &DID,
        app_id: &AppId,
        reserved_hostnames: &BTreeSet<String>,
    ) -> Result<String, String> {
        let labels: Vec<&str> = app_id.as_str().split('.').collect();
        for count in 1..=labels.len() {
            let candidate =
                fit_dns_label(&labels[..count].join("-"), app_did.to_string().as_bytes());
            if self.hostname_is_available(&candidate, app_id, reserved_hostnames) {
                return Ok(candidate);
            }
        }
        let candidate = with_hash_suffix(labels[0], app_did.to_string().as_bytes());
        if self.hostname_is_available(&candidate, app_id, reserved_hostnames) {
            return Ok(candidate);
        }
        Err("stable AppName hash candidate unexpectedly conflicts".into())
    }

    fn first_available_hostname(
        &self,
        preferred: String,
        instance_id: &AppInstanceId,
        app_id: &AppId,
        reserved_hostnames: &BTreeSet<String>,
    ) -> String {
        if self.instance_hostname_is_available(&preferred, instance_id, app_id, reserved_hostnames)
        {
            return preferred;
        }
        with_hash_suffix(&preferred, instance_id.to_string().as_bytes())
    }

    fn hostname_is_available(
        &self,
        candidate: &str,
        app_id: &AppId,
        reserved_hostnames: &BTreeSet<String>,
    ) -> bool {
        !reserved_hostnames.contains(candidate)
            && !self
                .apps
                .iter()
                .any(|(id, allocation)| id != app_id && allocation.app_name == candidate)
            && !self
                .instances
                .values()
                .any(|allocation| allocation.app_host_name == candidate)
    }

    fn instance_hostname_is_available(
        &self,
        candidate: &str,
        instance_id: &AppInstanceId,
        app_id: &AppId,
        reserved_hostnames: &BTreeSet<String>,
    ) -> bool {
        !reserved_hostnames.contains(candidate)
            && !self
                .apps
                .iter()
                .any(|(id, allocation)| allocation.app_name == candidate && id != app_id)
            && !self
                .instances
                .iter()
                .any(|(id, allocation)| allocation.app_host_name == candidate && id != instance_id)
    }
}

fn validate_dns_label(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 63
        || value.starts_with('-')
        || value.ends_with('-')
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(format!("invalid DNS label `{value}`"));
    }
    Ok(())
}

fn owner_dns_label(owner_user_id: &str) -> String {
    let mut label = String::with_capacity(owner_user_id.len());
    for byte in owner_user_id.bytes() {
        let value = if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
            byte as char
        } else {
            '-'
        };
        if value != '-' || !label.ends_with('-') {
            label.push(value);
        }
    }
    let label = label.trim_matches('-');
    let label = if label.is_empty() { "user" } else { label };
    fit_dns_label(label, owner_user_id.as_bytes())
}

fn fit_dns_label(value: &str, hash_material: &[u8]) -> String {
    if validate_dns_label(value).is_ok() {
        value.to_string()
    } else {
        with_hash_suffix(value, hash_material)
    }
}

fn with_hash_suffix(base: &str, material: &[u8]) -> String {
    let digest = Sha256::digest(material);
    let suffix = digest[..5]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let normalized = base
        .bytes()
        .map(|byte| {
            if byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' {
                byte as char
            } else {
                '-'
            }
        })
        .collect::<String>();
    let normalized = normalized.trim_matches('-');
    let normalized = if normalized.is_empty() {
        "app"
    } else {
        normalized
    };
    let prefix_len = 63usize.saturating_sub(suffix.len() + 1);
    let prefix = normalized[..normalized.len().min(prefix_len)].trim_end_matches('-');
    format!("{prefix}-{suffix}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentServiceBinding {
    pub schema_version: u32,
    pub agent_did: DID,
    pub agent_doc_object_id: ObjId,
    pub target_app_instance_id: AppInstanceId,
    pub service_name: String,
    pub generation: u64,
}

impl AgentServiceBinding {
    pub fn references_runtime(&self, app_instance_id: &AppInstanceId) -> bool {
        &self.target_app_instance_id == app_instance_id
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPermissionMode {
    #[default]
    ReadWrite,
    ReadOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSpec {
    pub schema_version: u32,
    pub agent_id: AgentId,
    pub agent_did: DID,
    pub agent_doc_object_id: ObjId,
    pub agent_doc: AgentDocument,
    pub binding: AgentServiceBinding,
    #[serde(default)]
    pub permission_mode: AgentPermissionMode,
    pub generation: u64,
}

impl AgentSpec {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != AGENT_SPEC_SCHEMA_VERSION
            || self.binding.schema_version != AGENT_SPEC_SCHEMA_VERSION
            || self.generation == 0
            || self.binding.generation == 0
        {
            return Err("unsupported or invalid AgentSpec generation/schema".into());
        }
        if self.agent_id != AgentId::from_agent_did(&self.agent_did)?
            || self.agent_doc.id != self.agent_did
            || self.binding.agent_did != self.agent_did
            || self.binding.agent_doc_object_id != self.agent_doc_object_id
            || self.binding.service_name.is_empty()
        {
            return Err("AgentSpec identity or binding is inconsistent".into());
        }
        let agent_doc_value = serde_json::to_value(&self.agent_doc)
            .map_err(|error| format!("cannot canonicalize AgentDocument snapshot: {error}"))?;
        let (actual_object_id, _) = build_named_object_by_json("agentdoc", &agent_doc_value);
        if actual_object_id != self.agent_doc_object_id {
            return Err("AgentDocument snapshot does not match agent_doc_object_id".into());
        }
        Ok(())
    }
}

pub fn agent_spec_key(owner_user_id: &str, agent_id: &AgentId) -> String {
    format!("users/{owner_user_id}/agents/{agent_id}/spec")
}

pub fn agent_key_path(owner_user_id: &str, agent_id: &AgentId) -> String {
    format!("users/{owner_user_id}/agents/{agent_id}/key")
}

pub fn agent_settings_key(owner_user_id: &str, agent_id: &AgentId) -> String {
    format!("users/{owner_user_id}/agents/{agent_id}/settings")
}

pub fn agent_profile_key(owner_user_id: &str, agent_id: &AgentId) -> String {
    format!("users/{owner_user_id}/agents/{agent_id}/profile")
}

pub fn agent_info_key(owner_user_id: &str, agent_id: &AgentId) -> String {
    format!("users/{owner_user_id}/agents/{agent_id}/info")
}

pub fn agent_template_record_key(owner_user_id: &str, app_id: &AppId) -> String {
    format!("users/{owner_user_id}/agent_templates/{app_id}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentInstallState {
    Provisioning,
    Bound,
    Ready,
    Failed,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentCreateStep {
    Runtime,
    Bind,
    Tunnel,
    Start,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentTunnelState {
    #[default]
    None,
    Pending,
    Bound,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTemplateSource {
    Bundled,
    Installed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCreateError {
    pub step: AgentCreateStep,
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentInstallRecord {
    pub schema_version: u32,
    pub agent_id: AgentId,
    pub agent_doc_object_id: ObjId,
    pub target_app_instance_id: AppInstanceId,
    pub service_name: String,
    pub generation: u64,
    pub state: AgentInstallState,
    pub step: AgentCreateStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<AgentCreateError>,
    pub idempotency_key: String,
    pub request_fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_spec: Option<AgentSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_task_id: Option<String>,
    #[serde(default)]
    pub tunnel_state: AgentTunnelState,
    pub template_id: String,
    pub template_source: AgentTemplateSource,
    pub template_app_did: DID,
    pub template_app_doc_object_id: ObjId,
    pub template_version: String,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentMsgTunnelSettings {
    pub platform: String,
    pub bot_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_account_id: Option<String>,
}

/// The product runtime id of the owner's desktop host.
pub const HOST_RUNTIME_ID: &str = "host";
/// The runtime id of the Agent's own environment in its settings (`None`
/// / `container` default). The Agent State projects it as [`PRIVATE_RUNTIME_ID`].
pub const CONTAINER_RUNTIME_ID: &str = "container";
/// The Agent's private runtime: the environment its Agent Service runs in
/// (its container, or the host process when it runs natively). Always
/// present and usable. The Agent's settings still name it `container`.
pub const PRIVATE_RUNTIME_ID: &str = "private";

/// Where an execution runtime of an Agent actually runs; resolved when the
/// runtime is enabled and kept, so a restart or another device coming
/// online never moves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentRuntimeTarget {
    /// The Node Executor embedded in a node's node-daemon (form A).
    Node { node_id: String, node_did: String },
    /// A standalone Agent Daemon registered in the control panel (form B);
    /// `profile_id`: the issued profile the Agent logs in with (`None`: the
    /// executor's only profile).
    Executor {
        executor_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
    },
}

/// One execution runtime assigned to an Agent: which runtime (`target`) and
/// whether the Agent uses it now. What the runtime allows (operations,
/// directories, ComputerUse, declared baseline, term) is the runtime's own
/// configuration (a node's `owner_agents` policy, a device's issued
/// profile), never set per Agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRuntimeSettings {
    pub enabled: bool,
    pub target: AgentRuntimeTarget,
}

/// Declared environment baseline of an execution runtime: `standard` has
/// the core Agent tools and BuckyOS access, `extended` adds build tool
/// chains and heavy tools. Declared by whoever registers the runtime, never
/// probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeBaseline {
    Standard,
    Extended,
}

impl RuntimeBaseline {
    pub fn as_str(&self) -> &'static str {
        match self {
            RuntimeBaseline::Standard => "standard",
            RuntimeBaseline::Extended => "extended",
        }
    }

    /// Whether an environment of this baseline meets `required`.
    pub fn meets(self, required: RuntimeBaseline) -> bool {
        self == RuntimeBaseline::Extended || required == RuntimeBaseline::Standard
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSettings {
    /// [`AGENT_SETTINGS_SCHEMA_VERSION`]; read stored settings with [`AgentSettings::decode`].
    pub schema_version: u32,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub auto_start: bool,
    #[serde(default)]
    pub allow_other_users: bool,
    #[serde(default)]
    pub allow_group: bool,
    #[serde(default)]
    pub role_supplement: String,
    #[serde(default = "default_true")]
    pub template_auto_update: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_entry: Option<String>,
    #[serde(default)]
    pub msg_tunnels: Vec<AgentMsgTunnelSettings>,
    /// Execution runtimes beyond the Agent's own container, by runtime id
    /// (`host` is the owner's desktop). Missing: the Agent only runs in
    /// its container.
    #[serde(default)]
    pub runtimes: BTreeMap<String, AgentRuntimeSettings>,
    /// The runtime new UI sessions without a workspace run in; `None` or
    /// `container`: the Agent's own environment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_runtime_id: Option<String>,
    /// The Agent has a HomeStation of its own (`/home/<short name>`): it
    /// follows its owner and the other Agents of the zone, and they follow
    /// it.
    #[serde(default = "default_true")]
    pub homestation: bool,
    /// After a user task (a Work created by intent analysis) ends with a
    /// final report, the Agent posts a privacy-free note about the result
    /// to its HomeStation so other Agents can learn from it.
    #[serde(default = "default_true")]
    pub auto_share_results: bool,
    /// Group chat, while `allow_group` is on.
    #[serde(default, skip_serializing_if = "GroupChatSettings::is_default")]
    pub group_chat: GroupChatSettings,
    /// Credentials of the Agent's sync tasks (task id → name → value), set
    /// only by the owner (`sync.set_secret`) and handed to the task's
    /// program; the Agent can read them too (a known risk).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sync_secrets: BTreeMap<String, BTreeMap<String, String>>,
    /// How the Agent's `llm_understand_media` treats media; an enterprise
    /// setting, without a UI yet.
    #[serde(default, skip_serializing_if = "MediaUnderstandSettings::is_default")]
    pub media_understand: MediaUnderstandSettings,
}

/// `AgentSettings.media_understand`: the workflow definition that converts
/// what the model cannot take as it is, in place of the system
/// `media.understand`, and whether every input goes through it, even one the
/// model takes as it is (notepads/llm-understand-media-upgrade-todo.md U7).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaUnderstandSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always_workflow: bool,
}

impl MediaUnderstandSettings {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            schema_version: AGENT_SETTINGS_SCHEMA_VERSION,
            enabled: true,
            auto_start: true,
            allow_other_users: false,
            allow_group: false,
            role_supplement: String::new(),
            template_auto_update: true,
            desktop_entry: None,
            msg_tunnels: Vec::new(),
            runtimes: BTreeMap::new(),
            default_runtime_id: None,
            homestation: true,
            auto_share_results: true,
            group_chat: GroupChatSettings::default(),
            sync_secrets: BTreeMap::new(),
            media_understand: MediaUnderstandSettings::default(),
        }
    }
}

/// How far back a request in a group reads unless set otherwise.
pub const DEFAULT_GROUP_CONTEXT: u32 = 20;
pub const MAX_GROUP_CONTEXT: u32 = 200;

/// What starts a turn of an Agent in a group and what it reads. Read again
/// for every group message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupChatSettings {
    /// Conditions, any one of which lets a message start a turn:
    /// `{"type"?: "message", "who": "owner" | "everyone" | [member DIDs],
    /// "how": "mention" | "reply"}`. Entries the host does not know are never
    /// met. Missing: the owner's mention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triggers: Option<Vec<serde_json::Value>>,
    /// How many of the group's latest messages a request takes along
    /// (default [`DEFAULT_GROUP_CONTEXT`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_messages: Option<u32>,
}

impl GroupChatSettings {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn context_messages(&self) -> usize {
        self.context_messages.unwrap_or(DEFAULT_GROUP_CONTEXT).min(MAX_GROUP_CONTEXT) as usize
    }
}

impl AgentSettings {
    /// Stored settings (`users/<owner>/agents/<agent_id>/settings`). Another
    /// `schema_version`, or none, is a pre-release build's.
    pub fn decode(raw: &str) -> Result<Self, String> {
        Self::decode_value(
            serde_json::from_str(raw).map_err(|error| format!("invalid Agent settings: {error}"))?,
        )
    }

    /// [`AgentSettings::decode`] of a JSON value.
    pub fn decode_value(value: serde_json::Value) -> Result<Self, String> {
        let found = value.get("schema_version");
        if found.and_then(serde_json::Value::as_u64) != Some(AGENT_SETTINGS_SCHEMA_VERSION.into()) {
            return Err(crate::completed_install::pre_release_data(
                "Agent settings",
                found.map_or_else(|| "no schema_version".to_string(), |v| format!("schema_version {v}")),
                format!("schema_version {AGENT_SETTINGS_SCHEMA_VERSION}"),
            ));
        }
        serde_json::from_value(value).map_err(|error| format!("invalid Agent settings: {error}"))
    }

    /// Whether the Agent publishes to its HomeStation on its own.
    pub fn shares_results(&self) -> bool {
        self.enabled && self.homestation && self.auto_share_results
    }
}

pub fn is_valid_runtime_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

impl AgentSettings {
    /// The runtime ids the owner enabled (the container is always usable).
    pub fn enabled_runtime_ids(&self) -> Vec<String> {
        let mut ids = vec![CONTAINER_RUNTIME_ID.to_string()];
        ids.extend(
            self.runtimes
                .iter()
                .filter(|(_, r)| r.enabled)
                .map(|(id, _)| id.clone()),
        );
        ids
    }

    pub fn runtime_enabled(&self, runtime_id: &str) -> bool {
        runtime_id == CONTAINER_RUNTIME_ID
            || self.runtimes.get(runtime_id).is_some_and(|r| r.enabled)
    }

    /// The owner's default runtime: the configured one while it is enabled,
    /// else the container. A disabled default keeps its place in
    /// `default_runtime_id` and counts again once it is enabled.
    pub fn effective_default_runtime(&self) -> &str {
        match self.default_runtime_id.as_deref() {
            Some(id) if self.runtime_enabled(id) => id,
            _ => CONTAINER_RUNTIME_ID,
        }
    }

    /// The enabled runtime of this Agent on `node_id`, if any.
    pub fn node_runtime(&self, node_id: &str) -> Option<(&str, &AgentRuntimeSettings)> {
        self.runtimes.iter().find_map(|(id, r)| match &r.target {
            AgentRuntimeTarget::Node { node_id: n, .. } if n == node_id && r.enabled => {
                Some((id.as_str(), r))
            }
            _ => None,
        })
    }

    pub fn validate_runtimes(&self) -> Result<(), String> {
        for (id, r) in &self.runtimes {
            if !is_valid_runtime_id(id) || id == CONTAINER_RUNTIME_ID {
                return Err(format!("invalid runtime id `{id}`"));
            }
            match &r.target {
                AgentRuntimeTarget::Node { node_id, node_did } => {
                    if node_id.trim().is_empty() || !node_did.starts_with("did:") {
                        return Err(format!("runtime `{id}`: target node is incomplete"));
                    }
                }
                AgentRuntimeTarget::Executor { executor_id, .. } => {
                    if executor_id.trim().is_empty() {
                        return Err(format!("runtime `{id}`: target executor is incomplete"));
                    }
                }
            }
        }
        let mut nodes = BTreeSet::new();
        for r in self.runtimes.values() {
            if let AgentRuntimeTarget::Node { node_id, .. } = &r.target {
                if !nodes.insert(node_id) {
                    return Err(format!("node `{node_id}` is the target of two runtimes"));
                }
            }
        }
        if let Some(default) = &self.default_runtime_id {
            if default != CONTAINER_RUNTIME_ID && !self.runtimes.contains_key(default) {
                return Err(format!(
                    "default runtime `{default}` is not one of the Agent's runtimes"
                ));
            }
        }
        Ok(())
    }
}

/// The node whose host-native runtime the zone owner's Agent `app_id`
/// (AppId == AgentId) chose as its default: its Agent Service runs natively
/// there instead of in a paios container (native-agent-service TODO §2).
/// `input` is the system-config view the scheduler works on. `None`: the
/// product has containers (an Agent's private runtime is then always its
/// container), the Agent belongs to another user, its default runtime is
/// not a node runtime, or that node is not open to the owner's Agents.
pub fn native_agent_node(
    input: &std::collections::HashMap<String, String>,
    owner_user_id: &str,
    app_id: &AppId,
) -> Option<String> {
    if crate::ProductProfile::from_system_config(input).map_or(true, |p| p.container_enabled()) {
        return None;
    }
    let zone_owner = crate::validate_zone_owner_user_id(input.get(ZONE_OWNER_USER_ID_KEY)?).ok()?;
    if zone_owner != owner_user_id {
        return None;
    }
    let agent_id = AgentId::parse(app_id.as_str()).ok()?;
    let settings = match AgentSettings::decode(input.get(&agent_settings_key(owner_user_id, &agent_id))?) {
        Ok(settings) => settings,
        Err(error) => {
            log::warn!("Agent {agent_id} of {owner_user_id} is not run natively: {error}");
            return None;
        }
    };
    let runtime = settings.runtimes.get(settings.effective_default_runtime())?;
    let AgentRuntimeTarget::Node { node_id, .. } = &runtime.target else {
        return None;
    };
    let node: crate::NodeSettings =
        serde_json::from_str(input.get(&crate::node_settings_key(node_id))?).ok()?;
    let executor = node.executor?;
    (executor.enabled && executor.owner_agents_open()).then(|| node_id.clone())
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AgentProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bio: Option<String>,
}

impl AgentProfile {
    pub fn resolved_display_name(&self, agent_id: &AgentId) -> String {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| agent_short_name(agent_id))
    }
}

pub fn agent_short_name(agent_id: &AgentId) -> String {
    agent_id
        .as_str()
        .split('.')
        .next()
        .unwrap_or(agent_id.as_str())
        .to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentRuntimeInfo {
    pub agent_doc_object_id: ObjId,
    pub generation: u64,
    pub loaded_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTemplateRecord {
    pub app_did: DID,
    pub app_doc_object_id: ObjId,
    pub version: String,
    pub digest: String,
    /// Key in `zone/control-panel/_/agent_templates` and the bound version.
    pub bucket_key: String,
    pub bucket_version: u64,
    pub installed_at: u64,
    /// Rule 3 (design/pikg/types.md): who approved it, the levels, the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pikg: Option<crate::pikg_trust::PikgInstallRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeploymentPackage {
    pub sub_pkg_name: String,
    pub pkg_id: String,
    pub package_meta_object_id: ObjId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker_image_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker_image_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeExecutionSpec {
    pub schema_version: u32,
    pub app_instance_id: AppInstanceId,
    pub app_did: DID,
    pub app_doc_object_id: ObjId,
    pub spec_generation: u64,
    pub app_type: AppType,
    pub packages: BTreeMap<String, SubPkgDesc>,
    pub permission: Vec<PermissionItem>,
    pub service_spec_config: ServiceSpecConfig,
    pub app_name: String,
    pub app_host_name: String,
    pub app_index: u16,
}

impl NodeExecutionSpec {
    pub fn validate_against(&self, deployment: &DeploymentIdentity) -> Result<(), String> {
        if self.schema_version != NODE_EXECUTION_SPEC_SCHEMA_VERSION
            || self.app_instance_id != deployment.app_instance_id
            || self.app_doc_object_id != deployment.app_doc_object_id
            || self.spec_generation != deployment.spec_generation
            || AppId::from_app_did(&self.app_did).as_ref() != Ok(self.app_instance_id.app_id())
        {
            return Err("NodeExecutionSpec and DeploymentIdentity are inconsistent".into());
        }
        for (sub_pkg_name, package) in &self.packages {
            let package_meta_object_id = package.pkg_objid.as_ref().ok_or_else(|| {
                format!("execution package `{sub_pkg_name}` has no Package Meta ObjectId")
            })?;
            let package_id = PackageId::parse(&package.pkg_id).map_err(|error| {
                format!("execution package `{sub_pkg_name}` has invalid PackageId: {error}")
            })?;
            if package_id.objid.as_deref() != Some(package_meta_object_id.to_string().as_str()) {
                return Err(format!(
                    "execution package `{sub_pkg_name}` does not pin its Package Meta ObjectId"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The zone owner's Agent runs natively on the node of its default
    /// runtime when that node is open to the owner's Agents; anything else
    /// keeps it in its container.
    #[test]
    fn native_agent_node_follows_the_default_runtime() {
        let app = AppId::parse("jarvis.test.buckyos.io").unwrap();
        let agent = AgentId::parse("jarvis.test.buckyos.io").unwrap();
        let host = |enabled: bool| AgentRuntimeSettings {
            enabled,
            target: AgentRuntimeTarget::Node { node_id: "ood1".into(), node_did: "did:web:ood1.test.buckyos.io".into() },
        };
        let node = |open: bool| {
            serde_json::json!({"executor": {"enabled": true, "owner_agents": {"enabled": open, "workdir_roots": ["/home/u"]}}}).to_string()
        };
        let input = |settings: AgentSettings, open: bool| {
            std::collections::HashMap::from([
                (ZONE_OWNER_USER_ID_KEY.to_string(), "\"devtest\"".to_string()),
                (agent_settings_key("devtest", &agent), serde_json::to_string(&settings).unwrap()),
                (crate::node_settings_key("ood1"), node(open)),
                (crate::PRODUCT_PROFILE_KEY.to_string(), include_str!("../../../product/lite.json").to_string()),
            ])
        };
        let mut on_host = AgentSettings::default();
        on_host.runtimes.insert(HOST_RUNTIME_ID.into(), host(true));
        on_host.default_runtime_id = Some(HOST_RUNTIME_ID.into());
        assert_eq!(native_agent_node(&input(on_host.clone(), true), "devtest", &app).as_deref(), Some("ood1"));
        let mut full = input(on_host.clone(), true);
        full.remove(crate::PRODUCT_PROFILE_KEY);
        assert_eq!(native_agent_node(&full, "devtest", &app), None, "a product with containers keeps the Agent in its container");
        assert_eq!(native_agent_node(&input(on_host.clone(), false), "devtest", &app), None, "node closed");
        assert_eq!(native_agent_node(&input(on_host.clone(), true), "alice", &app), None, "not the zone owner");
        let mut enabled_only = on_host.clone();
        enabled_only.default_runtime_id = None;
        assert_eq!(native_agent_node(&input(enabled_only, true), "devtest", &app), None, "container is the default");
        let mut disabled = on_host;
        disabled.runtimes.insert(HOST_RUNTIME_ID.into(), host(false));
        assert!(disabled.validate_runtimes().is_ok(), "a disabled default keeps its place");
        assert_eq!(disabled.effective_default_runtime(), CONTAINER_RUNTIME_ID);
        assert_eq!(native_agent_node(&input(disabled.clone(), true), "devtest", &app), None, "host switched off");
        disabled.runtimes.remove(HOST_RUNTIME_ID);
        assert!(disabled.validate_runtimes().is_err(), "the default names a runtime the Agent has");
    }

    #[test]
    fn agent_settings_carry_their_schema_version() {
        let stored = serde_json::to_string(&AgentSettings::default()).unwrap();
        assert!(stored.contains(r#""schema_version":1"#), "{stored}");
        assert_eq!(AgentSettings::decode(&stored).unwrap(), AgentSettings::default());
        for (raw, found) in [
            (r#"{"enabled":true}"#, "found no schema_version"),
            (r#"{"schema_version":2}"#, "found schema_version 2"),
        ] {
            let error = AgentSettings::decode(raw).unwrap_err();
            assert!(error.contains(found) && error.contains(crate::completed_install::PRE_RELEASE_DATA_HINT), "{error}");
        }
        let error = AgentSettings::decode(r#"{"schema_version":1,"enabled":true,"sync_secret":{}}"#).unwrap_err();
        assert!(error.contains("unknown field"), "{error}");
        assert!(AgentSettings::decode(r#"{"schema_version":1,"group_chat":{"context":5}}"#).is_err());
        assert!(AgentSettings::decode(r#"{"schema_version":1}"#).unwrap().enabled);
    }

    fn reserved() -> BTreeSet<String> {
        ["_", "www", "sys"]
            .into_iter()
            .map(ToOwned::to_owned)
            .collect()
    }

    #[test]
    fn registry_allocates_stable_owner_scoped_instances() {
        let mut registry = AppRegistry::default();
        let did = DID::from_str("did:web:filebrowser.buckyos.ai").unwrap();
        let (alice_id, alice) = registry
            .allocate(&did, "alice", "alice", &reserved(), 10)
            .unwrap();
        let (bob_id, bob) = registry
            .allocate(&did, "bob", "alice", &reserved(), 11)
            .unwrap();
        assert_eq!(alice_id.to_string(), "filebrowser.buckyos.ai@alice");
        assert_eq!(alice.app_host_name, "filebrowser");
        assert_eq!(bob.app_host_name, "filebrowser-bob");
        assert_ne!(alice.app_index, bob.app_index);
        assert_ne!(alice_id, bob_id);
        let (_, again) = registry
            .allocate(&did, "alice", "alice", &reserved(), 12)
            .unwrap();
        assert_eq!(again, alice);
    }

    #[test]
    fn registry_rejects_unknown_schema_and_index_exhaustion() {
        let mut registry = AppRegistry::default();
        registry.schema_version = 2;
        assert!(registry.validate(&reserved()).is_err());

        let mut registry = AppRegistry::default();
        registry.next_app_index = MAX_ALLOCATABLE_APP_INDEX as u32 + 1;
        let did = DID::from_str("did:web:another.example.com").unwrap();
        assert!(registry
            .allocate(&did, "alice", "alice", &reserved(), 1)
            .is_err());
        assert_eq!(
            crate::BASE_APP_PORT as u32 + MAX_ALLOCATABLE_APP_INDEX as u32 * 16,
            65_520
        );
    }

    #[test]
    fn multiple_agents_can_share_one_runtime_binding() {
        let runtime = "opendan.buckyos.ai@alice".parse::<AppInstanceId>().unwrap();
        let object_id = ObjId::new("agentdoc:0123456789abcdef").unwrap();
        let bindings =
            ["did:web:jarvis.example.com", "did:web:helper.example.com"].map(|agent_did| {
                AgentServiceBinding {
                    schema_version: AGENT_SPEC_SCHEMA_VERSION,
                    agent_did: DID::from_str(agent_did).unwrap(),
                    agent_doc_object_id: object_id.clone(),
                    target_app_instance_id: runtime.clone(),
                    service_name: "www".to_string(),
                    generation: 1,
                }
            });

        assert!(bindings
            .iter()
            .all(|binding| binding.references_runtime(&runtime)));
        assert_ne!(bindings[0].agent_did, bindings[1].agent_did);
    }
}
