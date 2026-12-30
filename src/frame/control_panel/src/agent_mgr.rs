//! Agent identities and their constructed runtime Apps.
//!
//! Creating an Agent reserves its identity, builds an App from the selected
//! Agent template whose AppDID is the AgentDID, installs that App for the
//! creator, binds the AgentSpec to it and waits for the Loader to report the
//! Agent loaded. Every step is a CAS transition of the Agent install record,
//! so the background driver can resume from any persisted state.

use crate::app_installer::{register_app_doc_authority, AppInstaller, InternalInstall};
use crate::buckets::{BucketKeys, ZoneBucket};
use crate::image_data_url::{validate_image_data_url, MAX_AVATAR_PX};
use crate::main_agent::{require_not_main, require_writable_main};
use crate::pikg::{preferred_archive_name, PikgBuilder, PikgReader};
use crate::pre_install_reconciler::{
    canonical_pikg_path, INSTALL_SETTINGS_KEY, PREINSTALL_PIKG_DIR,
};
use crate::user_mgr::{profile_system_contact, refresh_rbac_by_scheduler};
use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use async_trait::async_trait;
use buckyos_api::bucket_client::PutRequest;
use buckyos_api::{
    agent_info_key, agent_install_record_key, agent_key_path, agent_name_reservation_key, agent_profile_key,
    AgentNameReservation, AGENT_NAME_RESERVATIONS_KEY,
    agent_settings_key, agent_short_name, agent_spec_key, agent_template_record_key,
    get_buckyos_api_runtime, user_app_spec_key, AgentCreateError, AgentSlot, AGENT_SLOT_KEY, AgentCreateStep, AgentId,
    AgentInstallRecord, AgentInstallState, AgentMsgTunnelSettings, AgentPermissionMode,
    AgentProfile, AgentRuntimeInfo, AgentServiceBinding, AgentSettings, AgentSpec, GroupChatSettings,
    AgentTemplateConfig, AgentTemplateRecord, AgentTemplateSource, AgentTunnelState,
    AppDataDisposition, AppDoc, AppId, AppInstallTaskData, AppInstanceId, AppRegistry, AuthTarget,
    AppServiceSpec, AppType, AppUpdateTaskData, DeploymentError, InstallError, InstallErrorCode, InstallInspection,
    InstallSource, InstallSourceIdentity, InstallStage, PermissionItem, PikgStagingPurpose,
    PreInstallPlanSeed, ServiceInstanceReportInfo, SystemConfigClient, SystemConfigError, SystemInstallSettings, TaskOutcome,
    TaskPhase, TokenPrincipalKind, UserPrivateProfile, UserType, AGENT_SPEC_SCHEMA_VERSION, APP_INSTALL_TASK_SCHEMA_ID,
    APP_PERMISSION_USER_HOME, APP_REGISTRY_KEY, APP_UNINSTALL_TASK_SCHEMA_ID,
    APP_UPDATE_TASK_SCHEMA_ID, CONTROL_PANEL_AGENT_TEMPLATES_BUCKET, MSG_CENTER_SERVICE_NAME,
};
use buckyos_kit::{buckyos_get_unix_timestamp, get_buckyos_root_dir, KVAction};
use futures::future::BoxFuture;
use jsonwebtoken::jwk::Jwk;
use log::{info, warn};
use name_lib::{generate_ed25519_key_pair, AgentDocument, DID};
use named_store::NamedDataMgr;
use ndn_lib::{build_named_object_by_json, ObjId};
use package_lib::PackageId;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_TEMPLATE_APP_ID: &str = "jarvis.buckyos.bns.did";
const AGENT_SERVICE_NAME: &str = "www";
const AGENT_LOADER: &str = "opendan";
const INTERNAL_APP_ID: &str = "system:control-panel";
const TELEGRAM: &str = "telegram";
const TELEGRAM_API: &str = "https://api.telegram.org";
const TELEGRAM_TIMEOUT: Duration = Duration::from_secs(15);
const RESERVED_NAMES: [&str; 8] = [
    "root",
    "system",
    "admin",
    "guest",
    "_",
    "www",
    "sys",
    "homestation",
];
const NAME_SUGGESTION_LIMIT: usize = 50;
const START_TIMEOUT_SECS: u64 = 5 * 60;
const DRIVE_POLL: Duration = Duration::from_secs(2);
const DRIVE_SWEEP: Duration = Duration::from_secs(30);
const MAX_DRIVE_STEPS: usize = 64;

pub(crate) fn reason(code: &str, message: impl Display) -> RPCErrors {
    RPCErrors::ReasonError(format!("{code}: {message}"))
}

fn to_json<T: Serialize>(value: &T) -> Result<String, RPCErrors> {
    serde_json::to_string(value)
        .map_err(|error| RPCErrors::ReasonError(format!("serialize failed: {error}")))
}

// ---------------------------------------------------------------------------
// system-config access
// ---------------------------------------------------------------------------

#[async_trait]
pub(crate) trait AgentKv: Send + Sync {
    async fn get(&self, key: &str) -> Result<Option<(String, u64)>, RPCErrors>;
    async fn list(&self, key: &str) -> Result<Vec<String>, RPCErrors>;
    async fn exec_tx(
        &self,
        actions: HashMap<String, KVAction>,
        main_key: Option<(String, u64)>,
    ) -> Result<(), RPCErrors>;
}

pub(crate) struct ZoneKv(Arc<SystemConfigClient>);

impl ZoneKv {
    pub(crate) fn with_client(client: SystemConfigClient) -> Self {
        Self(Arc::new(client))
    }

    pub(crate) async fn connect() -> Result<Self, RPCErrors> {
        Ok(Self(
            get_buckyos_api_runtime()?
                .get_system_config_client()
                .await?,
        ))
    }
}

#[async_trait]
impl AgentKv for ZoneKv {
    async fn get(&self, key: &str) -> Result<Option<(String, u64)>, RPCErrors> {
        self.0.invalidate_cache(key).await;
        match self.0.get(key).await {
            Ok(value) => Ok(Some((value.value, value.version))),
            Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
            Err(error) => Err(RPCErrors::ReasonError(error.to_string())),
        }
    }

    async fn list(&self, key: &str) -> Result<Vec<String>, RPCErrors> {
        self.0
            .list(key)
            .await
            .map_err(|error| RPCErrors::ReasonError(error.to_string()))
    }

    async fn exec_tx(
        &self,
        actions: HashMap<String, KVAction>,
        main_key: Option<(String, u64)>,
    ) -> Result<(), RPCErrors> {
        self.0
            .exec_tx(actions, main_key)
            .await
            .map(|_| ())
            .map_err(|error| RPCErrors::ReasonError(error.to_string()))
    }
}

pub(crate) async fn get_json<T: DeserializeOwned>(
    kv: &dyn AgentKv,
    key: &str,
) -> Result<Option<(T, u64)>, RPCErrors> {
    match kv.get(key).await? {
        Some((raw, version)) => serde_json::from_str(&raw)
            .map(|value| Some((value, version)))
            .map_err(|error| RPCErrors::ReasonError(format!("invalid `{key}`: {error}"))),
        None => Ok(None),
    }
}

pub(crate) async fn get_value<T: DeserializeOwned>(kv: &dyn AgentKv, key: &str) -> Option<T> {
    match kv.get(key).await {
        Ok(Some((raw, _))) => serde_json::from_str(&raw).ok(),
        _ => None,
    }
}

/// `key` decoded; `None`: not written. A value that cannot be read is an error.
pub(crate) async fn get_typed<T: DeserializeOwned>(
    kv: &dyn AgentKv,
    key: &str,
) -> Result<Option<T>, RPCErrors> {
    Ok(get_json(kv, key).await?.map(|(value, _)| value))
}

/// The Agent's settings; `None`: not written.
pub(crate) async fn load_agent_settings(
    kv: &dyn AgentKv,
    owner: &str,
    agent_id: &AgentId,
) -> Result<Option<AgentSettings>, RPCErrors> {
    let key = agent_settings_key(owner, agent_id);
    kv.get(&key)
        .await?
        .map(|(raw, _)| {
            AgentSettings::decode(&raw)
                .map_err(|error| RPCErrors::ReasonError(format!("`{key}`: {error}")))
        })
        .transpose()
}

fn reservation_key(agent_id: &AgentId) -> String {
    agent_name_reservation_key(agent_id)
}

/// Adds the run slot to an Agent's reservation: `Create` fails the whole
/// transaction when another Agent holds it.
fn take_agent_slot(
    actions: &mut HashMap<String, KVAction>,
    owner: &str,
    agent_id: &AgentId,
    now: u64,
) -> Result<(), RPCErrors> {
    let slot = AgentSlot {
        owner_user_id: owner.to_string(),
        agent_id: agent_id.to_string(),
        acquired_at: now,
    };
    actions.insert(AGENT_SLOT_KEY.to_string(), KVAction::Create(to_json(&slot)?));
    Ok(())
}

fn agent_slot_occupied(slot: &AgentSlot) -> RPCErrors {
    reason(
        "agent_slot_occupied",
        format!(
            "this BuckyOS edition runs one Agent and {} already exists; delete it before creating another",
            slot.agent_id
        ),
    )
}

async fn load_record(
    kv: &dyn AgentKv,
    owner: &str,
    agent_id: &AgentId,
) -> Result<Option<(AgentInstallRecord, u64)>, RPCErrors> {
    get_json(kv, &agent_install_record_key(owner, agent_id)).await
}

pub(crate) async fn list_records(
    kv: &dyn AgentKv,
    owners: Option<&str>,
) -> Result<Vec<(String, AgentInstallRecord)>, RPCErrors> {
    let owners = match owners {
        Some(owner) => vec![owner.to_string()],
        None => kv.list("users").await?,
    };
    let mut records = Vec::new();
    for owner in owners {
        for raw in kv.list(&format!("users/{owner}/agents")).await? {
            let Ok(agent_id) = AgentId::parse(&raw) else {
                continue;
            };
            match load_record(kv, &owner, &agent_id).await {
                Ok(Some((record, _))) => records.push((owner.clone(), record)),
                Ok(None) => {}
                Err(error) => warn!("skip Agent {owner}/{agent_id}: {error}"),
            }
        }
    }
    Ok(records)
}

/// Commits `record` (CAS on its revision) together with `extra` actions.
/// Returns the new record revision, or None when another writer won.
async fn commit_record(
    kv: &dyn AgentKv,
    owner: &str,
    record: &AgentInstallRecord,
    version: u64,
    mut extra: HashMap<String, KVAction>,
) -> Result<Option<u64>, RPCErrors> {
    let key = agent_install_record_key(owner, &record.agent_id);
    extra.insert(key.clone(), KVAction::Update(to_json(record)?));
    if let Err(error) = kv.exec_tx(extra, Some((key.clone(), version))).await {
        return match kv.get(&key).await? {
            Some((_, current)) if current != version => Ok(None),
            None => Ok(None),
            _ => Err(error),
        };
    }
    Ok(kv.get(&key).await?.map(|(_, current)| current))
}

// ---------------------------------------------------------------------------
// names
// ---------------------------------------------------------------------------

pub(crate) fn is_dns_label(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn dns_label_of(value: &str) -> Option<String> {
    let mut label = String::new();
    for byte in value.to_ascii_lowercase().bytes() {
        let next = if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
            byte as char
        } else {
            '-'
        };
        if next != '-' || !label.ends_with('-') {
            label.push(next);
        }
    }
    let label = label.trim_matches('-');
    is_dns_label(label).then(|| label.to_string())
}

fn agent_did_for(zone: &DID, name: &str) -> DID {
    DID::new(zone.method.as_str(), &format!("{name}.{}", zone.id))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NameConflict {
    pub reason: &'static str,
    pub message: String,
}

impl NameConflict {
    fn new(reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }

    fn into_rpc(self) -> RPCErrors {
        if self.reason == "invalid" {
            reason("invalid_name", self.message)
        } else {
            reason("name_conflict", self.message)
        }
    }
}

/// Snapshot of every name that a new user or Agent must not collide with.
pub(crate) struct AgentNameIndex {
    zone: DID,
    users: HashSet<String>,
    agents: HashSet<String>,
    hostnames: HashMap<String, Option<String>>,
}

impl AgentNameIndex {
    pub(crate) async fn load(kv: &dyn AgentKv, zone: &DID) -> Result<Self, RPCErrors> {
        let users: HashSet<String> = kv.list("users").await?.into_iter().collect();
        let mut agents: HashSet<String> = kv.list(AGENT_NAME_RESERVATIONS_KEY).await?.into_iter().collect();
        for user in &users {
            agents.extend(kv.list(&format!("users/{user}/agents")).await?);
        }
        let mut hostnames = HashMap::new();
        if let Some((registry, _)) = get_json::<AppRegistry>(kv, APP_REGISTRY_KEY).await? {
            for (app_id, app) in registry.apps {
                hostnames.insert(app.app_name, Some(app_id.to_string()));
            }
            for allocation in registry.instances.into_values() {
                hostnames.insert(
                    allocation.app_host_name,
                    Some(allocation.app_id.to_string()),
                );
            }
        }
        if let Some((raw, _)) = kv.get(buckyos_api::ZONE_GATEWAY_SETTINGS_KEY).await? {
            let settings = buckyos_api::ZoneGatewaySettings::parse(&raw).map_err(RPCErrors::ReasonError)?;
            for name in settings.shortcuts.into_keys() {
                hostnames.insert(name, None);
            }
        }
        Ok(Self {
            zone: zone.clone(),
            users,
            agents,
            hostnames,
        })
    }

    pub(crate) fn check(&self, name: &str) -> Result<AgentId, NameConflict> {
        if !is_dns_label(name) {
            return Err(NameConflict::new(
                "invalid",
                "use 1-63 lowercase letters, digits or hyphens, not starting or ending with a hyphen",
            ));
        }
        if RESERVED_NAMES.contains(&name) {
            return Err(NameConflict::new(
                "reserved",
                format!("`{name}` is reserved by the system"),
            ));
        }
        let agent_id = AgentId::from_agent_did(&agent_did_for(&self.zone, name))
            .map_err(|error| NameConflict::new("invalid", error))?;
        if self.users.contains(name) {
            return Err(NameConflict::new(
                "user_exists",
                format!("a user already uses `{name}`"),
            ));
        }
        if self.agents.contains(agent_id.as_str()) {
            return Err(NameConflict::new(
                "agent_exists",
                format!("an Agent already uses `{name}`"),
            ));
        }
        if let Some(app_id) = self.hostnames.get(name) {
            if app_id.as_deref() != Some(agent_id.as_str()) {
                return Err(NameConflict::new(
                    "host_taken",
                    format!("an App already uses `{name}` as its host name"),
                ));
            }
        }
        Ok(agent_id)
    }

    pub(crate) fn suggest(&self, owner: &str, name: &str) -> Option<String> {
        let base = format!("{}-{name}", dns_label_of(owner)?);
        (1..=NAME_SUGGESTION_LIMIT)
            .map(|index| {
                if index == 1 {
                    base.clone()
                } else {
                    format!("{base}-{index}")
                }
            })
            .find(|candidate| self.check(candidate).is_ok())
    }
}

/// Shared by `user.create` and `agent.create`: users and Agents share one
/// `<name>.<zone>` DID namespace with App host names.
pub(crate) async fn ensure_name_available(zone: &DID, name: &str) -> Result<(), RPCErrors> {
    let kv = ZoneKv::connect().await?;
    AgentNameIndex::load(&kv, zone)
        .await?
        .check(name)
        .map(|_| ())
        .map_err(NameConflict::into_rpc)
}

// ---------------------------------------------------------------------------
// templates
// ---------------------------------------------------------------------------

fn template_id_of(source: AgentTemplateSource, app_id: &AppId) -> String {
    match source {
        AgentTemplateSource::Bundled => format!("bundled:{app_id}"),
        AgentTemplateSource::Installed => format!("installed:{app_id}"),
    }
}

pub(crate) fn parse_template_id(raw: &str) -> Result<(AgentTemplateSource, AppId), RPCErrors> {
    let not_found = || reason("template_not_found", raw);
    let (source, app_id) = raw.split_once(':').ok_or_else(not_found)?;
    let source = match source {
        "bundled" => AgentTemplateSource::Bundled,
        "installed" => AgentTemplateSource::Installed,
        _ => return Err(not_found()),
    };
    Ok((source, AppId::parse(app_id).map_err(|_| not_found())?))
}

pub(crate) struct AgentTemplate {
    pub source: AgentTemplateSource,
    pub app_id: AppId,
    pub reader: PikgReader,
}

impl AgentTemplate {
    fn app_doc(&self) -> &AppDoc {
        &self.reader.inspection().app_doc
    }

    fn object_id(&self) -> &ObjId {
        &self.reader.inspection().app_doc_object_id
    }

    fn template_id(&self) -> String {
        template_id_of(self.source, &self.app_id)
    }

    fn built_from(&self) -> BuiltFromTemplate {
        BuiltFromTemplate {
            app_did: self.app_doc().app_did().clone(),
            app_doc_object_id: self.object_id().clone(),
            version: self.app_doc().version.clone(),
        }
    }

    fn summary(&self) -> Value {
        let doc = self.app_doc();
        let description = doc
            .presentation
            .as_ref()
            .and_then(|presentation| {
                presentation.description.get("en").cloned().or_else(|| {
                    presentation
                        .description
                        .iter()
                        .min_by(|left, right| left.0.cmp(right.0))
                        .map(|(_, text)| text.clone())
                })
            })
            .unwrap_or_default();
        json!({
            "template_id": self.template_id(),
            "source": self.source,
            "app_id": self.app_id,
            "app_did": doc.app_did().to_string(),
            "name": self.app_id.as_str().split('.').next().unwrap_or_default(),
            "show_name": doc.show_name,
            "description": description,
            "version": doc.version,
            "icon": doc.app_icon_url(),
            "loader": AGENT_LOADER,
            "is_default": self.source == AgentTemplateSource::Bundled
                && self.app_id.as_str() == DEFAULT_TEMPLATE_APP_ID,
        })
    }
}

fn template_error(error: impl Display) -> RPCErrors {
    reason("template_invalid", error)
}

async fn open_bundled_template(
    root: &Path,
    config: &AgentTemplateConfig,
) -> Result<PikgReader, RPCErrors> {
    config.validate().map_err(template_error)?;
    let path = canonical_pikg_path(root, &config.pikg_path, PREINSTALL_PIKG_DIR)
        .await
        .map_err(|error| template_error(error.message))?;
    PikgReader::open(&path, None).await.map_err(template_error)
}

fn validate_template(reader: &PikgReader, app_id: &AppId) -> Result<(), RPCErrors> {
    let doc = &reader.inspection().app_doc;
    if doc.get_app_type() != AppType::Agent {
        return Err(template_error(format!("{app_id} is not an Agent template")));
    }
    if AppId::from_app_did(doc.app_did()).as_ref() != Ok(app_id) {
        return Err(template_error(format!(
            "{app_id} does not match its AppDID {}",
            doc.app_did().to_string()
        )));
    }
    if !doc
        .service_config_tips
        .service_endpoints
        .contains_key(AGENT_SERVICE_NAME)
    {
        return Err(template_error(format!(
            "{app_id} has no `{AGENT_SERVICE_NAME}` service"
        )));
    }
    Ok(())
}

async fn load_install_settings(kv: &dyn AgentKv) -> Result<SystemInstallSettings, RPCErrors> {
    get_json::<SystemInstallSettings>(kv, INSTALL_SETTINGS_KEY)
        .await?
        .map(|(settings, _)| settings)
        .ok_or_else(|| reason("template_unavailable", "system/install_settings is missing"))
}

/// Installed templates: PIKG FileObjects bound in `zone/control-panel/_/agent_templates`.
pub(crate) struct InstalledTemplates {
    bucket: Arc<dyn BucketKeys>,
    store: NamedDataMgr,
}

impl InstalledTemplates {
    pub(crate) async fn open() -> Result<Self, RPCErrors> {
        Ok(Self {
            bucket: Arc::new(ZoneBucket(CONTROL_PANEL_AGENT_TEMPLATES_BUCKET)),
            store: get_buckyos_api_runtime()?.get_local_named_store().await?,
        })
    }

    async fn reader(&self, record: &AgentTemplateRecord) -> Result<PikgReader, RPCErrors> {
        let binding = self
            .bucket
            .get(&record.bucket_key, Some(record.bucket_version))
            .await?
            .ok_or_else(|| reason("template_unavailable", &record.bucket_key))?;
        let obj_id = binding
            .obj_id
            .as_deref()
            .map(ObjId::new)
            .transpose()
            .map_err(template_error)?
            .ok_or_else(|| reason("template_unavailable", &record.bucket_key))?;
        let reader = PikgReader::open_named(self.store.clone(), &obj_id, Some(&record.digest))
            .await
            .map_err(template_error)?;
        if reader.inspection().app_doc_object_id != record.app_doc_object_id {
            return Err(template_error(
                "the bound template PIKG is not the registered AppDoc",
            ));
        }
        Ok(reader)
    }
}

pub(crate) async fn load_agent_template(
    kv: &dyn AgentKv,
    templates: &InstalledTemplates,
    root: &Path,
    owner: &str,
    template_id: &str,
) -> Result<AgentTemplate, RPCErrors> {
    let (source, app_id) = parse_template_id(template_id)?;
    let reader = match source {
        AgentTemplateSource::Bundled => {
            let settings = load_install_settings(kv).await?;
            let config = settings
                .agent_templates
                .get(app_id.as_str())
                .ok_or_else(|| reason("template_not_found", template_id))?;
            open_bundled_template(root, config).await?
        }
        AgentTemplateSource::Installed => {
            let (record, _) =
                get_json::<AgentTemplateRecord>(kv, &agent_template_record_key(owner, &app_id))
                    .await?
                    .ok_or_else(|| reason("template_not_found", template_id))?;
            templates.reader(&record).await?
        }
    };
    validate_template(&reader, &app_id)?;
    Ok(AgentTemplate {
        source,
        app_id,
        reader,
    })
}

/// One of the owner's Agents as a template's user.
struct TemplateUser {
    record: AgentInstallRecord,
    follows: bool,
    display_name: String,
}

async fn template_users(kv: &dyn AgentKv, owner: &str) -> Result<Vec<TemplateUser>, RPCErrors> {
    let mut users = Vec::new();
    for (_, record) in list_records(kv, Some(owner)).await? {
        if record.state == AgentInstallState::Removed {
            continue;
        }
        let follows = load_agent_settings(kv, owner, &record.agent_id)
            .await?
            .unwrap_or_default()
            .template_auto_update;
        let display_name = get_value::<AgentProfile>(kv, &agent_profile_key(owner, &record.agent_id))
            .await
            .unwrap_or_default()
            .resolved_display_name(&record.agent_id);
        users.push(TemplateUser { record, follows, display_name });
    }
    Ok(users)
}

/// Which of the owner's Agents a template builds, at which version, and whether they follow it.
fn used_by(users: &[TemplateUser], template_id: &str, current: Option<&ObjId>) -> Vec<Value> {
    users
        .iter()
        .filter(|user| user.record.template_id == template_id)
        .map(|user| {
            json!({
                "agent_id": user.record.agent_id,
                "display_name": user.display_name,
                "version": user.record.template_version,
                "follows_template": user.follows,
                "update_available": current.is_some_and(|id| *id != user.record.template_app_doc_object_id),
            })
        })
        .collect()
}

/// The list entry of a template whose package cannot be opened. It has no `loader`, so it is never offered for a
/// new Agent.
fn broken_template(source: AgentTemplateSource, app_id: &AppId, version: &str, error: &RPCErrors) -> Value {
    json!({
        "template_id": template_id_of(source, app_id),
        "source": source,
        "app_id": app_id,
        "app_did": app_id.app_did().to_string(),
        "name": app_id.as_str().split('.').next().unwrap_or_default(),
        "show_name": "",
        "description": "",
        "version": version,
        "is_default": false,
        "error": error.to_string(),
    })
}

pub(crate) async fn list_agent_templates(
    kv: &dyn AgentKv,
    templates: &InstalledTemplates,
    root: &Path,
    owner: &str,
) -> Result<Vec<Value>, RPCErrors> {
    let users = template_users(kv, owner).await?;
    let mut bundled = load_install_settings(kv)
        .await?
        .agent_templates
        .into_iter()
        .collect::<Vec<_>>();
    bundled.sort_by(|left, right| left.0.cmp(&right.0));
    let mut summaries = Vec::new();
    for (raw_app_id, config) in bundled {
        let app_id = AppId::parse(&raw_app_id).map_err(template_error)?;
        let template_id = template_id_of(AgentTemplateSource::Bundled, &app_id);
        let opened = match open_bundled_template(root, &config).await {
            Ok(reader) => validate_template(&reader, &app_id).map(|_| reader),
            Err(error) => Err(error),
        };
        let (mut summary, current) = match opened {
            Ok(reader) => {
                let template = AgentTemplate {
                    source: AgentTemplateSource::Bundled,
                    app_id,
                    reader,
                };
                (template.summary(), Some(template.object_id().clone()))
            }
            Err(error) => (broken_template(AgentTemplateSource::Bundled, &app_id, "", &error), None),
        };
        summary["used_by"] = json!(used_by(&users, &template_id, current.as_ref()));
        summary["deletable"] = json!(false);
        summaries.push(summary);
    }
    let mut installed = kv.list(&format!("users/{owner}/agent_templates")).await?;
    installed.sort();
    for raw_app_id in installed {
        let app_id = AppId::parse(&raw_app_id).map_err(template_error)?;
        let template_id = template_id_of(AgentTemplateSource::Installed, &app_id);
        let Some((record, _)) =
            get_json::<AgentTemplateRecord>(kv, &agent_template_record_key(owner, &app_id)).await?
        else {
            continue;
        };
        let opened = match templates.reader(&record).await {
            Ok(reader) => validate_template(&reader, &app_id).map(|_| reader),
            Err(error) => Err(error),
        };
        let mut summary = match opened {
            Ok(reader) => AgentTemplate {
                source: AgentTemplateSource::Installed,
                app_id: app_id.clone(),
                reader,
            }
            .summary(),
            // Listed so that it can be deleted.
            Err(error) => broken_template(AgentTemplateSource::Installed, &app_id, &record.version, &error),
        };
        let users_of = used_by(&users, &template_id, Some(&record.app_doc_object_id));
        summary["deletable"] = json!(users_of.is_empty());
        summary["used_by"] = json!(users_of);
        summary["owner_user_id"] = json!(owner);
        summary["installed_at"] = json!(record.installed_at);
        summary["pikg"] = json!(record.pikg);
        summaries.push(summary);
    }
    Ok(summaries)
}

/// The template an Agent's `template_id` names now: its AppDoc object id and version. `None` when it is gone.
async fn current_template(kv: &dyn AgentKv, owner: &str, template_id: &str) -> Option<(ObjId, String)> {
    match parse_template_id(template_id).ok()? {
        (AgentTemplateSource::Bundled, app_id) => {
            let settings = load_install_settings(kv).await.ok()?;
            let config = settings.agent_templates.get(app_id.as_str())?;
            let reader = open_bundled_template(&get_buckyos_root_dir(), config).await.ok()?;
            let inspection = reader.inspection();
            Some((inspection.app_doc_object_id.clone(), inspection.app_doc.version.clone()))
        }
        (AgentTemplateSource::Installed, app_id) => {
            get_value::<AgentTemplateRecord>(kv, &agent_template_record_key(owner, &app_id))
                .await
                .map(|record| (record.app_doc_object_id, record.version))
        }
    }
}

/// XA3: an installed template leaves the owner's library; refused while any of the owner's Agents (being created
/// included) is built from it.
pub(crate) async fn delete_agent_template(
    kv: &dyn AgentKv,
    templates: &InstalledTemplates,
    owner: &str,
    app_id: &AppId,
) -> Result<AgentTemplateRecord, RPCErrors> {
    let template_id = template_id_of(AgentTemplateSource::Installed, app_id);
    let users: Vec<String> = template_users(kv, owner)
        .await?
        .into_iter()
        .filter(|user| user.record.template_id == template_id)
        .map(|user| user.record.agent_id.to_string())
        .collect();
    if !users.is_empty() {
        return Err(reason(
            "template_in_use",
            format!("{template_id} is used by {}", users.join(", ")),
        ));
    }
    let key = agent_template_record_key(owner, app_id);
    let (record, version) = get_json::<AgentTemplateRecord>(kv, &key)
        .await?
        .ok_or_else(|| reason("template_not_found", &template_id))?;
    kv.exec_tx(
        HashMap::from([(key.clone(), KVAction::Remove)]),
        Some((key, version)),
    )
    .await
    .map_err(|error| reason("template_busy", format!("the template changed concurrently ({error}); try again")))?;
    if let Err(error) = templates.bucket.delete(&record.bucket_key).await {
        warn!("unbind deleted Agent template {}: {error}", record.bucket_key);
    }
    Ok(record)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TemplateStoreAction {
    Satisfied,
    Registered,
    Updated,
}

impl TemplateStoreAction {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Satisfied => "satisfied",
            Self::Registered => "template_registered",
            Self::Updated => "template_updated",
        }
    }
}

/// Binds an inspected, staged template PIKG into the template bucket and records
/// it for the owner; a newer version replaces the owner's earlier binding.
pub(crate) async fn store_agent_template(
    kv: &dyn AgentKv,
    templates: &InstalledTemplates,
    owner: &str,
    app_doc: &AppDoc,
    app_doc_object_id: &ObjId,
    digest: &str,
    source: &ObjId,
    now: u64,
    pikg: Option<&buckyos_api::pikg_trust::PikgInstallRecord>,
) -> Result<TemplateStoreAction, RPCErrors> {
    let app_id = AppId::from_app_did(app_doc.app_did()).map_err(template_error)?;
    let key = agent_template_record_key(owner, &app_id);
    let existing = get_json::<AgentTemplateRecord>(kv, &key).await?;
    let bucket_key = format!("{owner}/{app_id}/{digest}.pikg");
    let action = match existing.as_ref() {
        None => TemplateStoreAction::Registered,
        Some((record, _)) if &record.app_doc_object_id == app_doc_object_id => {
            if record.bucket_key == bucket_key
                && templates
                    .bucket
                    .get(&record.bucket_key, Some(record.bucket_version))
                    .await?
                    .is_some()
            {
                return Ok(TemplateStoreAction::Satisfied);
            }
            TemplateStoreAction::Satisfied
        }
        Some(_) => TemplateStoreAction::Updated,
    };

    let bound = templates
        .bucket
        .put(PutRequest {
            key: bucket_key.clone(),
            obj_id: source.to_string(),
            content_type: Some("application/zip".to_string()),
            ..Default::default()
        })
        .await
        .map_err(|error| reason("template_store_failed", error))?;
    let record = AgentTemplateRecord {
        app_did: app_doc.app_did().clone(),
        app_doc_object_id: app_doc_object_id.clone(),
        version: app_doc.version.clone(),
        digest: digest.to_string(),
        bucket_key: bucket_key.clone(),
        bucket_version: bound.version,
        installed_at: now,
        pikg: pikg.cloned(),
    };
    let raw = to_json(&record)?;
    let (action_kv, main_key) = match existing.as_ref() {
        Some((_, version)) => (KVAction::Update(raw), Some((key.clone(), *version))),
        None => (KVAction::Create(raw), None),
    };
    kv.exec_tx(HashMap::from([(key, action_kv)]), main_key)
        .await?;
    if let Some((old, _)) = existing {
        if old.bucket_key != bucket_key {
            if let Err(error) = templates.bucket.delete(&old.bucket_key).await {
                warn!("unbind replaced Agent template {}: {error}", old.bucket_key);
            }
        }
    }
    Ok(action)
}

// ---------------------------------------------------------------------------
// template packages: unpacked, checked by the Loader, compared with an AgentRoot
// ---------------------------------------------------------------------------

const AGENT_SUB_PKG: &str = "agent";
const SKILLS_SUB_PKG: &str = "agent_skills";
const OPENDAN_TIMEOUT: Duration = Duration::from_secs(120);

/// A template's `agent` sub package and, when it has one, its `agent_skills` sub package, unpacked the way
/// node-daemon deploys them.
pub(crate) struct UnpackedTemplate {
    pub agent: PathBuf,
    pub skills: Option<PathBuf>,
}

async fn unpack_sub_pkg(reader: &PikgReader, name: &str, dir: &Path) -> Result<Option<PathBuf>, RPCErrors> {
    let Some((digest, entry)) = reader
        .inspection()
        .package_meta
        .content_index
        .iter()
        .find(|(_, entry)| entry.sub_pkg_name == name)
    else {
        return Ok(None);
    };
    if entry.format != crate::pikg::PIKG_CONTENT_FORMAT_TAR_GZ {
        return Err(template_error(format!("sub package `{name}` is `{}`, not tar.gz", entry.format)));
    }
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|error| reason("template_unpack_failed", error))?;
    let archive = dir.join(preferred_archive_name(name));
    reader
        .copy_content_to_file(digest, &archive)
        .await
        .map_err(template_error)?;
    let target = dir.join(name);
    let into = target.clone();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        std::fs::create_dir_all(&into)?;
        tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(&archive)?)).unpack(&into)?;
        std::fs::remove_file(&archive)
    })
    .await
    .map_err(|error| reason("template_unpack_failed", error))?
    .map_err(|error| reason("template_unpack_failed", format!("sub package `{name}`: {error}")))?;
    Ok(Some(target))
}

pub(crate) async fn unpack_template(reader: &PikgReader, dir: &Path) -> Result<UnpackedTemplate, RPCErrors> {
    let agent = unpack_sub_pkg(reader, AGENT_SUB_PKG, dir)
        .await?
        .ok_or_else(|| template_error(format!("the template has no `{AGENT_SUB_PKG}` sub package")))?;
    Ok(UnpackedTemplate {
        agent,
        skills: unpack_sub_pkg(reader, SKILLS_SUB_PKG, dir).await?,
    })
}

fn template_work_dir(label: &str) -> PathBuf {
    crate::app_install_driver::work_root().join(format!(".agent-{label}-{}", uuid::Uuid::new_v4().simple()))
}

/// The Agent Loader of this node; its own checks and sync planning are what a template is held to.
fn opendan_program() -> PathBuf {
    get_buckyos_root_dir()
        .join("bin")
        .join("opendan")
        .join(format!("opendan{}", std::env::consts::EXE_SUFFIX))
}

/// `opendan <args>`: its exit status and JSON output. `None` when this node has no opendan.
async fn run_opendan(args: &[&std::ffi::OsStr]) -> Result<Option<(i32, Value)>, RPCErrors> {
    let program = opendan_program();
    if !program.is_file() {
        return Ok(None);
    }
    let output = tokio::time::timeout(
        OPENDAN_TIMEOUT,
        tokio::process::Command::new(&program).args(args).kill_on_drop(true).output(),
    )
    .await
    .map_err(|_| reason("opendan_failed", format!("{} did not answer in time", program.display())))?
    .map_err(|error| reason("opendan_failed", format!("run {}: {error}", program.display())))?;
    let code = output.status.code().unwrap_or(-1);
    match serde_json::from_slice::<Value>(&output.stdout) {
        Ok(value) if code == 0 || code == 1 => Ok(Some((code, value))),
        _ => Err(reason(
            "opendan_failed",
            format!(
                "{} exited with {code}: {}",
                program.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        )),
    }
}

/// M8: the result of the Loader's start-up checks on a template's `agent` package.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct AgentPackageCheck {
    /// `false`: an Agent built from it would not start.
    pub ok: bool,
    /// Why the checks did not run (`opendan_unavailable`: this node has no opendan); `ok` is then true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    /// `[{file, message}]`, package-relative files.
    pub problems: Vec<Value>,
}

/// M8: `opendan check-package` on the template's unpacked `agent` sub package — the checks the Loader runs on
/// `agent.toml` at start-up, plus every behavior. Run before a template is registered.
pub(crate) async fn check_agent_template_package(reader: &PikgReader) -> Result<AgentPackageCheck, RPCErrors> {
    let dir = template_work_dir("check");
    let result = async {
        let unpacked = unpack_template(reader, &dir).await?;
        Ok::<_, RPCErrors>(
            match run_opendan(&["check-package".as_ref(), unpacked.agent.as_os_str()]).await? {
                None => AgentPackageCheck {
                    ok: true,
                    skipped: Some("opendan_unavailable".to_string()),
                    problems: Vec::new(),
                },
                Some((code, output)) => AgentPackageCheck {
                    ok: code == 0,
                    skipped: None,
                    problems: output
                        .get("problems")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                },
            },
        )
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    result
}

/// The AgentRoot of an Agent when it is on this node.
fn agent_root_of(owner: &str, agent_id: &AgentId) -> PathBuf {
    get_buckyos_root_dir()
        .join("data")
        .join("home")
        .join(owner)
        .join("agents")
        .join(agent_id.as_str())
}

/// XA6: what the Loader's sync would do to the Agent's AgentRoot with this template — files added, updated, kept
/// because the Agent changed them, removed (`opendan rootfs-plan`). `available: false` with a reason when the
/// AgentRoot is not on this node or there is no opendan to ask.
pub(crate) async fn template_change_plan(reader: &PikgReader, agent_root: &Path) -> Result<Value, RPCErrors> {
    if !agent_root.join(".meta").is_dir() {
        return Ok(json!({ "available": false, "reason": "agent_root_elsewhere" }));
    }
    let dir = template_work_dir("plan");
    let result = async {
        let unpacked = unpack_template(reader, &dir).await?;
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "rootfs-plan".as_ref(),
            "--agent-root".as_ref(),
            agent_root.as_os_str(),
            "--package".as_ref(),
            unpacked.agent.as_os_str(),
        ];
        if let Some(skills) = unpacked.skills.as_deref() {
            args.extend(["--skills-package".as_ref(), skills.as_os_str()]);
        }
        Ok::<_, RPCErrors>(match run_opendan(&args).await? {
            None => json!({ "available": false, "reason": "opendan_unavailable" }),
            Some((0, mut plan)) => {
                plan["available"] = json!(true);
                plan
            }
            Some((code, output)) => {
                return Err(reason("opendan_failed", format!("rootfs-plan exited with {code}: {output}")))
            }
        })
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    result
}

/// Binds `agent.template.update` to the summary it confirms: the Agent, the template it is on and the one it moves to.
fn template_update_digest(record: &AgentInstallRecord, template: &AgentTemplate) -> String {
    build_named_object_by_json(
        "agenttplupdate",
        &json!({
            "agent_id": record.agent_id,
            "from": record.template_app_doc_object_id,
            "template_id": template.template_id(),
            "to": template.object_id(),
        }),
    )
    .0
    .to_string()
}

// ---------------------------------------------------------------------------
// constructed runtime App
// ---------------------------------------------------------------------------

pub(crate) struct AgentRuntimePikg {
    pub app_doc: AppDoc,
    pub app_doc_object_id: ObjId,
    pub path: PathBuf,
}

fn rebase_package_name(
    name: &str,
    template_app_id: &AppId,
    agent_id: &AgentId,
) -> Result<String, RPCErrors> {
    if name == template_app_id.as_str() {
        return Ok(agent_id.to_string());
    }
    name.strip_suffix(&format!(".{template_app_id}"))
        .map(|prefix| format!("{prefix}.{agent_id}"))
        .ok_or_else(|| {
            template_error(format!(
                "package `{name}` is outside template namespace {template_app_id}"
            ))
        })
}

/// Builds the Agent's own App from a template: the AppDoc is the template's
/// with the AgentDID as AppDID and the Zone as owner; package metadata is
/// rebuilt in the new AppId namespace while payloads are reused unchanged.
pub(crate) async fn build_agent_runtime_pikg(
    template: &PikgReader,
    agent_id: &AgentId,
    show_name: &str,
    permission_mode: AgentPermissionMode,
    work_dir: &Path,
) -> Result<AgentRuntimePikg, RPCErrors> {
    let inspection = template.inspection();
    let template_doc = &inspection.app_doc;
    let template_app_id = AppId::from_app_did(template_doc.app_did()).map_err(template_error)?;
    let agent_did = agent_id.agent_did();
    let zone_did = agent_did
        .upper_did()
        .ok_or_else(|| template_error("AgentDID has no Zone"))?;
    let mut app_doc = template_doc.clone();
    app_doc.did = Some(agent_did);
    app_doc.name = agent_short_name(agent_id);
    app_doc.show_name = show_name.to_string();
    app_doc.owner = zone_did;
    app_doc.base_on = Some(inspection.app_doc_object_id.clone());
    app_doc
        .permissions
        .retain(|permission| permission.scope_path != APP_PERMISSION_USER_HOME);
    app_doc.permissions.push(PermissionItem {
        scope_path: APP_PERMISSION_USER_HOME.to_string(),
        required: true,
        actions: match permission_mode {
            AgentPermissionMode::ReadWrite => vec!["read".to_string(), "write".to_string()],
            AgentPermissionMode::ReadOnly => vec!["read".to_string()],
        },
        exp: None,
    });

    tokio::fs::create_dir_all(work_dir)
        .await
        .map_err(|error| reason("runtime_build_failed", error))?;
    let mut builder = PikgBuilder::new();
    for (sub_pkg_name, desc) in template_doc.pkg_list.iter() {
        let meta_id = desc
            .pkg_objid
            .as_ref()
            .ok_or_else(|| template_error(format!("package `{sub_pkg_name}` has no meta")))?;
        let mut meta = inspection
            .package_meta
            .package_objects
            .get(&meta_id.to_string())
            .cloned()
            .ok_or_else(|| {
                template_error(format!("package meta of `{sub_pkg_name}` is not bundled"))
            })?;
        let package_id = PackageId::parse(&desc.pkg_id).map_err(template_error)?;
        let name = rebase_package_name(&package_id.name, &template_app_id, agent_id)?;
        meta["name"] = json!(name);
        meta["version"] = json!(app_doc.version);
        let (next, new_meta_id) = builder
            .add_package_meta_value(meta)
            .map_err(template_error)?;
        builder = next;
        let mut new_desc = desc.clone();
        new_desc.pkg_id = format!("{name}#{}", app_doc.version);
        new_desc.pkg_objid = Some(new_meta_id);
        new_desc.source_url = None;
        AppInstaller::set_sub_pkg_desc(&mut app_doc, &sub_pkg_name, new_desc)?;
        if let Some(digest) = inspection
            .package_meta
            .content_index
            .iter()
            .find(|(_, entry)| entry.sub_pkg_name == sub_pkg_name)
            .map(|(digest, _)| digest.clone())
        {
            let payload = work_dir.join(preferred_archive_name(&sub_pkg_name));
            template
                .copy_content_to_file(&digest, &payload)
                .await
                .map_err(template_error)?;
            builder = builder
                .add_payload_file(sub_pkg_name.as_str(), payload)
                .map_err(template_error)?;
        }
    }
    app_doc.validate()?;
    let path = work_dir.join(format!("{agent_id}.pikg"));
    builder
        .app_doc(&app_doc)
        .map_err(template_error)?
        .write_to(&path)
        .await
        .map_err(|error| reason("runtime_build_failed", error))?;
    let reader = PikgReader::open(&path, None)
        .await
        .map_err(|error| reason("runtime_build_failed", error))?;
    reader
        .verify_all_contents()
        .await
        .map_err(|error| reason("runtime_build_failed", error))?;
    Ok(AgentRuntimePikg {
        app_doc,
        app_doc_object_id: reader.inspection().app_doc_object_id.clone(),
        path,
    })
}

pub(crate) fn new_agent_spec(
    agent_id: &AgentId,
    owner: &str,
    owner_did: DID,
    public_key: Jwk,
    permission_mode: AgentPermissionMode,
) -> Result<AgentSpec, RPCErrors> {
    let agent_did = agent_id.agent_did();
    let agent_doc = AgentDocument::new(agent_did.clone(), owner_did, public_key);
    let doc_value = serde_json::to_value(&agent_doc)
        .map_err(|error| RPCErrors::ReasonError(format!("serialize AgentDocument: {error}")))?;
    let (agent_doc_object_id, _) = build_named_object_by_json("agentdoc", &doc_value);
    let target = AppInstanceId::new(
        AppId::parse(agent_id.as_str()).map_err(RPCErrors::ReasonError)?,
        owner,
    )
    .map_err(RPCErrors::ReasonError)?;
    let spec = AgentSpec {
        schema_version: AGENT_SPEC_SCHEMA_VERSION,
        agent_id: agent_id.clone(),
        agent_did: agent_did.clone(),
        agent_doc_object_id: agent_doc_object_id.clone(),
        agent_doc,
        binding: AgentServiceBinding {
            schema_version: AGENT_SPEC_SCHEMA_VERSION,
            agent_did,
            agent_doc_object_id,
            target_app_instance_id: target,
            service_name: AGENT_SERVICE_NAME.to_string(),
            generation: 1,
        },
        permission_mode,
        generation: 1,
    };
    spec.validate().map_err(RPCErrors::ReasonError)?;
    Ok(spec)
}

// ---------------------------------------------------------------------------
// creation request
// ---------------------------------------------------------------------------

fn validate_bot_token(token: &str) -> Result<(), RPCErrors> {
    let valid = token.split_once(':').is_some_and(|(bot_id, secret)| {
        !bot_id.is_empty()
            && bot_id.bytes().all(|byte| byte.is_ascii_digit())
            && !secret.is_empty()
            && secret
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    });
    if valid {
        Ok(())
    } else {
        Err(reason(
            "invalid_bot_token",
            "a Telegram bot token looks like `123456:ABC-def_123`",
        ))
    }
}

/// A stored Telegram account id: the bare user id.
fn telegram_account(account_id: &str) -> Result<&str, RPCErrors> {
    let account_id = account_id.trim();
    if account_id.starts_with("user:") {
        return Err(RPCErrors::ReasonError(
            buckyos_api::completed_install::pre_release_data(
                "Telegram account of the profile",
                account_id,
                "a bare Telegram user id",
            ),
        ));
    }
    Ok(account_id)
}

/// Online check of a bot token; returns the bot's own Telegram id.
async fn verify_telegram_bot(bot_token: &str) -> Result<String, AgentFailure> {
    let unreachable = |error: reqwest::Error| {
        AgentFailure::new(
            "telegram_unreachable",
            format!("cannot reach Telegram: {}", error.without_url()),
            true,
        )
    };
    let client = reqwest::Client::builder()
        .timeout(TELEGRAM_TIMEOUT)
        .build()
        .map_err(unreachable)?;
    let body: Value = client
        .get(format!("{TELEGRAM_API}/bot{bot_token}/getMe"))
        .send()
        .await
        .map_err(unreachable)?
        .json()
        .await
        .map_err(unreachable)?;
    let bot_id = body
        .get("result")
        .and_then(|result| result.get("id"))
        .and_then(|id| {
            id.as_i64()
                .map(|id| id.to_string())
                .or_else(|| id.as_str().map(str::to_string))
        });
    match (body.get("ok").and_then(Value::as_bool), bot_id) {
        (Some(true), Some(bot_id)) => Ok(bot_id),
        _ => Err(AgentFailure::new(
            "telegram_bot_invalid",
            body.get("description")
                .and_then(Value::as_str)
                .unwrap_or("Telegram rejected the bot token"),
            true,
        )),
    }
}

fn validate_avatar(avatar: &str) -> Result<(), RPCErrors> {
    validate_image_data_url("avatar", avatar, MAX_AVATAR_PX)
}

fn optional_text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn parse_profile(value: Option<&Value>) -> Result<AgentProfile, RPCErrors> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(AgentProfile::default());
    };
    if !value.is_object() {
        return Err(RPCErrors::ParseRequestError(
            "profile must be an object".to_string(),
        ));
    }
    let profile = AgentProfile {
        display_name: optional_text(value.get("display_name")),
        avatar: optional_text(value.get("avatar")),
        bio: optional_text(value.get("bio")),
    };
    if let Some(avatar) = profile.avatar.as_deref() {
        validate_avatar(avatar)?;
    }
    Ok(profile)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AgentCreateRequest {
    pub idempotency_key: String,
    pub name: String,
    pub profile: AgentProfile,
    pub permission_mode: AgentPermissionMode,
    pub runtimes: Option<Value>,
    pub default_runtime_id: Option<Value>,
    pub role_supplement: String,
    pub allow_group: bool,
    pub allow_other_users: bool,
    pub template_id: String,
    pub template_auto_update: bool,
    pub desktop_entry: Option<String>,
    pub bot_token: Option<String>,
    pub homestation: bool,
    pub auto_share_results: bool,
}

impl AgentCreateRequest {
    pub(crate) fn parse(params: &Value) -> Result<Self, RPCErrors> {
        let required = |key: &str| {
            optional_text(params.get(key))
                .ok_or_else(|| RPCErrors::ParseRequestError(format!("Missing {key}")))
        };
        let flag = |key: &str, default: bool| match params.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(Value::Bool(value)) => Ok(*value),
            Some(_) => Err(RPCErrors::ParseRequestError(format!(
                "{key} must be a boolean"
            ))),
        };
        let bot_token = match params.get("msg_tunnel") {
            None | Some(Value::Null) => None,
            Some(tunnel) => {
                if tunnel.get("platform").and_then(Value::as_str) != Some(TELEGRAM) {
                    return Err(RPCErrors::ParseRequestError(
                        "msg_tunnel.platform must be telegram".to_string(),
                    ));
                }
                let bot_token = optional_text(tunnel.get("bot_token")).ok_or_else(|| {
                    RPCErrors::ParseRequestError("Missing msg_tunnel.bot_token".to_string())
                })?;
                validate_bot_token(&bot_token)?;
                Some(bot_token)
            }
        };
        Ok(Self {
            idempotency_key: required("idempotency_key")?,
            name: params
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string(),
            profile: parse_profile(params.get("profile"))?,
            permission_mode: match params.get("permission_mode") {
                None => AgentPermissionMode::default(),
                Some(value) => serde_json::from_value(value.clone()).map_err(|_| {
                    RPCErrors::ParseRequestError(
                        "permission_mode must be read_write or read_only".to_string(),
                    )
                })?,
            },
            runtimes: params.get("runtimes").cloned(),
            default_runtime_id: params.get("default_runtime_id").cloned(),
            role_supplement: params
                .get("role_supplement")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string(),
            allow_group: flag("allow_group", true)?,
            allow_other_users: flag("allow_other_users", false)?,
            template_id: required("template_id")?,
            template_auto_update: flag("template_auto_update", true)?,
            desktop_entry: optional_text(params.get("desktop_entry")),
            bot_token,
            homestation: flag("homestation", true)?,
            auto_share_results: flag("auto_share_results", true)?,
        })
    }

    pub(crate) fn fingerprint(&self) -> String {
        let mut material = json!({
            "name": self.name,
            "profile": self.profile,
            "permission_mode": self.permission_mode,
            "role_supplement": self.role_supplement,
            "allow_group": self.allow_group,
            "allow_other_users": self.allow_other_users,
            "template_id": self.template_id,
            "template_auto_update": self.template_auto_update,
            "desktop_entry": self.desktop_entry,
            "bot_token": self.bot_token,
            "homestation": self.homestation,
            "auto_share_results": self.auto_share_results,
        });
        if let Some(runtimes) = &self.runtimes {
            material["runtimes"] = runtimes.clone();
        }
        if let Some(default_runtime_id) = &self.default_runtime_id {
            material["default_runtime_id"] = default_runtime_id.clone();
        }
        build_named_object_by_json("agentreq", &material)
            .0
            .to_string()
    }

    async fn settings_with_runtimes(
        &self,
        kv: &dyn AgentKv,
        owner: &str,
    ) -> Result<AgentSettings, RPCErrors> {
        let mut settings = self.settings();
        crate::agent_runtimes::apply_create_defaults(kv, owner, &mut settings).await;
        crate::agent_runtimes::apply_update(
            kv,
            owner,
            None,
            &mut settings,
            self.runtimes.as_ref(),
            self.default_runtime_id.as_ref(),
        )
        .await?;
        // An Agent that runs in its container needs somewhere to run it.
        if settings.effective_default_runtime() == buckyos_api::CONTAINER_RUNTIME_ID
            && !crate::agent_runtimes::container_available(kv).await
        {
            return Err(reason(
                "container_unavailable",
                "no node of this zone runs containers: the Agent has to run on the host",
            ));
        }
        Ok(settings)
    }

    fn settings(&self) -> AgentSettings {
        AgentSettings {
            allow_group: self.allow_group,
            role_supplement: self.role_supplement.clone(),
            template_auto_update: self.template_auto_update,
            desktop_entry: self.desktop_entry.clone(),
            homestation: self.homestation,
            auto_share_results: self.auto_share_results,
            msg_tunnels: self
                .bot_token
                .iter()
                .map(|bot_token| AgentMsgTunnelSettings {
                    platform: TELEGRAM.to_string(),
                    bot_token: bot_token.clone(),
                    bot_account_id: None,
                })
                .collect(),
            ..AgentSettings::default()
        }
    }
}

pub(crate) fn initial_record(
    spec: AgentSpec,
    request: &AgentCreateRequest,
    fingerprint: &str,
    template_id: String,
    template_source: AgentTemplateSource,
    template: BuiltFromTemplate,
    now: u64,
) -> AgentInstallRecord {
    AgentInstallRecord {
        schema_version: AGENT_SPEC_SCHEMA_VERSION,
        agent_id: spec.agent_id.clone(),
        agent_doc_object_id: spec.agent_doc_object_id.clone(),
        target_app_instance_id: spec.binding.target_app_instance_id.clone(),
        service_name: spec.binding.service_name.clone(),
        generation: spec.generation,
        state: AgentInstallState::Provisioning,
        step: AgentCreateStep::Runtime,
        last_error: None,
        idempotency_key: request.idempotency_key.clone(),
        request_fingerprint: fingerprint.to_string(),
        pending_spec: Some(spec),
        runtime_task_id: None,
        tunnel_state: if request.bot_token.is_some() {
            AgentTunnelState::Pending
        } else {
            AgentTunnelState::None
        },
        template_id,
        template_source,
        template_app_did: template.app_did,
        template_app_doc_object_id: template.app_doc_object_id,
        template_version: template.version,
        created_at: now,
        updated_at: now,
    }
}

/// Step 1: the identity reservation. Everything is created in one
/// transaction; no `spec` exists yet, so nothing loads or routes the Agent.
pub(crate) fn reservation_actions(
    owner: &str,
    record: &AgentInstallRecord,
    private_key_pem: &str,
    settings: &AgentSettings,
    profile: &AgentProfile,
) -> Result<HashMap<String, KVAction>, RPCErrors> {
    let agent_id = &record.agent_id;
    Ok(HashMap::from([
        (
            agent_install_record_key(owner, agent_id),
            KVAction::Create(to_json(record)?),
        ),
        (
            agent_key_path(owner, agent_id),
            KVAction::Create(private_key_pem.to_string()),
        ),
        (
            agent_settings_key(owner, agent_id),
            KVAction::Create(to_json(settings)?),
        ),
        (
            agent_profile_key(owner, agent_id),
            KVAction::Create(to_json(profile)?),
        ),
        (
            reservation_key(agent_id),
            KVAction::Create(to_json(&AgentNameReservation {
                owner_user_id: owner.to_string(),
            })?),
        ),
    ]))
}

/// Applies `agent.create.retry` to a failed record. Returns the settings to
/// write back when the tunnel is skipped.
pub(crate) fn prepare_retry(
    record: &mut AgentInstallRecord,
    settings: Option<AgentSettings>,
    skip_tunnel: bool,
    now: u64,
) -> Result<Option<AgentSettings>, RPCErrors> {
    if record.state != AgentInstallState::Failed {
        return Err(reason(
            "not_failed",
            "only a failed creation can be retried",
        ));
    }
    let step = record
        .last_error
        .take()
        .map(|error| error.step)
        .unwrap_or(record.step);
    let mut settings_change = None;
    if step == AgentCreateStep::Tunnel && skip_tunnel {
        record.tunnel_state = AgentTunnelState::Skipped;
        record.step = AgentCreateStep::Start;
        let mut settings = settings.unwrap_or_default();
        settings.msg_tunnels.clear();
        settings_change = Some(settings);
    } else {
        record.step = step;
        if step == AgentCreateStep::Tunnel {
            record.tunnel_state = AgentTunnelState::Pending;
        }
    }
    record.state = match record.step {
        AgentCreateStep::Runtime | AgentCreateStep::Bind => AgentInstallState::Provisioning,
        _ => AgentInstallState::Bound,
    };
    record.updated_at = now;
    Ok(settings_change)
}

fn cancel_allowed(record: &AgentInstallRecord) -> bool {
    match record.state {
        AgentInstallState::Provisioning => true,
        AgentInstallState::Failed => matches!(
            record.last_error.as_ref().map(|error| error.step),
            Some(AgentCreateStep::Runtime | AgentCreateStep::Bind)
        ),
        _ => false,
    }
}

/// What is left of a removed Agent's settings until its runtime App is uninstalled: the runtime it runs on.
/// Without it the scheduler takes the App for one that needs a container (`native_agent_node`); a Zone without
/// containers then has no node for it, and an install still in flight never ends.
fn placement_only(settings: AgentSettings) -> AgentSettings {
    AgentSettings {
        runtimes: settings.runtimes,
        default_runtime_id: settings.default_runtime_id,
        ..Default::default()
    }
}

/// Deletion step 1: the record becomes `removed` and every identity key the
/// runtime could load goes away in the same transaction. Of the settings only
/// the placement of the runtime App stays, until `finish_removal`.
pub(crate) async fn begin_agent_removal(
    kv: &dyn AgentKv,
    owner: &str,
    agent_id: &AgentId,
    now: u64,
) -> Result<(), RPCErrors> {
    for _ in 0..3 {
        let (mut record, version) = load_record(kv, owner, agent_id)
            .await?
            .ok_or_else(|| reason("agent_not_found", agent_id))?;
        if record.state == AgentInstallState::Removed {
            return Ok(());
        }
        record.state = AgentInstallState::Removed;
        record.last_error = None;
        record.pending_spec = None;
        record.updated_at = now;
        let settings = match load_agent_settings(kv, owner, agent_id).await {
            Ok(Some(settings)) => KVAction::Update(to_json(&placement_only(settings))?),
            Ok(None) => KVAction::Remove,
            // Settings that cannot be read place nothing, and do not keep the Agent from being removed.
            Err(error) => {
                warn!("settings of removed Agent {agent_id} are dropped: {error}");
                KVAction::Remove
            }
        };
        let mut actions: HashMap<_, _> = [
            agent_spec_key(owner, agent_id),
            agent_key_path(owner, agent_id),
            agent_profile_key(owner, agent_id),
            agent_info_key(owner, agent_id),
        ]
        .into_iter()
        .map(|key| (key, KVAction::Remove))
        .collect();
        actions.insert(agent_settings_key(owner, agent_id), settings);
        if commit_record(kv, owner, &record, version, actions)
            .await?
            .is_some()
        {
            return Ok(());
        }
    }
    Err(reason(
        "agent_busy",
        "the Agent changed concurrently; try again",
    ))
}

/// `agent.delete`. Cancelling a creation is not a deletion: `agent.create.cancel`
/// goes to `begin_agent_removal` directly.
pub(crate) async fn delete_agent(
    kv: &dyn AgentKv,
    owner: &str,
    agent_id: &AgentId,
    now: u64,
) -> Result<(), RPCErrors> {
    require_not_main(kv, owner, agent_id).await?;
    begin_agent_removal(kv, owner, agent_id, now).await
}

/// After creation the install record shows whether a message tunnel is bound;
/// during creation the tunnel step sets it.
async fn record_tunnel_state(
    kv: &dyn AgentKv,
    owner: &str,
    agent_id: &AgentId,
    bound: bool,
    now: u64,
) -> Result<(), RPCErrors> {
    let state = if bound {
        AgentTunnelState::Bound
    } else {
        AgentTunnelState::None
    };
    for _ in 0..3 {
        let Some((mut record, version)) = load_record(kv, owner, agent_id).await? else {
            return Ok(());
        };
        if record.state != AgentInstallState::Ready || record.tunnel_state == state {
            return Ok(());
        }
        record.tunnel_state = state;
        record.updated_at = now;
        if commit_record(kv, owner, &record, version, HashMap::new())
            .await?
            .is_some()
        {
            return Ok(());
        }
    }
    Err(reason(
        "agent_busy",
        "the Agent changed concurrently; try again",
    ))
}

// ---------------------------------------------------------------------------
// creation driver
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentFailure {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl AgentFailure {
    pub(crate) fn new(code: &str, message: impl Display, retryable: bool) -> Self {
        Self {
            code: code.to_string(),
            message: message.to_string(),
            retryable,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BuiltFromTemplate {
    pub app_did: DID,
    pub app_doc_object_id: ObjId,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RuntimeSubmit {
    Satisfied(BuiltFromTemplate),
    Task(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskKind {
    Install,
    Uninstall,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskState {
    Running,
    Succeeded,
    Failed(AgentFailure),
    /// Paused, or waiting on an error it can be resumed from.
    Stalled(AgentFailure),
}

/// Side effects of the creation/removal state machine.
#[async_trait]
pub(crate) trait AgentDriverOps: Send + Sync {
    fn kv(&self) -> &dyn AgentKv;
    async fn submit_runtime(
        &self,
        owner: &str,
        record: &AgentInstallRecord,
    ) -> Result<RuntimeSubmit, AgentFailure>;
    async fn task_state(
        &self,
        owner: &str,
        task_id: &str,
    ) -> Result<(TaskKind, TaskState), RPCErrors>;
    async fn resume_runtime(&self, owner: &str, task_id: &str) -> Result<String, AgentFailure>;
    async fn refresh_rbac(&self) -> Result<(), RPCErrors>;
    async fn verify_telegram_bot(&self, bot_token: &str) -> Result<String, AgentFailure>;
    async fn reload_msg_center(&self) -> Result<(), RPCErrors>;
    async fn start_uninstall(
        &self,
        owner: &str,
        record: &AgentInstallRecord,
        after_failed_task: Option<&str>,
    ) -> Result<Option<String>, RPCErrors>;
    fn now(&self) -> u64;
    fn poll_interval(&self) -> Duration;
    fn start_timeout_secs(&self) -> u64;
}

async fn fail_step(
    ops: &dyn AgentDriverOps,
    owner: &str,
    mut record: AgentInstallRecord,
    version: u64,
    step: AgentCreateStep,
    failure: AgentFailure,
) -> Result<bool, RPCErrors> {
    warn!(
        "Agent {} creation failed at {:?}: {} {}",
        record.agent_id, step, failure.code, failure.message
    );
    record.state = AgentInstallState::Failed;
    record.last_error = Some(AgentCreateError {
        step,
        code: failure.code,
        message: failure.message,
        retryable: failure.retryable,
    });
    if step == AgentCreateStep::Tunnel {
        record.tunnel_state = AgentTunnelState::Failed;
    }
    record.updated_at = ops.now();
    Ok(
        commit_record(ops.kv(), owner, &record, version, HashMap::new())
            .await?
            .is_none(),
    )
}

/// Sleeps one poll interval and reports whether the record is unchanged.
async fn still_current(
    ops: &dyn AgentDriverOps,
    owner: &str,
    agent_id: &AgentId,
    version: u64,
) -> Result<bool, RPCErrors> {
    tokio::time::sleep(ops.poll_interval()).await;
    Ok(load_record(ops.kv(), owner, agent_id)
        .await?
        .is_some_and(|(_, current)| current == version))
}

/// Runs the step the record currently points at. Returns true when the record
/// moved and the caller should evaluate it again.
pub(crate) async fn drive_agent_step(
    ops: &dyn AgentDriverOps,
    owner: &str,
    agent_id: &AgentId,
) -> Result<bool, RPCErrors> {
    let Some((record, version)) = load_record(ops.kv(), owner, agent_id).await? else {
        return Ok(false);
    };
    match (record.state, record.step) {
        (AgentInstallState::Provisioning, AgentCreateStep::Runtime) => {
            step_runtime(ops, owner, record, version).await
        }
        (AgentInstallState::Provisioning, AgentCreateStep::Bind) => {
            step_bind(ops, owner, record, version).await
        }
        (AgentInstallState::Bound, AgentCreateStep::Tunnel) => {
            step_tunnel(ops, owner, record, version).await
        }
        (AgentInstallState::Bound, AgentCreateStep::Start) => {
            step_start(ops, owner, record, version).await
        }
        (AgentInstallState::Ready, _) if record.runtime_task_id.is_some() => {
            step_runtime_update(ops, owner, record, version).await
        }
        (AgentInstallState::Removed, _) => step_remove(ops, owner, record, version).await,
        (AgentInstallState::Provisioning | AgentInstallState::Bound, step) => {
            fail_step(
                ops,
                owner,
                record,
                version,
                step,
                AgentFailure::new(
                    "invalid_step",
                    "record step does not match its state",
                    false,
                ),
            )
            .await
        }
        _ => Ok(false),
    }
}

fn apply_template(record: &mut AgentInstallRecord, template: BuiltFromTemplate) {
    record.template_app_did = template.app_did;
    record.template_app_doc_object_id = template.app_doc_object_id;
    record.template_version = template.version;
}

/// Step 2. A runtime install task that is still running is only awaited, so
/// a restarted control_panel never resubmits over its own in-flight task.
async fn step_runtime(
    ops: &dyn AgentDriverOps,
    owner: &str,
    mut record: AgentInstallRecord,
    mut version: u64,
) -> Result<bool, RPCErrors> {
    let running = match record.runtime_task_id.clone() {
        Some(task_id) => match ops.task_state(owner, &task_id).await?.1 {
            TaskState::Running => Some(task_id),
            TaskState::Stalled(_) => match ops.resume_runtime(owner, &task_id).await {
                Ok(task_id) => Some(task_id),
                Err(failure) => {
                    return fail_step(
                        ops,
                        owner,
                        record,
                        version,
                        AgentCreateStep::Runtime,
                        failure,
                    )
                    .await
                }
            },
            _ => None,
        },
        None => None,
    };
    let task_id = match running {
        Some(task_id) => Some(task_id),
        None => match ops.submit_runtime(owner, &record).await {
            Err(failure) => {
                return fail_step(
                    ops,
                    owner,
                    record,
                    version,
                    AgentCreateStep::Runtime,
                    failure,
                )
                .await
            }
            Ok(RuntimeSubmit::Satisfied(_)) => None,
            Ok(RuntimeSubmit::Task(task_id)) => Some(task_id),
        },
    };
    if let Some(task_id) = task_id {
        if record.runtime_task_id.as_deref() != Some(task_id.as_str()) {
            record.runtime_task_id = Some(task_id.clone());
            record.updated_at = ops.now();
            match commit_record(ops.kv(), owner, &record, version, HashMap::new()).await? {
                Some(next) => version = next,
                None => {
                    hand_install_to_removal(ops, owner, &record.agent_id, &task_id).await?;
                    return Ok(true);
                }
            }
        }
        loop {
            match ops.task_state(owner, &task_id).await?.1 {
                TaskState::Running => {
                    if !still_current(ops, owner, &record.agent_id, version).await? {
                        return Ok(true);
                    }
                }
                TaskState::Succeeded => break,
                TaskState::Failed(failure) | TaskState::Stalled(failure) => {
                    return fail_step(
                        ops,
                        owner,
                        record,
                        version,
                        AgentCreateStep::Runtime,
                        failure,
                    )
                    .await
                }
            }
        }
    }
    record.step = AgentCreateStep::Bind;
    record.runtime_task_id = None;
    apply_installed_template(ops, owner, &mut record).await?;
    record.updated_at = ops.now();
    commit_record(ops.kv(), owner, &record, version, HashMap::new()).await?;
    Ok(true)
}

/// The creation was cancelled while its runtime install was being submitted, so the removal does not know the task:
/// it gets it here, and waits for it as for one it found in the record. Otherwise the install would put the App in
/// place after the Agent is gone.
async fn hand_install_to_removal(
    ops: &dyn AgentDriverOps,
    owner: &str,
    agent_id: &AgentId,
    task_id: &str,
) -> Result<(), RPCErrors> {
    while let Some((mut record, version)) = load_record(ops.kv(), owner, agent_id).await? {
        if record.state != AgentInstallState::Removed {
            return Ok(());
        }
        record.runtime_task_id = Some(task_id.to_string());
        record.updated_at = ops.now();
        if commit_record(ops.kv(), owner, &record, version, HashMap::new())
            .await?
            .is_some()
        {
            return Ok(());
        }
    }
    Ok(())
}

/// The installed runtime AppDoc names the template it was built from.
async fn apply_installed_template(
    ops: &dyn AgentDriverOps,
    owner: &str,
    record: &mut AgentInstallRecord,
) -> Result<(), RPCErrors> {
    let app_id = AppId::parse(record.agent_id.as_str()).map_err(RPCErrors::ReasonError)?;
    if let Some(spec) =
        get_value::<AppServiceSpec>(ops.kv(), &user_app_spec_key(owner, &app_id)).await
    {
        if let Some(base_on) = spec.app_doc.base_on.clone() {
            record.template_app_doc_object_id = base_on;
            record.template_version = spec.app_doc.version.clone();
        }
    }
    Ok(())
}

async fn step_bind(
    ops: &dyn AgentDriverOps,
    owner: &str,
    record: AgentInstallRecord,
    version: u64,
) -> Result<bool, RPCErrors> {
    let app_id = AppId::parse(record.agent_id.as_str()).map_err(RPCErrors::ReasonError)?;
    let runtime_ready = get_value::<AppServiceSpec>(ops.kv(), &user_app_spec_key(owner, &app_id))
        .await
        .is_some_and(|spec| {
            spec.is_installed()
                && spec.app_instance_id == record.target_app_instance_id
                && spec
                    .spec_config
                    .service_config
                    .contains_key(&record.service_name)
        });
    if !runtime_ready {
        let failure = AgentFailure::new(
            "runtime_missing",
            format!(
                "runtime App {} with service `{}` is not installed",
                record.target_app_instance_id, record.service_name
            ),
            true,
        );
        return fail_step(ops, owner, record, version, AgentCreateStep::Bind, failure).await;
    }
    let Some(spec) = record.pending_spec.clone() else {
        let failure = AgentFailure::new("pending_spec_missing", "no AgentSpec to bind", false);
        return fail_step(ops, owner, record, version, AgentCreateStep::Bind, failure).await;
    };
    let mut bound = record.clone();
    bound.state = AgentInstallState::Bound;
    bound.step = if bound.tunnel_state == AgentTunnelState::Pending {
        AgentCreateStep::Tunnel
    } else {
        AgentCreateStep::Start
    };
    bound.pending_spec = None;
    bound.updated_at = ops.now();
    let actions = HashMap::from([(
        agent_spec_key(owner, &record.agent_id),
        KVAction::Create(to_json(&spec)?),
    )]);
    match commit_record(ops.kv(), owner, &bound, version, actions).await {
        Ok(Some(_)) => {
            if let Err(error) = ops.refresh_rbac().await {
                warn!(
                    "RBAC refresh after binding Agent {} failed: {error}",
                    record.agent_id
                );
            }
            Ok(true)
        }
        Ok(None) => Ok(true),
        Err(error) => {
            let failure = AgentFailure::new("bind_failed", error, true);
            fail_step(ops, owner, record, version, AgentCreateStep::Bind, failure).await
        }
    }
}

/// Step 4, after the spec exists: verify the bot token online, pin the bot's
/// Telegram id (msg-center derives session ids from it, so it never changes
/// once written) and let msg-center pick the binding up.
async fn step_tunnel(
    ops: &dyn AgentDriverOps,
    owner: &str,
    mut record: AgentInstallRecord,
    version: u64,
) -> Result<bool, RPCErrors> {
    let settings_key = agent_settings_key(owner, &record.agent_id);
    let mut settings = load_agent_settings(ops.kv(), owner, &record.agent_id)
        .await?
        .unwrap_or_default();
    record.tunnel_state = AgentTunnelState::Skipped;
    if let Some(tunnel) = settings
        .msg_tunnels
        .iter_mut()
        .find(|tunnel| tunnel.platform == TELEGRAM)
    {
        if tunnel.bot_account_id.is_none() {
            match ops.verify_telegram_bot(&tunnel.bot_token).await {
                Ok(bot_id) => tunnel.bot_account_id = Some(bot_id),
                Err(failure) => {
                    return fail_step(
                        ops,
                        owner,
                        record,
                        version,
                        AgentCreateStep::Tunnel,
                        failure,
                    )
                    .await
                }
            }
            if let Err(error) = ops
                .kv()
                .exec_tx(
                    HashMap::from([(settings_key, KVAction::Update(to_json(&settings)?))]),
                    None,
                )
                .await
            {
                let failure = AgentFailure::new("tunnel_save_failed", error, true);
                return fail_step(
                    ops,
                    owner,
                    record,
                    version,
                    AgentCreateStep::Tunnel,
                    failure,
                )
                .await;
            }
        }
        if let Err(error) = ops.reload_msg_center().await {
            let failure = AgentFailure::new("tunnel_reload_failed", error, true);
            return fail_step(
                ops,
                owner,
                record,
                version,
                AgentCreateStep::Tunnel,
                failure,
            )
            .await;
        }
        record.tunnel_state = AgentTunnelState::Bound;
    }
    record.step = AgentCreateStep::Start;
    record.updated_at = ops.now();
    commit_record(ops.kv(), owner, &record, version, HashMap::new()).await?;
    Ok(true)
}

async fn step_start(
    ops: &dyn AgentDriverOps,
    owner: &str,
    mut record: AgentInstallRecord,
    version: u64,
) -> Result<bool, RPCErrors> {
    let Some(spec) =
        get_value::<AgentSpec>(ops.kv(), &agent_spec_key(owner, &record.agent_id)).await
    else {
        let failure = AgentFailure::new("spec_missing", "AgentSpec is missing", false);
        return fail_step(ops, owner, record, version, AgentCreateStep::Start, failure).await;
    };
    let info_key = agent_info_key(owner, &record.agent_id);
    loop {
        if get_value::<AgentRuntimeInfo>(ops.kv(), &info_key)
            .await
            .is_some_and(|info| {
                info.agent_doc_object_id == spec.agent_doc_object_id
                    && info.generation == spec.generation
            })
        {
            if record.tunnel_state != AgentTunnelState::Bound {
                if let Err(error) = ops.reload_msg_center().await {
                    return fail_step(
                        ops,
                        owner,
                        record,
                        version,
                        AgentCreateStep::Start,
                        AgentFailure::new("msg_center_reload_failed", error, true),
                    )
                    .await;
                }
            }
            record.state = AgentInstallState::Ready;
            record.step = AgentCreateStep::Done;
            record.updated_at = ops.now();
            commit_record(ops.kv(), owner, &record, version, HashMap::new()).await?;
            return Ok(true);
        }
        if ops.now() >= record.updated_at.saturating_add(ops.start_timeout_secs()) {
            let mut message = format!(
                "the Agent runtime did not report the Agent loaded within {} seconds",
                ops.start_timeout_secs()
            );
            if let Some(reported) =
                runtime_start_failure(ops.kv(), &record.target_app_instance_id, record.updated_at)
                    .await
            {
                message.push_str("; ");
                message.push_str(&reported);
            }
            let failure = AgentFailure::new("start_timeout", message, true);
            return fail_step(ops, owner, record, version, AgentCreateStep::Start, failure).await;
        }
        if !still_current(ops, owner, &record.agent_id, version).await? {
            return Ok(true);
        }
    }
}

/// Why a node last said the Agent's runtime did not start since `since`, so a
/// start timeout carries the cause rather than only the wait (#763).
async fn runtime_start_failure(
    kv: &dyn AgentKv,
    runtime: &AppInstanceId,
    since: u64,
) -> Option<String> {
    let root = format!("services/{runtime}/instances");
    let mut latest: Option<(ServiceInstanceReportInfo, DeploymentError)> = None;
    for node in kv.list(&root).await.ok()? {
        let Some(mut report) =
            get_value::<ServiceInstanceReportInfo>(kv, &format!("{root}/{node}")).await
        else {
            continue;
        };
        let Some(error) = report.deployment_error.take() else {
            continue;
        };
        if report.observed_at >= since
            && latest
                .as_ref()
                .is_none_or(|(newest, _)| report.observed_at > newest.observed_at)
        {
            latest = Some((report, error));
        }
    }
    let (report, error) = latest?;
    Some(format!(
        "node {} reported {}: {}",
        report.node_id, error.code, error.message
    ))
}

async fn step_runtime_update(
    ops: &dyn AgentDriverOps,
    owner: &str,
    mut record: AgentInstallRecord,
    version: u64,
) -> Result<bool, RPCErrors> {
    let task_id = record.runtime_task_id.clone().unwrap_or_default();
    loop {
        match ops.task_state(owner, &task_id).await?.1 {
            TaskState::Running => {
                if !still_current(ops, owner, &record.agent_id, version).await? {
                    return Ok(true);
                }
            }
            TaskState::Succeeded => {
                apply_installed_template(ops, owner, &mut record).await?;
                break;
            }
            TaskState::Failed(failure) | TaskState::Stalled(failure) => {
                warn!(
                    "template update of Agent {} failed: {} {}",
                    record.agent_id, failure.code, failure.message
                );
                break;
            }
        }
    }
    record.runtime_task_id = None;
    record.updated_at = ops.now();
    commit_record(ops.kv(), owner, &record, version, HashMap::new()).await?;
    Ok(true)
}

/// Deletion steps 2-5: refresh RBAC, reload msg-center, uninstall the runtime
/// App (its AgentSpec is already gone), then drop the record and name.
async fn step_remove(
    ops: &dyn AgentDriverOps,
    owner: &str,
    mut record: AgentInstallRecord,
    mut version: u64,
) -> Result<bool, RPCErrors> {
    if let Err(error) = ops.refresh_rbac().await {
        warn!(
            "RBAC refresh while removing Agent {} failed: {error}",
            record.agent_id
        );
    }
    if let Err(error) = ops.reload_msg_center().await {
        warn!(
            "msg-center reload while removing Agent {} failed: {error}",
            record.agent_id
        );
    }
    loop {
        let mut failed_uninstall = None;
        if let Some(task_id) = record.runtime_task_id.clone() {
            match ops.task_state(owner, &task_id).await? {
                (_, TaskState::Running) => {
                    if !still_current(ops, owner, &record.agent_id, version).await? {
                        return Ok(true);
                    }
                    continue;
                }
                (TaskKind::Uninstall, TaskState::Succeeded) => {
                    return finish_removal(ops, owner, &record, version).await;
                }
                (TaskKind::Uninstall, TaskState::Failed(failure) | TaskState::Stalled(failure)) => {
                    warn!(
                        "uninstalling runtime of Agent {} failed: {}",
                        record.agent_id, failure.message
                    );
                    failed_uninstall = Some(task_id);
                }
                (TaskKind::Install, _) => {}
            }
        }
        match ops
            .start_uninstall(owner, &record, failed_uninstall.as_deref())
            .await?
        {
            None => return finish_removal(ops, owner, &record, version).await,
            Some(task_id) => {
                record.runtime_task_id = Some(task_id);
                record.updated_at = ops.now();
                match commit_record(ops.kv(), owner, &record, version, HashMap::new()).await? {
                    Some(next) if failed_uninstall.is_none() => version = next,
                    _ => return Ok(false),
                }
            }
        }
    }
}

async fn finish_removal(
    ops: &dyn AgentDriverOps,
    owner: &str,
    record: &AgentInstallRecord,
    version: u64,
) -> Result<bool, RPCErrors> {
    let key = agent_install_record_key(owner, &record.agent_id);
    let mut actions = HashMap::from([
        (key.clone(), KVAction::Remove),
        (reservation_key(&record.agent_id), KVAction::Remove),
        (agent_settings_key(owner, &record.agent_id), KVAction::Remove),
    ]);
    // The runtime App is uninstalled and its instances stopped: the run
    // slot is free for another Agent.
    if get_typed::<AgentSlot>(ops.kv(), AGENT_SLOT_KEY)
        .await?
        .is_some_and(|slot| slot.holds(owner, record.agent_id.as_str()))
    {
        actions.insert(AGENT_SLOT_KEY.to_string(), KVAction::Remove);
    }
    if let Err(error) = ops
        .kv()
        .exec_tx(actions, Some((key.clone(), version)))
        .await
    {
        return match ops.kv().get(&key).await? {
            Some((_, current)) if current == version => Err(error),
            _ => Ok(true),
        };
    }
    info!("Agent {} removed", record.agent_id);
    Ok(false)
}

fn needs_drive(record: &AgentInstallRecord) -> bool {
    match record.state {
        AgentInstallState::Provisioning | AgentInstallState::Bound | AgentInstallState::Removed => {
            true
        }
        AgentInstallState::Ready => record.runtime_task_id.is_some(),
        AgentInstallState::Failed => false,
    }
}

fn install_failure(error: RPCErrors) -> AgentFailure {
    if let RPCErrors::ReasonError(raw) = &error {
        if let Ok(install) = serde_json::from_str::<InstallError>(raw) {
            return install_error_failure(&install);
        }
    }
    AgentFailure::new("runtime_install_failed", error, true)
}

fn install_error_failure(error: &InstallError) -> AgentFailure {
    let code = serde_json::to_value(error.code)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default();
    AgentFailure::new(
        "runtime_install_failed",
        format!("{code}: {}", error.message),
        error.retryable,
    )
}

pub(crate) async fn reload_msg_center() -> Result<(), RPCErrors> {
    get_buckyos_api_runtime()?
        .get_zone_service_krpc_client(MSG_CENTER_SERVICE_NAME)
        .await?
        .call("reload_settings", json!({}))
        .await
        .map(|_| ())
}

fn internal_principal(owner: &str) -> RpcAuthPrincipal {
    RpcAuthPrincipal {
        username: owner.to_string(),
        owner_user_id: owner.to_string(),
        authenticated_app_id: INTERNAL_APP_ID.to_string(),
        user_type: UserType::Admin,
        owner_did: String::new(),
        is_user_session: false,
        is_control_panel_session: true,
        principal_kind: buckyos_api::TokenPrincipalKind::System,
        agent_permission_mode: None,
        session: crate::PrincipalSession::default(),
    }
}

struct ZoneAgentOps {
    server: ControlPanelServer,
    kv: ZoneKv,
}

#[async_trait]
impl AgentDriverOps for ZoneAgentOps {
    fn kv(&self) -> &dyn AgentKv {
        &self.kv
    }

    async fn submit_runtime(
        &self,
        owner: &str,
        record: &AgentInstallRecord,
    ) -> Result<RuntimeSubmit, AgentFailure> {
        self.server
            .submit_agent_runtime(&self.kv, owner, record)
            .await
    }

    async fn task_state(
        &self,
        owner: &str,
        task_id: &str,
    ) -> Result<(TaskKind, TaskState), RPCErrors> {
        let runtime = get_buckyos_api_runtime()?;
        let task = runtime
            .get_task_mgr_client()
            .await?
            .get_task(task_id)
            .await?;
        if task.schema_id == APP_UNINSTALL_TASK_SCHEMA_ID {
            let state = match (task.phase, task.outcome) {
                (TaskPhase::Terminal, Some(TaskOutcome::Succeeded)) => TaskState::Succeeded,
                (TaskPhase::Terminal, _) => TaskState::Failed(AgentFailure::new(
                    "runtime_uninstall_failed",
                    task.error
                        .map(|error| error.message)
                        .or(task.message)
                        .unwrap_or_else(|| "uninstall did not succeed".to_string()),
                    true,
                )),
                _ => TaskState::Running,
            };
            return Ok((TaskKind::Uninstall, state));
        }
        let status = self
            .server
            .install_engine
            .status(task_id, owner, true)
            .await
            .map_err(ControlPanelServer::install_error_to_rpc)?;
        let failure = || {
            status
                .error
                .as_ref()
                .map(install_error_failure)
                .unwrap_or_else(|| {
                    AgentFailure::new(
                        "runtime_install_failed",
                        format!("install task {task_id} did not succeed"),
                        true,
                    )
                })
        };
        let state = match (status.task_phase, status.task_outcome) {
            (TaskPhase::Terminal, Some(TaskOutcome::Succeeded)) => TaskState::Succeeded,
            (TaskPhase::Terminal, _) => TaskState::Failed(failure()),
            (TaskPhase::Paused, _) => TaskState::Stalled(failure()),
            (TaskPhase::Waiting, _) if status.error.is_some() => TaskState::Stalled(failure()),
            _ => TaskState::Running,
        };
        Ok((TaskKind::Install, state))
    }

    async fn resume_runtime(&self, owner: &str, task_id: &str) -> Result<String, AgentFailure> {
        let resumed = self
            .server
            .install_engine
            .retry(
                task_id,
                owner,
                true,
                buckyos_api::CONTROL_PANEL_SERVICE_NAME,
                &format!("agent-runtime-resume:{task_id}"),
            )
            .await
            .map_err(|error| install_error_failure(&error))?;
        self.server.install_runner.spawn_run(resumed.clone());
        Ok(resumed)
    }

    async fn refresh_rbac(&self) -> Result<(), RPCErrors> {
        refresh_rbac_by_scheduler("agent").await
    }

    async fn verify_telegram_bot(&self, bot_token: &str) -> Result<String, AgentFailure> {
        verify_telegram_bot(bot_token).await
    }

    async fn reload_msg_center(&self) -> Result<(), RPCErrors> {
        reload_msg_center().await
    }

    async fn start_uninstall(
        &self,
        owner: &str,
        record: &AgentInstallRecord,
        after_failed_task: Option<&str>,
    ) -> Result<Option<String>, RPCErrors> {
        self.server
            .start_agent_runtime_uninstall(&self.kv, owner, record, after_failed_task)
            .await
    }

    fn now(&self) -> u64 {
        buckyos_get_unix_timestamp()
    }

    fn poll_interval(&self) -> Duration {
        DRIVE_POLL
    }

    fn start_timeout_secs(&self) -> u64 {
        START_TIMEOUT_SECS
    }
}

/// Re-registers the local AppDoc authority of every Agent runtime App. The
/// override only lives in memory, so it must exist again before any resumed
/// install task resolves the AgentDID.
pub(crate) async fn register_agent_runtime_authorities() {
    let result = async {
        let kv = ZoneKv::connect().await?;
        let tasks = get_buckyos_api_runtime()?.get_task_mgr_client().await?;
        for (owner, record) in list_records(&kv, None).await? {
            let Ok(app_id) = AppId::parse(record.agent_id.as_str()) else {
                continue;
            };
            let mut app_doc = get_value::<AppServiceSpec>(&kv, &user_app_spec_key(&owner, &app_id))
                .await
                .filter(AppServiceSpec::is_installed)
                .map(|spec| spec.app_doc);
            if let Some(task_id) = record.runtime_task_id.as_deref() {
                if let Ok(task) = tasks.get_task(task_id).await {
                    let plan = match task.schema_id.as_str() {
                        APP_INSTALL_TASK_SCHEMA_ID => {
                            serde_json::from_value::<AppInstallTaskData>(task.input)
                                .ok()
                                .and_then(|data| data.request.submitted_plan)
                        }
                        APP_UPDATE_TASK_SCHEMA_ID => {
                            serde_json::from_value::<AppUpdateTaskData>(task.input)
                                .ok()
                                .and_then(|data| data.request.submitted_plan)
                        }
                        _ => None,
                    };
                    if let Some(plan) = plan {
                        app_doc = Some(plan.app_doc);
                    }
                }
            }
            let Some(app_doc) = app_doc else {
                continue;
            };
            let value = serde_json::to_value(&app_doc)
                .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;
            register_app_doc_authority(app_doc.app_did(), value, "agent-runtime")?;
        }
        Ok::<(), RPCErrors>(())
    }
    .await;
    if let Err(error) = result {
        warn!("register Agent runtime authorities failed: {error}");
    }
}

// ---------------------------------------------------------------------------
// views
// ---------------------------------------------------------------------------

fn settings_view(settings: &AgentSettings) -> Value {
    let mut view = json!({
        "enabled": settings.enabled,
        "auto_start": settings.auto_start,
        "allow_other_users": settings.allow_other_users,
        "allow_group": settings.allow_group,
        "group_chat": settings.group_chat,
        "role_supplement": settings.role_supplement,
        "template_auto_update": settings.template_auto_update,
        "desktop_entry": settings.desktop_entry,
        "homestation": settings.homestation,
        "auto_share_results": settings.auto_share_results,
        "msg_tunnels": settings.msg_tunnels.iter().map(|tunnel| json!({
            "platform": tunnel.platform,
            "bot_account_id": tunnel.bot_account_id,
        })).collect::<Vec<_>>(),
    });
    view.as_object_mut()
        .unwrap()
        .extend(crate::agent_runtimes::settings_view(settings));
    view
}

fn runtime_view(spec: &AppServiceSpec) -> Value {
    json!({
        "app_instance_id": spec.app_instance_id,
        "app_host_name": spec.app_host_name,
        "has_web": spec.spec_config.expose_config.values().any(|expose| {
            expose.sub_hostname().iter().any(|host| !host.trim().is_empty())
        }),
        "state": spec.state,
    })
}

fn status_view(owner: &str, record: &AgentInstallRecord) -> Value {
    let mut status = json!({
        "agent_id": record.agent_id,
        "agent_did": record.agent_id.agent_did().to_string(),
        "owner_user_id": owner,
        "state": record.state,
        "step": record.step,
        "tunnel_state": record.tunnel_state,
        "created_at": record.created_at,
        "updated_at": record.updated_at,
    });
    if let Some(error) = record.last_error.as_ref() {
        status["last_error"] = json!(error);
    }
    if let Some(task_id) = record.runtime_task_id.as_ref() {
        status["runtime_task_id"] = json!(task_id);
    }
    status
}

// ---------------------------------------------------------------------------
// control_panel service
// ---------------------------------------------------------------------------

fn agent_key(owner: &str, agent_id: &AgentId) -> String {
    format!("{owner}/{agent_id}")
}

/// An App session changes only the Agent it is (`app:<agent_id>@<owner>`).
fn require_own_agent_for_app(
    principal: &RpcAuthPrincipal,
    agent_id: &AgentId,
) -> Result<(), RPCErrors> {
    if principal.principal_kind != TokenPrincipalKind::App {
        return Ok(());
    }
    match AuthTarget::from_canonical_key(&principal.authenticated_app_id) {
        Ok(AuthTarget::App { app_instance_id })
            if app_instance_id.app_id().as_str() == agent_id.as_str() =>
        {
            Ok(())
        }
        _ => Err(RPCErrors::NoPermission(format!(
            "{} may change only its own Agent's message tunnels",
            principal.authenticated_app_id
        ))),
    }
}

impl ControlPanelServer {
    fn require_agent_creator(
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<&RpcAuthPrincipal, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        if principal.user_type.can_create_agent() {
            Ok(principal)
        } else {
            Err(reason("limited_user", "limited users cannot create Agents"))
        }
    }

    fn principal_admin(principal: &RpcAuthPrincipal) -> bool {
        principal.user_type.is_privileged()
    }

    fn param_agent_id(req: &RPCRequest) -> Result<AgentId, RPCErrors> {
        let raw = Self::require_param_str(req, "agent_id")?;
        AgentId::parse(raw.trim()).map_err(|_| reason("agent_not_found", raw))
    }

    /// Finds an Agent the caller may manage: its owner or an admin.
    async fn locate_agent(
        kv: &dyn AgentKv,
        principal: &RpcAuthPrincipal,
        agent_id: &AgentId,
        include_removed: bool,
    ) -> Result<(String, AgentInstallRecord, u64), RPCErrors> {
        let not_found = || reason("agent_not_found", agent_id);
        let owner = get_typed::<AgentNameReservation>(kv, &reservation_key(agent_id))
            .await?
            .ok_or_else(not_found)?
            .owner_user_id;
        if owner != principal.owner_user_id && !Self::principal_admin(principal) {
            return Err(not_found());
        }
        let (record, version) = load_record(kv, &owner, agent_id)
            .await?
            .ok_or_else(not_found)?;
        if record.state == AgentInstallState::Removed && !include_removed {
            return Err(not_found());
        }
        Ok((owner, record, version))
    }

    fn claim_agent(&self, key: &str) -> bool {
        let mut drives = self.agent_drives.lock().unwrap();
        if let Some(dirty) = drives.get_mut(key) {
            *dirty = true;
            return false;
        }
        drives.insert(key.to_string(), false);
        true
    }

    /// Releases a claim; true when someone asked for another pass meanwhile.
    fn release_agent(&self, key: &str) -> bool {
        let mut drives = self.agent_drives.lock().unwrap();
        match drives.get_mut(key) {
            Some(dirty) if *dirty => {
                *dirty = false;
                true
            }
            _ => {
                drives.remove(key);
                false
            }
        }
    }

    pub(crate) fn schedule_agent_drive(&self, owner: &str, agent_id: &AgentId) {
        let key = agent_key(owner, agent_id);
        if !self.claim_agent(&key) {
            return;
        }
        let server = self.clone();
        let owner = owner.to_string();
        let agent_id = agent_id.clone();
        tokio::spawn(async move {
            loop {
                match ZoneKv::connect().await {
                    Ok(kv) => {
                        let ops = ZoneAgentOps {
                            server: server.clone(),
                            kv,
                        };
                        for _ in 0..MAX_DRIVE_STEPS {
                            match drive_agent_step(&ops, &owner, &agent_id).await {
                                Ok(true) => continue,
                                Ok(false) => break,
                                Err(error) => {
                                    warn!("Agent {key} drive deferred: {error}");
                                    break;
                                }
                            }
                        }
                    }
                    Err(error) => warn!("Agent {key} drive deferred: {error}"),
                }
                if !server.release_agent(&key) {
                    break;
                }
            }
        });
    }

    async fn sweep_agents(&self) -> Result<(), RPCErrors> {
        let kv = ZoneKv::connect().await?;
        for (owner, record) in list_records(&kv, None).await? {
            if needs_drive(&record) {
                self.schedule_agent_drive(&owner, &record.agent_id);
            }
        }
        Ok(())
    }

    /// Startup scan and low-frequency sweep that resume every unfinished
    /// creation, removal or runtime update from its persisted record.
    pub(crate) fn start_agent_driver(&self) {
        let server = self.clone();
        tokio::spawn(async move {
            loop {
                if let Err(error) = server.sweep_agents().await {
                    warn!("Agent sweep failed: {error}");
                }
                tokio::time::sleep(DRIVE_SWEEP).await;
            }
        });
    }

    async fn submit_agent_runtime(
        &self,
        kv: &dyn AgentKv,
        owner: &str,
        record: &AgentInstallRecord,
    ) -> Result<RuntimeSubmit, AgentFailure> {
        let templates = InstalledTemplates::open()
            .await
            .map_err(|error| AgentFailure::new("template_unavailable", error, true))?;
        let template = load_agent_template(
            kv,
            &templates,
            &get_buckyos_root_dir(),
            owner,
            &record.template_id,
        )
        .await
        .map_err(|error| AgentFailure::new("template_unavailable", error, true))?;
        let profile = get_value::<AgentProfile>(kv, &agent_profile_key(owner, &record.agent_id))
            .await
            .unwrap_or_default();
        let show_name = profile.resolved_display_name(&record.agent_id);
        let spec = match record.pending_spec.as_ref() {
            Some(spec) => spec.clone(),
            None => get_json::<AgentSpec>(kv, &agent_spec_key(owner, &record.agent_id))
                .await
                .map_err(|error| AgentFailure::new("spec_invalid", error, false))?
                .map(|(spec, _)| spec)
                .ok_or_else(|| AgentFailure::new("spec_missing", "AgentSpec is missing", false))?,
        };
        let work_dir = crate::app_install_driver::work_root()
            .join(format!(".agent-runtime-{}", uuid::Uuid::new_v4().simple()));
        let prepared = async {
            let built = build_agent_runtime_pikg(
                &template.reader,
                &record.agent_id,
                &show_name,
                spec.permission_mode,
                &work_dir,
            )
            .await
            .map_err(|error| AgentFailure::new("runtime_build_failed", error, true))?;
            let runtime = get_buckyos_api_runtime()
                .map_err(|error| AgentFailure::new("runtime_stage_failed", error, true))?;
            let staged = self
                .staging_store
                .stage_preinstall_file(&built.path, owner, INTERNAL_APP_ID, &runtime.zone_id)
                .await
                .map_err(|error| AgentFailure::new("runtime_stage_failed", error, true))?;
            Ok::<_, AgentFailure>((built, staged))
        }
        .await;
        let _ = tokio::fs::remove_dir_all(&work_dir).await;
        let (built, staged) = prepared?;
        let app_id = AppId::parse(record.agent_id.as_str())
            .map_err(|error| AgentFailure::new("runtime_build_failed", error, false))?;
        let outcome = self
            .submit_internal_install(
                InternalInstall::AgentRuntime {
                    agent_doc_object_id: &record.agent_doc_object_id,
                    supersedes: record.runtime_task_id.as_deref(),
                },
                owner,
                &app_id,
                staged.pikg_digest.as_str(),
                &built.app_doc_object_id,
                &built.app_doc,
                staged.handle.as_str(),
                &PreInstallPlanSeed::default(),
            )
            .await
            .map_err(install_failure)?;
        Ok(match outcome.task_id {
            None => RuntimeSubmit::Satisfied(template.built_from()),
            Some(task_id) => RuntimeSubmit::Task(task_id),
        })
    }

    async fn start_agent_runtime_uninstall(
        &self,
        kv: &dyn AgentKv,
        owner: &str,
        record: &AgentInstallRecord,
        after_failed_task: Option<&str>,
    ) -> Result<Option<String>, RPCErrors> {
        let app_id = AppId::parse(record.agent_id.as_str()).map_err(RPCErrors::ReasonError)?;
        let Some(spec) = get_value::<AppServiceSpec>(kv, &user_app_spec_key(owner, &app_id))
            .await
            .filter(AppServiceSpec::is_installed)
        else {
            return Ok(None);
        };
        let principal = internal_principal(owner);
        let idempotency_key = format!(
            "agent-runtime-uninstall:{}:{}",
            record.agent_doc_object_id,
            after_failed_task.unwrap_or("first")
        );
        if let Some(task) = self
            .find_app_submit_replay(&principal, &idempotency_key)
            .await?
        {
            self.app_installer
                .spawn_lifecycle_task(task.task_id.clone());
            return Ok(Some(task.task_id));
        }
        let lease = Self::acquire_app_mutation(
            &spec.app_instance_id,
            owner,
            INTERNAL_APP_ID,
            &idempotency_key,
        )
        .await?;
        let task_id = match self
            .app_installer
            .uninstall_app(
                &spec,
                &spec.app_instance_id.to_string(),
                AppDataDisposition::Retain,
                owner,
                INTERNAL_APP_ID,
                &idempotency_key,
            )
            .await
        {
            Ok(task_id) => task_id,
            Err(error) => {
                Self::release_app_mutation_key(&lease).await;
                return Err(error);
            }
        };
        Self::bind_app_mutation_task(&lease, &task_id).await?;
        self.app_installer.spawn_lifecycle_task(task_id.clone());
        Ok(Some(task_id))
    }

    /// apps.submit of an Agent PIKG: register it as the submitter's template
    /// instead of deploying it.
    pub(crate) async fn register_agent_template(
        &self,
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
        inspection: &InstallInspection,
        pikg: &buckyos_api::pikg_trust::PikgInstallRecord,
    ) -> Result<Value, RPCErrors> {
        let InstallSource::LocalPikg { staging_handle } = Self::parse_install_source(req)? else {
            return Err(reason(
                "template_source_unsupported",
                "Agent templates are installed from a PIKG",
            ));
        };
        let InstallSourceIdentity::Pikg { pikg_digest, .. } = &inspection.plan.source_identity
        else {
            return Err(reason(
                "template_source_unsupported",
                "Agent templates are installed from a PIKG",
            ));
        };
        let readiness = &inspection.status.readiness;
        if !readiness.trust.is_ready() || !readiness.package_integrity.is_ready() {
            return Err(Self::install_error_to_rpc(InstallError::new(
                InstallStage::Inspect,
                InstallErrorCode::TrustResolutionRequired,
                false,
                "Agent template PIKG is not trusted or not intact",
            )));
        }
        let runtime = get_buckyos_api_runtime()?;
        let (metadata, staged) = self
            .staging_store
            .resolve(
                &staging_handle,
                &principal.username,
                &principal.authenticated_app_id,
                &runtime.zone_id,
                PikgStagingPurpose::Inspect,
                None,
            )
            .await?;
        let reader = self
            .staging_store
            .reader(&staged, &metadata.pikg_digest)
            .await
            .map_err(template_error)?;
        let template = reader.inspection();
        if &metadata.pikg_digest != pikg_digest
            || template.app_doc_object_id != inspection.plan.app.object_id
        {
            return Err(template_error(
                "the staged PIKG is not the inspected App Document",
            ));
        }
        validate_template(&reader, inspection.plan.app_instance_id.app_id())?;
        let owner = inspection.plan.owner_user_id.clone();
        let kv = ZoneKv::connect().await?;
        let action = store_agent_template(
            &kv,
            &InstalledTemplates::open().await?,
            &owner,
            &template.app_doc,
            &template.app_doc_object_id,
            pikg_digest,
            &staged,
            buckyos_get_unix_timestamp(),
            Some(pikg),
        )
        .await?;
        info!(
            "Agent template {} for {owner}: {}",
            inspection.plan.app_instance_id.app_id(),
            action.as_str()
        );
        if action == TemplateStoreAction::Updated {
            let server = self.clone();
            tokio::spawn(async move {
                if let Err(error) = server.refresh_agent_templates().await {
                    warn!("Agent template update failed: {error}");
                }
            });
        }
        Ok(json!({
            "action": action.as_str(),
            "task_id": null,
            "template_id": template_id_of(
                AgentTemplateSource::Installed,
                inspection.plan.app_instance_id.app_id()
            ),
            "app_doc_object_id": template.app_doc_object_id,
        }))
    }

    fn refresh_agent_templates(&self) -> BoxFuture<'static, Result<(), RPCErrors>> {
        let server = self.clone();
        Box::pin(async move {
            let kv = ZoneKv::connect().await?;
            let settings = load_install_settings(&kv).await?;
            server
                .reconcile_agent_template_updates(&settings.agent_templates)
                .await
        })
    }

    /// Rebuilds the runtime App of every auto-updating Agent whose template
    /// AppDoc changed since it was built.
    pub(crate) async fn reconcile_agent_template_updates(
        &self,
        bundled: &HashMap<String, AgentTemplateConfig>,
    ) -> Result<(), RPCErrors> {
        let kv = ZoneKv::connect().await?;
        let root = get_buckyos_root_dir();
        let mut latest: HashMap<String, Option<ObjId>> = HashMap::new();
        for (owner, record) in list_records(&kv, None).await? {
            if record.state != AgentInstallState::Ready || record.runtime_task_id.is_some() {
                continue;
            }
            let settings = load_agent_settings(&kv, &owner, &record.agent_id)
                .await?
                .unwrap_or_default();
            if !settings.template_auto_update {
                continue;
            }
            let cache_key = match record.template_source {
                AgentTemplateSource::Bundled => record.template_id.clone(),
                AgentTemplateSource::Installed => format!("{owner}/{}", record.template_id),
            };
            if !latest.contains_key(&cache_key) {
                let current = match parse_template_id(&record.template_id) {
                    Ok((AgentTemplateSource::Bundled, app_id)) => {
                        match bundled.get(app_id.as_str()) {
                            Some(config) => match open_bundled_template(&root, config).await {
                                Ok(reader) => Some(reader.inspection().app_doc_object_id.clone()),
                                Err(error) => {
                                    warn!(
                                        "Agents built from {} are not updated: its package {} cannot be opened: {error}",
                                        record.template_id, config.pikg_path
                                    );
                                    None
                                }
                            },
                            None => None,
                        }
                    }
                    Ok((AgentTemplateSource::Installed, app_id)) => {
                        get_typed::<AgentTemplateRecord>(
                            &kv,
                            &agent_template_record_key(&owner, &app_id),
                        )
                        .await?
                        .map(|template| template.app_doc_object_id)
                    }
                    Err(_) => None,
                };
                latest.insert(cache_key.clone(), current);
            }
            let Some(Some(current)) = latest.get(&cache_key) else {
                continue;
            };
            if *current == record.template_app_doc_object_id {
                continue;
            }
            if let Err(error) = self
                .start_agent_template_update(&kv, &owner, &record.agent_id)
                .await
            {
                warn!(
                    "template update of Agent {} failed: {error}",
                    record.agent_id
                );
            }
        }
        Ok(())
    }

    async fn start_agent_template_update(
        &self,
        kv: &dyn AgentKv,
        owner: &str,
        agent_id: &AgentId,
    ) -> Result<(), RPCErrors> {
        let key = agent_key(owner, agent_id);
        if !self.claim_agent(&key) {
            return Ok(());
        }
        let result = async {
            let Some((mut record, version)) = load_record(kv, owner, agent_id).await? else {
                return Ok(());
            };
            if record.state != AgentInstallState::Ready || record.runtime_task_id.is_some() {
                return Ok(());
            }
            match self.submit_agent_runtime(kv, owner, &record).await {
                Ok(RuntimeSubmit::Satisfied(template)) => apply_template(&mut record, template),
                Ok(RuntimeSubmit::Task(task_id)) => {
                    info!("Agent {agent_id} runtime update task {task_id}");
                    record.runtime_task_id = Some(task_id);
                }
                Err(failure) => {
                    return Err(reason(&failure.code, failure.message));
                }
            }
            record.updated_at = buckyos_get_unix_timestamp();
            commit_record(kv, owner, &record, version, HashMap::new()).await?;
            Ok(())
        }
        .await;
        self.release_agent(&key);
        self.schedule_agent_drive(owner, agent_id);
        result
    }

    async fn runtime_progress(&self, owner: &str, task_id: &str) -> Option<Value> {
        let status = self
            .install_engine
            .status(task_id, owner, true)
            .await
            .ok()?;
        if status.task_phase.is_terminal() {
            return None;
        }
        Some(json!({
            "phase": status.stage,
            "percent": status.completed_stages.len() * 100 / InstallStage::ALL.len(),
            "message": status.progress.and_then(|progress| progress.message),
        }))
    }

    async fn agent_status(&self, owner: &str, record: &AgentInstallRecord) -> Value {
        let mut status = status_view(owner, record);
        if let Some(task_id) = record.runtime_task_id.as_deref() {
            if let Some(progress) = self.runtime_progress(owner, task_id).await {
                status["runtime_progress"] = progress;
            }
        }
        status
    }

    async fn agent_entry(
        &self,
        kv: &dyn AgentKv,
        owner: &str,
        record: &AgentInstallRecord,
    ) -> Result<Value, RPCErrors> {
        let agent_id = &record.agent_id;
        let settings = load_agent_settings(kv, owner, agent_id)
            .await?
            .unwrap_or_default();
        let profile = get_value::<AgentProfile>(kv, &agent_profile_key(owner, agent_id))
            .await
            .unwrap_or_default();
        let spec = get_value::<AgentSpec>(kv, &agent_spec_key(owner, agent_id)).await;
        let info = get_value::<AgentRuntimeInfo>(kv, &agent_info_key(owner, agent_id)).await;
        let owner_did = match spec.as_ref().or(record.pending_spec.as_ref()) {
            Some(spec) => spec.agent_doc.owner.to_string(),
            None => get_value::<Value>(kv, &format!("users/{owner}/doc"))
                .await
                .and_then(|doc| doc.get("id").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_default(),
        };
        let app_id = AppId::parse(agent_id.as_str()).map_err(RPCErrors::ReasonError)?;
        let runtime = get_value::<AppServiceSpec>(kv, &user_app_spec_key(owner, &app_id))
            .await
            .filter(AppServiceSpec::is_installed)
            .map(|spec| runtime_view(&spec))
            .unwrap_or(Value::Null);
        let latest = current_template(kv, owner, &record.template_id).await;
        Ok(json!({
            "agent_id": agent_id,
            "agent_did": agent_id.agent_did().to_string(),
            "owner_user_id": owner,
            "owner_did": owner_did,
            "name": agent_short_name(agent_id),
            "display_name": profile.resolved_display_name(agent_id),
            "profile": profile,
            "permission_mode": spec.as_ref().or(record.pending_spec.as_ref())
                .map(|spec| spec.permission_mode).unwrap_or_default(),
            "settings": settings_view(&settings),
            "install": self.agent_status(owner, record).await,
            "template": {
                "template_id": record.template_id,
                "source": record.template_source,
                "app_did": record.template_app_did.to_string(),
                "version": record.template_version,
                "loaded_version": info.and_then(|info| info.template_version),
                "latest_version": latest.as_ref().map(|(_, version)| version),
                "update_available": latest
                    .as_ref()
                    .is_some_and(|(id, _)| *id != record.template_app_doc_object_id),
            },
            "runtime": runtime,
        }))
    }

    async fn owner_has_telegram(kv: &dyn AgentKv, owner: &str) -> Result<bool, RPCErrors> {
        let Some(contact) = get_value::<UserPrivateProfile>(kv, &format!("users/{owner}/profile"))
            .await
            .as_ref()
            .and_then(profile_system_contact)
        else {
            return Ok(false);
        };
        let mut found = false;
        for binding in contact.bindings.iter().filter(|binding| binding.platform == TELEGRAM) {
            found |= !telegram_account(&binding.account_id)?.is_empty();
        }
        Ok(found)
    }

    // ── agent.check_name ────────────────────────────────────────────────

    pub(crate) async fn handle_agent_check_name(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_agent_creator(principal)?;
        let name = Self::require_param_str(&req, "name")?.trim().to_string();
        let runtime = get_buckyos_api_runtime()?;
        let kv = ZoneKv::connect().await?;
        let index = AgentNameIndex::load(&kv, &runtime.zone_id).await?;
        let agent_did = agent_did_for(&runtime.zone_id, &name);
        let mut result = json!({
            "name": name,
            "available": true,
            "agent_id": agent_did.to_raw_host_name(),
            "agent_did": agent_did.to_string(),
        });
        if let Err(conflict) = index.check(&name) {
            result["available"] = json!(false);
            result["reason"] = json!(conflict.reason);
            result["message"] = json!(conflict.message);
            if conflict.reason != "invalid" {
                if let Some(suggestion) = index.suggest(&principal.owner_user_id, &name) {
                    result["suggestion"] = json!(suggestion);
                }
            }
        }
        Ok(RPCResponse::new(RPCResult::Success(result), req.seq))
    }

    // ── agent.list_templates ────────────────────────────────────────────

    pub(crate) async fn handle_agent_list_templates(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let kv = ZoneKv::connect().await?;
        let templates = list_agent_templates(
            &kv,
            &InstalledTemplates::open().await?,
            &get_buckyos_root_dir(),
            &principal.owner_user_id,
        )
        .await?;
        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "templates": templates })),
            req.seq,
        ))
    }

    // ── agent.template.delete / update_plan / update ────────────────────

    /// XA3: removes an installed template from a library (the caller's; an admin names another with
    /// `owner_user_id`). Package removal is an administrator's, in a sudo session.
    pub(crate) async fn handle_agent_template_delete(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        use crate::app_install_frontdoor::{require_package_actor, PackageChange};
        let actor = require_package_actor(principal, PackageChange::COMMIT)?;
        let template_id = Self::require_param_str(&req, "template_id")?;
        let owner = optional_text(req.params.get("owner_user_id"))
            .unwrap_or_else(|| principal.owner_user_id.clone());
        let (source, app_id) = parse_template_id(&template_id)?;
        if source == AgentTemplateSource::Bundled {
            return Err(reason("template_bundled", "a built-in template cannot be deleted"));
        }
        let kv = ZoneKv::connect().await?;
        if actor.acting_agent.is_some() {
            let installed = get_json::<AgentTemplateRecord>(&kv, &agent_template_record_key(&owner, &app_id)).await?;
            let recorded = installed.as_ref().and_then(|(record, _)| record.pikg.as_ref());
            require_package_actor(principal, PackageChange::recorded(recorded))?;
        }
        let record = delete_agent_template(&kv, &InstalledTemplates::open().await?, &owner, &app_id).await?;
        info!(
            "Agent template {template_id} {} of {owner} deleted by {}{}",
            record.version,
            actor.owner_user_id,
            actor.acting_agent.as_deref().map(|agent| format!(" (its Agent {agent})")).unwrap_or_default()
        );
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "template_id": template_id,
                "owner_user_id": owner,
                "version": record.version,
            })),
            req.seq,
        ))
    }

    async fn template_for_update(
        &self,
        kv: &dyn AgentKv,
        req: &RPCRequest,
        owner: &str,
        record: &AgentInstallRecord,
    ) -> Result<AgentTemplate, RPCErrors> {
        let template_id = optional_text(req.params.get("template_id")).unwrap_or_else(|| record.template_id.clone());
        load_agent_template(
            kv,
            &InstalledTemplates::open().await?,
            &get_buckyos_root_dir(),
            owner,
            &template_id,
        )
        .await
    }

    /// XA6 / M10: what moving an Agent to its template's current version (or to another template, `template_id`)
    /// does: the versions, the change summary of its AgentRoot, and the `plan_digest` `agent.template.update` binds.
    pub(crate) async fn handle_agent_template_update_plan(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let kv = ZoneKv::connect().await?;
        let (owner, record, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        let template = self.template_for_update(&kv, &req, &owner, &record).await?;
        let satisfied = template.object_id() == &record.template_app_doc_object_id
            && template.template_id() == record.template_id;
        let changes = if satisfied {
            json!({ "available": false, "reason": "satisfied" })
        } else {
            template_change_plan(&template.reader, &agent_root_of(&owner, &agent_id)).await?
        };
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "agent_id": agent_id,
                "from": {
                    "template_id": record.template_id,
                    "version": record.template_version,
                    "app_doc_object_id": record.template_app_doc_object_id,
                },
                "to": {
                    "template_id": template.template_id(),
                    "source": template.source,
                    "version": template.app_doc().version,
                    "app_doc_object_id": template.object_id(),
                },
                "satisfied": satisfied,
                "changes": changes,
                "plan_digest": template_update_digest(&record, &template),
            })),
            req.seq,
        ))
    }

    /// XA6 / M10: rebuilds the Agent from its template's current version, or from another template
    /// (`template_id`), as `agent.template.update_plan` summarized it (`plan_digest`). Works for pinned Agents too:
    /// it is the owner's explicit update. The Loader syncs the AgentRoot when the rebuilt App starts.
    pub(crate) async fn handle_agent_template_update(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let plan_digest = Self::require_param_str(&req, "plan_digest")?;
        let kv = ZoneKv::connect().await?;
        let (owner, mut record, version) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        if record.state != AgentInstallState::Ready || record.runtime_task_id.is_some() {
            return Err(reason(
                "agent_busy",
                "the Agent is being created, updated or removed; try again once it is ready",
            ));
        }
        let template = self.template_for_update(&kv, &req, &owner, &record).await?;
        // Rule A: an Agent moves an Agent to a template version its owner's password is not needed for.
        if crate::app_install_frontdoor::session_agent(principal).is_some() {
            let risk = match template.source {
                AgentTemplateSource::Bundled => buckyos_api::pikg_trust::PikgRiskLevel::Low,
                AgentTemplateSource::Installed => crate::app_install_frontdoor::recorded_risk(
                    get_json::<AgentTemplateRecord>(&kv, &agent_template_record_key(&owner, &template.app_id))
                        .await?
                        .as_ref()
                        .and_then(|(record, _)| record.pikg.as_ref()),
                ),
            };
            crate::app_install_frontdoor::require_agent_risk(principal, risk)?;
        }
        if template_update_digest(&record, &template) != plan_digest {
            return Err(reason(
                "plan_changed",
                "the template or the Agent changed since the summary was made; look at it again",
            ));
        }
        let done = |action: &str, record: &AgentInstallRecord| {
            json!({
                "action": action,
                "agent_id": agent_id,
                "template_id": record.template_id,
                "version": template.app_doc().version,
                "runtime_task_id": record.runtime_task_id,
            })
        };
        if template.object_id() == &record.template_app_doc_object_id && template.template_id() == record.template_id {
            return Ok(RPCResponse::new(RPCResult::Success(done("satisfied", &record)), req.seq));
        }
        if template.template_id() != record.template_id {
            record.template_id = template.template_id();
            record.template_source = template.source;
            record.template_app_did = template.app_doc().app_did().clone();
            record.updated_at = buckyos_get_unix_timestamp();
            commit_record(&kv, &owner, &record, version, HashMap::new())
                .await?
                .ok_or_else(|| reason("agent_busy", "the Agent changed concurrently; try again"))?;
        }
        self.start_agent_template_update(&kv, &owner, &agent_id).await?;
        let (record, _) = load_record(&kv, &owner, &agent_id)
            .await?
            .ok_or_else(|| reason("agent_not_found", &agent_id))?;
        if record.runtime_task_id.is_none() && &record.template_app_doc_object_id != template.object_id() {
            return Err(reason("agent_busy", "the Agent is busy; try again"));
        }
        info!(
            "Agent {agent_id} moves to template {} {} (asked by {})",
            record.template_id,
            template.app_doc().version,
            principal.username
        );
        Ok(RPCResponse::new(
            RPCResult::Success(done(
                if record.runtime_task_id.is_some() { "template_update_started" } else { "template_updated" },
                &record,
            )),
            req.seq,
        ))
    }

    // ── agent.create ────────────────────────────────────────────────────

    pub(crate) async fn handle_agent_create(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_agent_creator(principal)?;
        let owner = principal.owner_user_id.clone();
        let request = AgentCreateRequest::parse(&req.params)?;
        if request.allow_other_users {
            return Err(reason(
                "sharing_unsupported",
                "sharing an Agent with other users is not available yet",
            ));
        }
        let runtime = get_buckyos_api_runtime()?;
        let kv = ZoneKv::connect().await?;
        let fingerprint = request.fingerprint();
        let created = |owner: &str, record: &AgentInstallRecord| {
            json!({
                "agent_id": record.agent_id,
                "agent_did": record.agent_id.agent_did().to_string(),
                "status": status_view(owner, record),
            })
        };

        if let Ok(agent_id) =
            AgentId::from_agent_did(&agent_did_for(&runtime.zone_id, &request.name))
        {
            if let Some((record, _)) = load_record(&kv, &owner, &agent_id).await? {
                if record.idempotency_key == request.idempotency_key
                    && record.state != AgentInstallState::Removed
                {
                    if record.request_fingerprint != fingerprint {
                        return Err(reason(
                            "idempotency_conflict",
                            "the idempotency key was used for a different request",
                        ));
                    }
                    self.schedule_agent_drive(&owner, &agent_id);
                    return Ok(RPCResponse::new(
                        RPCResult::Success(created(&owner, &record)),
                        req.seq,
                    ));
                }
            }
        }
        for (_, record) in list_records(&kv, Some(&owner)).await? {
            if record.idempotency_key == request.idempotency_key {
                return Err(reason(
                    "idempotency_conflict",
                    "the idempotency key was used for a different request",
                ));
            }
        }
        require_writable_main(&kv, &owner, None, request.permission_mode).await?;

        let agent_id = AgentNameIndex::load(&kv, &runtime.zone_id)
            .await?
            .check(&request.name)
            .map_err(NameConflict::into_rpc)?;
        let template = load_agent_template(
            &kv,
            &InstalledTemplates::open().await?,
            &get_buckyos_root_dir(),
            &owner,
            &request.template_id,
        )
        .await?;
        if request.bot_token.is_some() && !Self::owner_has_telegram(&kv, &owner).await? {
            return Err(reason(
                "owner_identity_missing",
                "add your Telegram account to your profile before binding a Telegram bot",
            ));
        }
        let owner_did = get_value::<Value>(&kv, &format!("users/{owner}/doc"))
            .await
            .and_then(|doc| doc.get("id").and_then(Value::as_str).map(str::to_string))
            .or_else(|| Some(principal.owner_did.clone()).filter(|did| !did.is_empty()))
            .ok_or_else(|| reason("owner_identity_missing", "the owner has no DID document"))?;
        let owner_did =
            DID::from_str(&owner_did).map_err(|error| reason("owner_identity_missing", error))?;

        let (private_key, public_key) = generate_ed25519_key_pair();
        let public_key: Jwk = serde_json::from_value(public_key)
            .map_err(|error| RPCErrors::ReasonError(format!("invalid generated key: {error}")))?;
        let spec = new_agent_spec(
            &agent_id,
            &owner,
            owner_did,
            public_key,
            request.permission_mode,
        )?;
        let record = initial_record(
            spec,
            &request,
            &fingerprint,
            template.template_id(),
            template.source,
            template.built_from(),
            buckyos_get_unix_timestamp(),
        );
        let settings = request.settings_with_runtimes(&kv, &owner).await?;
        let mut actions = reservation_actions(
            &owner,
            &record,
            &private_key,
            &settings,
            &request.profile,
        )?;
        // A product that runs one Agent: the reservation takes the run slot
        // in the same transaction, so of two concurrent creations only one
        // can commit.
        let bounded = crate::product::current_product()
            .await?
            .capabilities
            .max_running_agents
            .is_some();
        if bounded {
            if let Some(slot) = crate::product::current_agent_slot().await? {
                return Err(agent_slot_occupied(&slot));
            }
            take_agent_slot(&mut actions, &owner, &agent_id, record.created_at)?;
        }
        if let Err(error) = kv.exec_tx(actions, None).await {
            if let Some((existing, _)) = load_record(&kv, &owner, &agent_id).await? {
                if existing.idempotency_key == request.idempotency_key
                    && existing.request_fingerprint == fingerprint
                {
                    return Ok(RPCResponse::new(
                        RPCResult::Success(created(&owner, &existing)),
                        req.seq,
                    ));
                }
            }
            if bounded {
                if let Some(slot) = crate::product::current_agent_slot().await? {
                    if !slot.holds(&owner, agent_id.as_str()) {
                        warn!("reserve Agent {agent_id} failed: run slot taken by {}", slot.agent_id);
                        return Err(agent_slot_occupied(&slot));
                    }
                }
            }
            warn!("reserve Agent {agent_id} failed: {error}");
            return Err(reason(
                "name_conflict",
                format!("`{}` was taken concurrently", request.name),
            ));
        }
        info!(
            "Agent {agent_id} reserved by {owner} from {}",
            record.template_id
        );
        self.schedule_agent_drive(&owner, &agent_id);
        Ok(RPCResponse::new(
            RPCResult::Success(created(&owner, &record)),
            req.seq,
        ))
    }

    // ── agent.create.status / retry / cancel ────────────────────────────

    pub(crate) async fn handle_agent_create_status(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let kv = ZoneKv::connect().await?;
        let (owner, record, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        Ok(RPCResponse::new(
            RPCResult::Success(self.agent_status(&owner, &record).await),
            req.seq,
        ))
    }

    pub(crate) async fn handle_agent_create_retry(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let skip_tunnel = Self::param_bool(&req, "skip_tunnel").unwrap_or(false);
        let kv = ZoneKv::connect().await?;
        let (owner, mut record, version) =
            Self::locate_agent(&kv, principal, &agent_id, false).await?;
        let settings_key = agent_settings_key(&owner, &agent_id);
        let settings = load_agent_settings(&kv, &owner, &agent_id).await?;
        let mut actions = HashMap::new();
        if let Some(settings) = prepare_retry(
            &mut record,
            settings,
            skip_tunnel,
            buckyos_get_unix_timestamp(),
        )? {
            actions.insert(settings_key, KVAction::Update(to_json(&settings)?));
        }
        commit_record(&kv, &owner, &record, version, actions)
            .await?
            .ok_or_else(|| reason("agent_busy", "the Agent changed concurrently; try again"))?;
        self.schedule_agent_drive(&owner, &agent_id);
        Ok(RPCResponse::new(
            RPCResult::Success(self.agent_status(&owner, &record).await),
            req.seq,
        ))
    }

    pub(crate) async fn handle_agent_create_cancel(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let kv = ZoneKv::connect().await?;
        let (owner, record, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        if !cancel_allowed(&record) {
            return Err(reason(
                "cancel_unavailable",
                "the Agent is already bound; delete it instead",
            ));
        }
        begin_agent_removal(&kv, &owner, &agent_id, buckyos_get_unix_timestamp()).await?;
        self.schedule_agent_drive(&owner, &agent_id);
        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "ok": true })),
            req.seq,
        ))
    }

    // ── agent.list / agent.get ──────────────────────────────────────────

    pub(crate) async fn handle_agent_list(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let kv = ZoneKv::connect().await?;
        let scope = (!Self::principal_admin(principal)).then_some(principal.owner_user_id.as_str());
        let mut agents = Vec::new();
        for (owner, record) in list_records(&kv, scope).await? {
            if record.state == AgentInstallState::Removed {
                continue;
            }
            agents.push(self.agent_entry(&kv, &owner, &record).await?);
        }
        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "agents": agents })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_agent_get(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let kv = ZoneKv::connect().await?;
        let (owner, record, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        Ok(RPCResponse::new(
            RPCResult::Success(self.agent_entry(&kv, &owner, &record).await?),
            req.seq,
        ))
    }

    // ── agent.update ────────────────────────────────────────────────────

    pub(crate) async fn handle_agent_update(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let flag = |key: &str| -> Result<Option<bool>, RPCErrors> {
            match req.params.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(_) => Self::param_bool(&req, key).map(Some).ok_or_else(|| {
                    RPCErrors::ParseRequestError(format!("{key} must be a boolean"))
                }),
            }
        };
        let allow_group = flag("allow_group")?;
        let homestation = flag("homestation")?;
        let auto_share_results = flag("auto_share_results")?;
        let template_auto_update = flag("template_auto_update")?;
        let runtimes = req.params.get("runtimes");
        let default_runtime_id = req.params.get("default_runtime_id");
        let role_supplement = match req.params.get("role_supplement") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.trim().to_string()),
            Some(_) => {
                return Err(RPCErrors::ParseRequestError(
                    "role_supplement must be a string".to_string(),
                ))
            }
        };
        let permission_mode = match req.params.get("permission_mode") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                serde_json::from_value::<AgentPermissionMode>(value.clone()).map_err(|_| {
                    RPCErrors::ParseRequestError(
                        "permission_mode must be read_write or read_only".to_string(),
                    )
                })?,
            ),
        };
        // `null` goes back to the default conditions.
        let group_chat = match req.params.get("group_chat") {
            None => None,
            Some(Value::Null) => Some(GroupChatSettings::default()),
            Some(value) => Some(
                serde_json::from_value::<GroupChatSettings>(value.clone()).map_err(|error| {
                    RPCErrors::ParseRequestError(format!("group_chat: {error}"))
                })?,
            ),
        };
        if allow_group.is_none()
            && group_chat.is_none()
            && homestation.is_none()
            && auto_share_results.is_none()
            && template_auto_update.is_none()
            && role_supplement.is_none()
            && permission_mode.is_none()
            && runtimes.is_none()
            && default_runtime_id.is_none()
        {
            return Err(RPCErrors::ParseRequestError(
                "agent.update changes allow_group, group_chat, homestation, auto_share_results, template_auto_update, role_supplement, permission_mode, runtimes or default_runtime_id".to_string(),
            ));
        }
        let kv = ZoneKv::connect().await?;
        let (owner, record, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        let key = agent_settings_key(&owner, &agent_id);
        let mut settings = load_agent_settings(&kv, &owner, &agent_id)
            .await?
            .unwrap_or_default();
        let followed = settings.template_auto_update;
        if let Some(allow_group) = allow_group {
            settings.allow_group = allow_group;
        }
        if let Some(group_chat) = group_chat {
            settings.group_chat = group_chat;
        }
        if let Some(homestation) = homestation {
            settings.homestation = homestation;
        }
        if let Some(auto_share_results) = auto_share_results {
            settings.auto_share_results = auto_share_results;
        }
        if let Some(template_auto_update) = template_auto_update {
            settings.template_auto_update = template_auto_update;
        }
        if let Some(role_supplement) = role_supplement {
            settings.role_supplement = role_supplement;
        }
        crate::agent_runtimes::apply_update(&kv, &owner, Some(&agent_id), &mut settings, runtimes, default_runtime_id).await?;
        // Without a container runtime the Agent Service has nowhere else to
        // run: the default stays on a node runtime.
        if settings.effective_default_runtime() == buckyos_api::CONTAINER_RUNTIME_ID
            && !crate::agent_runtimes::container_available(&kv).await
        {
            return Err(reason(
                "container_unavailable",
                "no node of this zone runs containers: the Agent has to run on the host",
            ));
        }
        let mut actions = HashMap::from([(key, KVAction::Update(to_json(&settings)?))]);
        let mut main_key = None;
        // The permission mode is part of the Agent's App: changing it rebuilds
        // the App from the template, which must not move a pinned Agent to a
        // newer template behind its owner's back.
        let template_moved = current_template(&kv, &owner, &record.template_id)
            .await
            .filter(|(id, _)| *id != record.template_app_doc_object_id);
        let mut rebuild = settings.template_auto_update && !followed && template_moved.is_some();
        let mut mode_changed = false;
        if let Some(mode) = permission_mode {
            let spec_key = agent_spec_key(&owner, &agent_id);
            let (mut spec, spec_version) = get_json::<AgentSpec>(&kv, &spec_key)
                .await?
                .ok_or_else(|| reason("agent_busy", "the Agent is still being created"))?;
            if spec.permission_mode != mode {
                require_writable_main(&kv, &owner, Some(&agent_id), mode).await?;
                if record.state != AgentInstallState::Ready || record.runtime_task_id.is_some() {
                    return Err(reason(
                        "agent_busy",
                        "the Agent is being created, updated or removed; try again once it is ready",
                    ));
                }
                if let (false, Some((_, latest))) = (settings.template_auto_update, &template_moved) {
                    return Err(reason(
                        "template_update_required",
                        format!(
                            "changing the permission mode rebuilds the Agent from its template, which is at {latest} while the Agent is pinned to {}: update the template first",
                            record.template_version
                        ),
                    ));
                }
                spec.permission_mode = mode;
                actions.insert(spec_key.clone(), KVAction::Update(to_json(&spec)?));
                main_key = Some((spec_key, spec_version));
                mode_changed = true;
                rebuild = true;
            }
        }
        kv.exec_tx(actions, main_key).await.map_err(|error| {
            if mode_changed {
                reason("agent_busy", "the Agent changed concurrently; try again")
            } else {
                error
            }
        })?;
        if runtimes.is_some() || mode_changed {
            if let Err(error) = refresh_rbac_by_scheduler("agent settings changed").await {
                warn!("scheduler refresh after the change of {agent_id} failed: {error}");
            }
        }
        if rebuild {
            if let Err(error) = self.start_agent_template_update(&kv, &owner, &agent_id).await {
                warn!("rebuild of Agent {agent_id} after its update failed: {error}");
            }
        }
        let record = load_record(&kv, &owner, &agent_id)
            .await?
            .map(|(record, _)| record)
            .unwrap_or(record);
        Ok(RPCResponse::new(
            RPCResult::Success(self.agent_entry(&kv, &owner, &record).await?),
            req.seq,
        ))
    }

    // ── agent.runtime_directory ──────────────────────────────────────────

    /// The runtimes the caller may assign (nodes and devices), and one
    /// Agent's assignments.
    pub(crate) async fn handle_agent_runtime_directory(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let kv = ZoneKv::connect().await?;
        let (owner, agent, settings) = match req.params.get("agent_id").filter(|v| !v.is_null()) {
            Some(_) => {
                let agent_id = Self::param_agent_id(&req)?;
                let (owner, _, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
                let settings = load_agent_settings(&kv, &owner, &agent_id).await?;
                (owner, Some(agent_id), settings)
            }
            None => (principal.owner_user_id.clone(), None, None),
        };
        let workspace = req.params.get("aiws_workspace_id").and_then(Value::as_str);
        let aiws = match (agent.as_ref(), settings.as_ref(), workspace) {
            (Some(agent), Some(settings), Some(workspace)) => Some((agent, settings, workspace)),
            _ => None,
        };
        let offers = crate::agent_runtimes::runtime_directory_with_aiws(
            &kv, &owner, aiws, crate::aiws_node::may_manage(principal) && principal.username == owner,
        ).await?;
        let container_available = crate::agent_runtimes::container_available(&kv).await;
        let others: Vec<_> = crate::agent_runtimes::assignments(&kv, &owner)
            .await?
            .into_iter()
            .filter(|(other, _)| Some(other) != agent.as_ref())
            .collect();
        Ok(RPCResponse::new(
            RPCResult::Success(crate::agent_runtimes::directory_view(
                &offers,
                settings.as_ref(),
                container_available,
                &others,
            )),
            req.seq,
        ))
    }

    // ── agent.profile.get / agent.profile.set ───────────────────────────

    pub(crate) async fn handle_agent_profile_get(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let kv = ZoneKv::connect().await?;
        let (owner, _, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        let profile = get_value::<AgentProfile>(&kv, &agent_profile_key(&owner, &agent_id))
            .await
            .unwrap_or_default();
        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "profile": profile })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_agent_profile_set(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let kv = ZoneKv::connect().await?;
        let (owner, _, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        let key = agent_profile_key(&owner, &agent_id);
        let mut profile = get_value::<AgentProfile>(&kv, &key)
            .await
            .unwrap_or_default();
        for (field, slot) in [
            ("display_name", &mut profile.display_name),
            ("avatar", &mut profile.avatar),
            ("bio", &mut profile.bio),
        ] {
            if let Some(value) = req.params.get(field).filter(|value| !value.is_null()) {
                *slot = optional_text(Some(value));
            }
        }
        if let Some(avatar) = profile.avatar.as_deref() {
            validate_avatar(avatar)?;
        }
        kv.exec_tx(
            HashMap::from([(key, KVAction::Update(to_json(&profile)?))]),
            None,
        )
        .await?;
        if let Err(error) = reload_msg_center().await {
            warn!("msg-center reload after profile update of agent {agent_id} failed: {error}");
        }
        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "profile": profile })),
            req.seq,
        ))
    }

    // ── agent.delete ────────────────────────────────────────────────────

    pub(crate) async fn handle_agent_delete(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let kv = ZoneKv::connect().await?;
        let (owner, _, _) = Self::locate_agent(&kv, principal, &agent_id, true).await?;
        delete_agent(&kv, &owner, &agent_id, buckyos_get_unix_timestamp()).await?;
        info!(
            "Agent {agent_id} removal requested by {}",
            principal.username
        );
        self.schedule_agent_drive(&owner, &agent_id);
        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "ok": true })),
            req.seq,
        ))
    }

    // ── agent.set_msg_tunnel / agent.remove_msg_tunnel ──────────────────

    pub(crate) async fn handle_agent_set_msg_tunnel(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let platform = Self::require_param_str(&req, "platform")?;
        if platform != TELEGRAM {
            return Err(RPCErrors::ParseRequestError(
                "only the telegram tunnel is supported".to_string(),
            ));
        }
        let bot_token = optional_text(req.params.get("bot_token"))
            .ok_or_else(|| RPCErrors::ParseRequestError("Missing bot_token".to_string()))?;
        validate_bot_token(&bot_token)?;
        require_own_agent_for_app(principal, &agent_id)?;
        let kv = ZoneKv::connect().await?;
        let (owner, _, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        if !Self::owner_has_telegram(&kv, &owner).await? {
            return Err(reason(
                "owner_identity_missing",
                "add your Telegram account to your profile before binding a Telegram bot",
            ));
        }
        let key = agent_settings_key(&owner, &agent_id);
        let mut settings = load_agent_settings(&kv, &owner, &agent_id)
            .await?
            .unwrap_or_default();
        let bot_account_id = match settings
            .msg_tunnels
            .iter()
            .find(|tunnel| tunnel.platform == platform && tunnel.bot_token == bot_token)
            .and_then(|tunnel| tunnel.bot_account_id.clone())
        {
            Some(bot_id) => bot_id,
            None => verify_telegram_bot(&bot_token)
                .await
                .map_err(|failure| reason(&failure.code, failure.message))?,
        };
        settings.msg_tunnels = vec![AgentMsgTunnelSettings {
            platform: platform.clone(),
            bot_token,
            bot_account_id: Some(bot_account_id),
        }];
        kv.exec_tx(
            HashMap::from([(key, KVAction::Update(to_json(&settings)?))]),
            None,
        )
        .await?;
        record_tunnel_state(&kv, &owner, &agent_id, true, buckyos_get_unix_timestamp()).await?;
        if let Err(error) = reload_msg_center().await {
            warn!("msg-center reload after binding {agent_id} tunnel failed: {error}");
        }
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "agent_id": agent_id,
                "platform": platform,
                "total_bindings": settings.msg_tunnels.len(),
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_agent_remove_msg_tunnel(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let agent_id = Self::param_agent_id(&req)?;
        let platform = Self::require_param_str(&req, "platform")?;
        require_own_agent_for_app(principal, &agent_id)?;
        let kv = ZoneKv::connect().await?;
        let (owner, _, _) = Self::locate_agent(&kv, principal, &agent_id, false).await?;
        let key = agent_settings_key(&owner, &agent_id);
        let mut settings = load_agent_settings(&kv, &owner, &agent_id)
            .await?
            .unwrap_or_default();
        let before = settings.msg_tunnels.len();
        settings
            .msg_tunnels
            .retain(|tunnel| tunnel.platform != platform);
        if settings.msg_tunnels.len() == before {
            return Err(reason(
                "tunnel_not_found",
                format!("Agent {agent_id} has no {platform} tunnel"),
            ));
        }
        kv.exec_tx(
            HashMap::from([(key, KVAction::Update(to_json(&settings)?))]),
            None,
        )
        .await?;
        record_tunnel_state(
            &kv,
            &owner,
            &agent_id,
            !settings.msg_tunnels.is_empty(),
            buckyos_get_unix_timestamp(),
        )
        .await?;
        if let Err(error) = reload_msg_center().await {
            warn!("msg-center reload after removing {agent_id} tunnel failed: {error}");
        }
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "agent_id": agent_id,
                "platform": platform,
                "remaining_bindings": settings.msg_tunnels.len(),
            })),
            req.seq,
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use buckyos_api::{
        AppAllocation, AppInstanceAllocation, DeploymentIdentity, ServiceEndpointConfig,
        ServiceProtocol, ServiceSpecConfig, ServiceState, APP_REGISTRY_SCHEMA_VERSION,
    };
    use ndn_lib::{ChunkId, ChunkType, OBJ_TYPE_PKG};
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    const OWNER: &str = "devtest";

    #[derive(Default)]
    pub(crate) struct MemoryKv {
        data: Mutex<HashMap<String, (String, u64)>>,
        revision: AtomicU64,
    }

    impl MemoryKv {
        fn put<T: Serialize>(&self, key: &str, value: &T) {
            let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
            self.data.lock().unwrap().insert(
                key.to_string(),
                (serde_json::to_string(value).unwrap(), revision),
            );
        }

        fn has(&self, key: &str) -> bool {
            self.data.lock().unwrap().contains_key(key)
        }

        fn read<T: DeserializeOwned>(&self, key: &str) -> T {
            serde_json::from_str(&self.data.lock().unwrap()[key].0).unwrap()
        }
    }

    #[async_trait]
    impl AgentKv for MemoryKv {
        async fn get(&self, key: &str) -> Result<Option<(String, u64)>, RPCErrors> {
            Ok(self.data.lock().unwrap().get(key).cloned())
        }

        async fn list(&self, key: &str) -> Result<Vec<String>, RPCErrors> {
            let prefix = format!("{key}/");
            let mut children = self
                .data
                .lock()
                .unwrap()
                .keys()
                .filter_map(|item| item.strip_prefix(&prefix))
                .map(|rest| rest.split('/').next().unwrap().to_string())
                .collect::<Vec<_>>();
            children.sort();
            children.dedup();
            Ok(children)
        }

        async fn exec_tx(
            &self,
            actions: HashMap<String, KVAction>,
            main_key: Option<(String, u64)>,
        ) -> Result<(), RPCErrors> {
            let mut data = self.data.lock().unwrap();
            if let Some((key, expected)) = main_key {
                if data.get(&key).map(|(_, revision)| *revision).unwrap_or(0) != expected {
                    return Err(RPCErrors::ReasonError("revision mismatch".to_string()));
                }
            }
            for (key, action) in &actions {
                if matches!(action, KVAction::Create(_)) && data.contains_key(key) {
                    return Err(RPCErrors::ReasonError(format!("{key} exists")));
                }
            }
            for (key, action) in actions {
                let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
                match action {
                    KVAction::Create(value) | KVAction::Update(value) => {
                        data.insert(key, (value, revision));
                    }
                    KVAction::Remove => {
                        data.remove(&key);
                    }
                    _ => unreachable!(),
                }
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeOps {
        kv: MemoryKv,
        submits: Mutex<VecDeque<Result<RuntimeSubmit, AgentFailure>>>,
        tasks: Mutex<HashMap<String, (TaskKind, VecDeque<TaskState>)>>,
        uninstalls: Mutex<VecDeque<Option<String>>>,
        telegram: Mutex<Option<Result<String, AgentFailure>>>,
        msg_center_error: Mutex<Option<String>>,
        /// `agent.create.cancel` arrives while the runtime install is being submitted.
        cancel_in_submit: Mutex<bool>,
        calls: Mutex<Vec<String>>,
        start_timeout: u64,
    }

    impl FakeOps {
        fn new() -> Self {
            Self {
                start_timeout: 300,
                ..Default::default()
            }
        }

        fn call(&self, call: impl Into<String>) {
            self.calls.lock().unwrap().push(call.into());
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }

        fn task(&self, task_id: &str, kind: TaskKind, states: Vec<TaskState>) {
            self.tasks
                .lock()
                .unwrap()
                .insert(task_id.to_string(), (kind, states.into()));
        }

        fn record(&self, agent_id: &AgentId) -> AgentInstallRecord {
            self.kv.read(&agent_install_record_key(OWNER, agent_id))
        }

        async fn drive(&self, agent_id: &AgentId) {
            for _ in 0..MAX_DRIVE_STEPS {
                if !drive_agent_step(self, OWNER, agent_id).await.unwrap() {
                    return;
                }
            }
            panic!("drive did not settle");
        }
    }

    #[async_trait]
    impl AgentDriverOps for FakeOps {
        fn kv(&self) -> &dyn AgentKv {
            &self.kv
        }

        async fn submit_runtime(
            &self,
            owner: &str,
            record: &AgentInstallRecord,
        ) -> Result<RuntimeSubmit, AgentFailure> {
            self.call("submit_runtime");
            if std::mem::take(&mut *self.cancel_in_submit.lock().unwrap()) {
                begin_agent_removal(&self.kv, owner, &record.agent_id, 2).await.unwrap();
            }
            self.submits
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected submit")
        }

        async fn task_state(
            &self,
            _owner: &str,
            task_id: &str,
        ) -> Result<(TaskKind, TaskState), RPCErrors> {
            let mut tasks = self.tasks.lock().unwrap();
            let (kind, states) = tasks.get_mut(task_id).expect("unknown task");
            let state = if states.len() > 1 {
                states.pop_front().unwrap()
            } else {
                states.front().cloned().unwrap()
            };
            Ok((*kind, state))
        }

        async fn resume_runtime(
            &self,
            _owner: &str,
            task_id: &str,
        ) -> Result<String, AgentFailure> {
            self.call(format!("resume_runtime {task_id}"));
            Ok(task_id.to_string())
        }

        async fn refresh_rbac(&self) -> Result<(), RPCErrors> {
            self.call("refresh_rbac");
            Ok(())
        }

        async fn verify_telegram_bot(&self, bot_token: &str) -> Result<String, AgentFailure> {
            self.call(format!("verify_telegram {bot_token}"));
            self.telegram
                .lock()
                .unwrap()
                .clone()
                .expect("unexpected verify")
        }

        async fn reload_msg_center(&self) -> Result<(), RPCErrors> {
            self.call("reload_msg_center");
            match self.msg_center_error.lock().unwrap().clone() {
                Some(error) => Err(RPCErrors::ReasonError(error)),
                None => Ok(()),
            }
        }

        async fn start_uninstall(
            &self,
            owner: &str,
            record: &AgentInstallRecord,
            after_failed_task: Option<&str>,
        ) -> Result<Option<String>, RPCErrors> {
            let spec_present = self.kv.has(&agent_spec_key(owner, &record.agent_id));
            self.call(format!(
                "start_uninstall spec_present={spec_present} after={}",
                after_failed_task.unwrap_or("-")
            ));
            Ok(self.uninstalls.lock().unwrap().pop_front().flatten())
        }

        fn now(&self) -> u64 {
            buckyos_get_unix_timestamp()
        }

        fn poll_interval(&self) -> Duration {
            Duration::from_millis(1)
        }

        fn start_timeout_secs(&self) -> u64 {
            self.start_timeout
        }
    }

    fn zone() -> DID {
        DID::from_str("did:web:test.buckyos.io").unwrap()
    }

    fn built(version: &str) -> BuiltFromTemplate {
        BuiltFromTemplate {
            app_did: DID::from_str("did:bns:jarvis.buckyos").unwrap(),
            app_doc_object_id: ObjId::new_by_raw(
                "appdoc".to_string(),
                vec![version.len() as u8; 32],
            ),
            version: version.to_string(),
        }
    }

    fn template_doc(meta_id: &ObjId, version: &str) -> AppDoc {
        serde_json::from_value(json!({
            "schema_version": 1,
            "doc_type": "app",
            "did": "did:bns:jarvis.buckyos",
            "name": "buckyos-jarvis",
            "version": version,
            "app_type": "agent",
            "author": "did:bns:buckyos",
            "owner": "did:bns:buckyos",
            "controller": "did:bns:buckyos",
            "create_time": 1791542214u64,
            "last_update_time": 1791542214u64,
            "exp": 1949222214u64,
            "categories": ["agent"],
            "permissions": [{
                "scope_path": "user/home",
                "required": false,
                "actions": ["read", "write"],
                "exp": null
            }],
            "pkg_list": {
                "agent": {
                    "pkg_id": format!("all.agent.jarvis.buckyos.bns.did#{version}"),
                    "pkg_objid": meta_id,
                    "required": true
                }
            },
            "show_name": "Jarvis",
            "selector_type": "single",
            "service_config_tips": {
                "service_endpoints": {
                    "www": {
                        "protocol": "http",
                        "inner_port": 4060,
                        "required": true,
                        "expose": {"route": {"type": "web"}, "scope": "", "allow_guest": false}
                    }
                }
            }
        }))
        .unwrap()
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "buckyos-agent-{label}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    async fn template_pikg(dir: &Path, version: &str) -> PathBuf {
        use flate2::{write::GzEncoder, Compression};
        let payload = dir.join(format!("agent-{version}.tar.gz"));
        let encoder = GzEncoder::new(
            std::fs::File::create(&payload).unwrap(),
            Compression::default(),
        );
        let mut archive = tar::Builder::new(encoder);
        let body = format!("role = \"jarvis {version}\"\n");
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, "agent.toml", body.as_bytes())
            .unwrap();
        archive.into_inner().unwrap().finish().unwrap();
        let bytes = std::fs::read(&payload).unwrap();
        let content = ChunkId::from_mix_hash_result(
            bytes.len() as u64,
            &Sha256::digest(&bytes),
            ChunkType::Mix256,
        );
        let mut meta = package_lib::PackageMeta::new(
            "all.agent.jarvis.buckyos.bns.did",
            version,
            "did:bns:buckyos",
            &DID::from_str("did:bns:buckyos").unwrap(),
            None,
        );
        meta.size = bytes.len() as u64;
        meta.content = content.to_string();
        let meta = serde_json::to_value(meta).unwrap();
        let (meta_id, _) = build_named_object_by_json(OBJ_TYPE_PKG, &meta);
        let (builder, _) = PikgBuilder::new()
            .app_doc(&template_doc(&meta_id, version))
            .unwrap()
            .add_package_meta_value(meta)
            .unwrap();
        let path = dir.join(format!("jarvis-{version}.pikg"));
        builder
            .add_payload_file("agent", &payload)
            .unwrap()
            .write_to(&path)
            .await
            .unwrap();
        path
    }

    async fn reserve(ops: &FakeOps, name: &str, bot_token: Option<&str>) -> AgentId {
        try_reserve(ops, name, bot_token, false).await.unwrap()
    }

    /// `bounded`: the product runs one Agent, so the reservation takes the
    /// run slot too.
    async fn try_reserve(
        ops: &FakeOps,
        name: &str,
        bot_token: Option<&str>,
        bounded: bool,
    ) -> Result<AgentId, RPCErrors> {
        let agent_id = AgentId::from_agent_did(&agent_did_for(&zone(), name)).unwrap();
        let (private_key, public_key) = generate_ed25519_key_pair();
        let spec = new_agent_spec(
            &agent_id,
            OWNER,
            DID::from_str("did:web:devtest.test.buckyos.io").unwrap(),
            serde_json::from_value(public_key).unwrap(),
            AgentPermissionMode::ReadWrite,
        )
        .unwrap();
        let request = AgentCreateRequest::parse(&json!({
            "idempotency_key": format!("key-{name}"),
            "name": name,
            "template_id": "bundled:jarvis.buckyos.bns.did",
            "profile": {"display_name": "Xiao Bai"},
            "msg_tunnel": bot_token.map(|token| json!({"platform": "telegram", "bot_token": token})),
        }))
        .unwrap();
        let record = initial_record(
            spec,
            &request,
            &request.fingerprint(),
            request.template_id.clone(),
            AgentTemplateSource::Bundled,
            built("0.7.0"),
            buckyos_get_unix_timestamp(),
        );
        let mut actions = reservation_actions(
            OWNER,
            &record,
            &private_key,
            &request.settings(),
            &request.profile,
        )
        .unwrap();
        if bounded {
            take_agent_slot(&mut actions, OWNER, &agent_id, record.created_at).unwrap();
        }
        ops.kv.exec_tx(actions, None).await?;
        Ok(agent_id)
    }

    fn runtime_spec(agent_id: &AgentId, base_on: &ObjId, version: &str) -> AppServiceSpec {
        let app_instance_id =
            AppInstanceId::new(AppId::parse(agent_id.as_str()).unwrap(), OWNER).unwrap();
        let mut app_doc = template_doc(&ObjId::new_by_raw("pkg".to_string(), vec![1; 32]), version);
        app_doc.base_on = Some(base_on.clone());
        let mut spec_config = ServiceSpecConfig::default();
        spec_config.service_config.insert(
            AGENT_SERVICE_NAME.to_string(),
            ServiceEndpointConfig {
                protocol: ServiceProtocol::Http,
                inner_port: 4060,
            },
        );
        AppServiceSpec {
            app_instance_id: app_instance_id.clone(),
            app_did: agent_id.agent_did(),
            deployment: DeploymentIdentity {
                app_instance_id,
                task_id: "t-runtime".to_string(),
                app_doc_object_id: ObjId::new_by_raw("appdoc".to_string(), vec![9; 32]),
                spec_generation: 1,
                pikg_digest: None,
            },
            app_doc,
            app_name: agent_short_name(agent_id),
            app_host_name: agent_short_name(agent_id),
            app_index: 7,
            owner_user_id: OWNER.to_string(),
            permission: Vec::new(),
            selected_components: Vec::new(),
            packages: Vec::new(),
            enable: true,
            expected_instance_count: 1,
            state: ServiceState::Running,
            spec_config,
            model: None,
        }
    }

    fn install_runtime(ops: &FakeOps, agent_id: &AgentId) {
        let app_id = AppId::parse(agent_id.as_str()).unwrap();
        ops.kv.put(
            &user_app_spec_key(OWNER, &app_id),
            &runtime_spec(agent_id, &built("0.7.0").app_doc_object_id, "0.7.0"),
        );
    }

    fn report_loaded(ops: &FakeOps, agent_id: &AgentId) {
        let spec: AgentSpec = ops.kv.read(&agent_spec_key(OWNER, agent_id));
        ops.kv.put(
            &agent_info_key(OWNER, agent_id),
            &AgentRuntimeInfo {
                agent_doc_object_id: spec.agent_doc_object_id,
                generation: spec.generation,
                loaded_at: 1,
                template_version: Some("0.7.0".to_string()),
            },
        );
    }

    #[test]
    fn agent_and_constructed_app_share_one_identifier() {
        let did = agent_did_for(&zone(), "xiaobai");
        let agent_id = AgentId::from_agent_did(&did).unwrap();
        let app_id = AppId::from_app_did(&did).unwrap();
        assert_eq!(agent_id.as_str(), app_id.as_str());
        assert_eq!(agent_id.as_str(), "xiaobai.test.buckyos.io");
        assert_eq!(did.upper_did(), Some(zone()));
        let bns = agent_did_for(&DID::from_str("did:bns:alice").unwrap(), "xiaobai");
        assert_eq!(
            AgentId::from_agent_did(&bns).unwrap().as_str(),
            AppId::from_app_did(&bns).unwrap().as_str()
        );
    }

    #[tokio::test]
    async fn name_check_covers_users_agents_hosts_and_suggests_alternatives() {
        let kv = MemoryKv::default();
        kv.put("users/devtest/settings", &json!({}));
        kv.put("users/alice/settings", &json!({}));
        kv.put(
            "users/alice/agents/jarvis.test.buckyos.io/install_record",
            &json!({}),
        );
        kv.put(
            &format!("{AGENT_NAME_RESERVATIONS_KEY}/pending.test.buckyos.io"),
            &json!({"owner_user_id": "bob"}),
        );
        let notes = AppId::parse("notes.publisher.bns.did").unwrap();
        let old_agent = AppId::parse("xiaobai.test.buckyos.io").unwrap();
        let registry = AppRegistry {
            schema_version: APP_REGISTRY_SCHEMA_VERSION,
            next_app_index: 3,
            apps: BTreeMap::from([
                (
                    notes.clone(),
                    AppAllocation {
                        app_did: notes.app_did(),
                        app_name: "notes".to_string(),
                        allocated_at: 1,
                    },
                ),
                (
                    old_agent.clone(),
                    AppAllocation {
                        app_did: old_agent.app_did(),
                        app_name: "xiaobai".to_string(),
                        allocated_at: 1,
                    },
                ),
            ]),
            instances: BTreeMap::from([(
                AppInstanceId::new(notes.clone(), "alice").unwrap(),
                AppInstanceAllocation {
                    app_id: notes.clone(),
                    owner_user_id: "alice".to_string(),
                    app_host_name: "notes-alice".to_string(),
                    app_index: 1,
                    allocated_at: 1,
                },
            )]),
            updated_at: 1,
        };
        kv.put(APP_REGISTRY_KEY, &registry);
        kv.put(
            buckyos_api::ZONE_GATEWAY_SETTINGS_KEY,
            &json!({"schema": buckyos_api::ZONE_GATEWAY_SETTINGS_SCHEMA, "shortcuts": {"files": {"type": "system", "service_id": "files"}}}),
        );
        let index = AgentNameIndex::load(&kv, &zone()).await.unwrap();
        let reason_of = |name: &str| index.check(name).err().map(|conflict| conflict.reason);
        assert_eq!(reason_of("Bad_Name"), Some("invalid"));
        assert_eq!(reason_of("-edge"), Some("invalid"));
        assert_eq!(reason_of(&"a".repeat(64)), Some("invalid"));
        assert_eq!(reason_of("homestation"), Some("reserved"));
        assert_eq!(reason_of("alice"), Some("user_exists"));
        assert_eq!(reason_of("jarvis"), Some("agent_exists"));
        assert_eq!(reason_of("pending"), Some("agent_exists"));
        assert_eq!(reason_of("notes"), Some("host_taken"));
        assert_eq!(reason_of("notes-alice"), Some("host_taken"));
        assert_eq!(reason_of("files"), Some("host_taken"));
        assert_eq!(
            index.check("xiaobai").unwrap().as_str(),
            "xiaobai.test.buckyos.io"
        );
        assert_eq!(
            index.suggest("devtest", "jarvis").as_deref(),
            Some("devtest-jarvis")
        );
        assert_eq!(
            index.suggest("dev_test", "alice").as_deref(),
            Some("dev-test-alice")
        );
        kv.put(
            buckyos_api::ZONE_GATEWAY_SETTINGS_KEY,
            &json!({"shortcuts": {"files": {"type": "system", "service_id": "files"}}}),
        );
        assert!(AgentNameIndex::load(&kv, &zone()).await.is_err());
        kv.put(
            buckyos_api::ZONE_GATEWAY_SETTINGS_KEY,
            &json!({"schema": buckyos_api::ZONE_GATEWAY_SETTINGS_SCHEMA, "shortcuts": {"files": {"type": "system", "service_id": "files"}}}),
        );

        kv.put(
            "users/bob/agents/devtest-jarvis.test.buckyos.io/install_record",
            &json!({}),
        );
        let index = AgentNameIndex::load(&kv, &zone()).await.unwrap();
        assert_eq!(
            index.suggest("devtest", "jarvis").as_deref(),
            Some("devtest-jarvis-2")
        );
    }

    #[test]
    fn create_request_is_normalized_and_fingerprinted() {
        let params = json!({
            "idempotency_key": "k1",
            "name": "xiaobai",
            "profile": {"display_name": " 小白 ", "bio": ""},
            "allow_group": true,
            "template_id": "bundled:jarvis.buckyos.bns.did",
            "desktop_entry": "jarvis_guide",
            "msg_tunnel": {"platform": "telegram", "bot_token": "123:abc_DEF-9"},
        });
        let request = AgentCreateRequest::parse(&params).unwrap();
        assert_eq!(request.profile.display_name.as_deref(), Some("小白"));
        assert_eq!(request.profile.bio, None);
        assert!(request.template_auto_update);
        assert!(!request.allow_other_users);
        assert_eq!(request.permission_mode, AgentPermissionMode::ReadWrite);
        let settings = request.settings();
        assert!(settings.allow_group);
        assert!(settings.homestation && settings.auto_share_results);
        assert_eq!(settings.desktop_entry.as_deref(), Some("jarvis_guide"));
        assert_eq!(settings.msg_tunnels[0].bot_token, "123:abc_DEF-9");
        assert_eq!(settings.msg_tunnels[0].bot_account_id, None);
        assert_eq!(
            request.fingerprint(),
            AgentCreateRequest::parse(&params).unwrap().fingerprint()
        );
        let mut changed = params.clone();
        changed["allow_group"] = json!(false);
        assert_ne!(
            request.fingerprint(),
            AgentCreateRequest::parse(&changed).unwrap().fingerprint()
        );
        let mut no_share = params.clone();
        no_share["auto_share_results"] = json!(false);
        let no_share = AgentCreateRequest::parse(&no_share).unwrap();
        assert!(!no_share.settings().auto_share_results);
        assert_ne!(request.fingerprint(), no_share.fingerprint());
        let mut bad_token = params.clone();
        bad_token["msg_tunnel"]["bot_token"] = json!("not a token");
        assert!(AgentCreateRequest::parse(&bad_token).is_err());
        let mut missing = params;
        missing.as_object_mut().unwrap().remove("idempotency_key");
        assert!(AgentCreateRequest::parse(&missing).is_err());
        assert_eq!(telegram_account(" 42 ").unwrap(), "42");
        let error = telegram_account(" user:42 ").unwrap_err().to_string();
        assert!(
            error.contains(buckyos_api::completed_install::PRE_RELEASE_DATA_HINT),
            "{error}"
        );
    }

    #[test]
    fn create_permission_mode_is_validated_and_fingerprinted() {
        let mut params = json!({
            "idempotency_key": "permissions",
            "name": "reader",
            "template_id": "bundled:jarvis.buckyos.bns.did",
        });
        let default_request = AgentCreateRequest::parse(&params).unwrap();
        params["permission_mode"] = json!("read_write");
        assert_eq!(
            default_request.fingerprint(),
            AgentCreateRequest::parse(&params).unwrap().fingerprint()
        );
        params["permission_mode"] = json!("read_only");
        let request = AgentCreateRequest::parse(&params).unwrap();
        assert_eq!(request.permission_mode, AgentPermissionMode::ReadOnly);
        assert_ne!(default_request.fingerprint(), request.fingerprint());
        let (_, public_key) = generate_ed25519_key_pair();
        let spec = new_agent_spec(
            &AgentId::parse("reader.test.buckyos.io").unwrap(),
            OWNER,
            DID::from_str("did:web:devtest.test.buckyos.io").unwrap(),
            serde_json::from_value(public_key).unwrap(),
            request.permission_mode,
        )
        .unwrap();
        let record = initial_record(
            spec,
            &request,
            &request.fingerprint(),
            request.template_id.clone(),
            AgentTemplateSource::Bundled,
            built("0.7.0"),
            1,
        );
        assert_eq!(
            record.pending_spec.unwrap().permission_mode,
            AgentPermissionMode::ReadOnly
        );
        for invalid in [json!("admin"), json!(true), json!(null), json!(1)] {
            params["permission_mode"] = invalid;
            assert!(AgentCreateRequest::parse(&params).is_err());
        }
    }

    #[test]
    fn a_new_agent_may_join_groups_unless_told_otherwise() {
        let request = AgentCreateRequest::parse(&json!({
            "idempotency_key": "groups",
            "name": "xiaobai",
            "template_id": "bundled:jarvis.buckyos.bns.did",
        }))
        .unwrap();
        assert!(request.allow_group && request.settings().allow_group);
    }

    #[tokio::test]
    async fn aiws_directory_only_exposes_the_assigned_enabled_node_to_the_authorized_agent() {
        use crate::agent_runtimes::{directory_view, runtime_directory_with_aiws};
        use buckyos_api::{owner_agent_profile_id, AgentRuntimeSettings, AgentRuntimeTarget, ZONE_OWNER_USER_ID_KEY};
        use name_lib::{DeviceDocument, DeviceInfo};

        let kv = MemoryKv::default();
        kv.put(ZONE_OWNER_USER_ID_KEY, &OWNER);
        let agent = AgentId::parse("jarvis.test.buckyos.io").unwrap();
        let (_, key) = generate_ed25519_key_pair();
        let mut spec = new_agent_spec(
            &agent,
            OWNER,
            DID::from_str("did:web:devtest.test.buckyos.io").unwrap(),
            serde_json::from_value(key).unwrap(),
            AgentPermissionMode::ReadWrite,
        ).unwrap();
        kv.put(&agent_spec_key(OWNER, &agent), &spec);
        let app = runtime_spec(&agent, &built("0.7.0").app_doc_object_id, "0.7.0");
        kv.put(&user_app_spec_key(OWNER, app.app_id()), &app);
        let device = DeviceInfo::from_device_doc(&DeviceDocument::new(
            "ood1",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
        ));
        kv.put("devices/ood1/info", &device);
        let mut node = json!({"executor": {"enabled": true, "owner_agents": {
            "enabled": true, "computer": "none", "ops": ["aiws_job"], "workdir_roots": ["/home/dev"],
            "env": {"AIWS_WORKSPACES": "ws_1, ws_2", "AIWS_REPOS": "team/project", "PRIVATE": "hidden"}
        }}});
        kv.put("nodes/ood1/settings", &node);
        let mut settings = AgentSettings::default();
        settings.runtimes.insert("my-ood".into(), AgentRuntimeSettings {
            enabled: true,
            target: AgentRuntimeTarget::Node { node_id: "ood1".into(), node_did: device.device_doc.id.to_string() },
        });
        async fn runtime(kv: &MemoryKv, agent: &AgentId, settings: &AgentSettings, ws: Option<&str>) -> Value {
            let offers = runtime_directory_with_aiws(kv, OWNER, ws.map(|ws| (agent, settings, ws)), false).await.unwrap();
            directory_view(&offers, Some(settings), true, &[])["runtimes"][0].clone()
        }
        let old = runtime(&kv, &agent, &settings, None).await;
        assert!(old.get("aiws_profiles").is_none());
        let view = runtime(&kv, &agent, &settings, Some("ws_2")).await;
        assert_eq!(view["runtime_id"], "my-ood");
        assert_eq!(view["aiws_profiles"], json!([{
            "profile_id": owner_agent_profile_id(&agent.agent_did().to_string()),
            "isolated": false, "repos": ["team/project"], "workdir_roots": ["/home/dev"]
        }]));
        assert_eq!(runtime(&kv, &agent, &settings, Some("ws_20")).await["aiws_profiles"], json!([]));
        let mut disabled = settings.clone();
        disabled.runtimes.get_mut("my-ood").unwrap().enabled = false;
        let mut replaced = settings.clone();
        replaced.runtimes.get_mut("my-ood").unwrap().target = AgentRuntimeTarget::Node {
            node_id: "ood1".into(), node_did: "did:web:replaced".into(),
        };
        for invalid in [AgentSettings::default(), disabled, replaced] {
            assert!(runtime(&kv, &agent, &invalid, Some("ws_2")).await.get("aiws_profiles").is_none());
        }
        spec.permission_mode = AgentPermissionMode::ReadOnly;
        kv.put(&agent_spec_key(OWNER, &agent), &spec);
        assert_eq!(runtime(&kv, &agent, &settings, Some("ws_2")).await["aiws_profiles"], json!([]));
        node["executor"]["enabled"] = json!(false);
        kv.put("nodes/ood1/settings", &node);
        assert!(runtime(&kv, &agent, &settings, Some("ws_2")).await.get("aiws_profiles").is_none());
        kv.put("nodes/ood1/settings", &json!({}));
        let withdrawn = runtime(&kv, &agent, &settings, Some("ws_2")).await;
        assert_eq!(withdrawn["withdrawn"], true);
        assert!(withdrawn.get("aiws_profiles").is_none());
    }

    #[tokio::test]
    async fn create_runtime_selection_respects_owner_and_node_policy() {
        use buckyos_api::{
            AgentRuntimeTarget, ComputerAccess, ExecutorSettings, NodeSettings, OwnerAgentsPolicy,
            ZONE_OWNER_USER_ID_KEY,
        };
        use name_lib::{DeviceDocument, DeviceInfo};

        let kv = MemoryKv::default();
        kv.put(ZONE_OWNER_USER_ID_KEY, &OWNER);
        // The owner's desktop (on Linux the container is the default, below).
        let mut device = DeviceInfo::from_device_doc(&DeviceDocument::new(
            "ood1",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
        ));
        device.os = "windows".into();
        kv.put("devices/ood1/info", &device);
        let mut node = NodeSettings {
            executor: Some(ExecutorSettings {
                enabled: true,
                owner_agents: Some(OwnerAgentsPolicy {
                    enabled: true,
                    workdir_roots: vec!["/home/devtest/workspace".into()],
                    env: BTreeMap::new(),
                    ops: Vec::new(),
                    computer: ComputerAccess::Observe,
                    run_as: Some(buckyos_api::ExecutorRunAs {
                        uid: 1000,
                        gid: 1000,
                    }),
                }),
                ..Default::default()
            }),
        };
        let mut params = json!({
            "idempotency_key": "runtime-choice",
            "name": "runtime-agent",
            "template_id": "bundled:jarvis.buckyos.bns.did",
        });
        let default_request = AgentCreateRequest::parse(&params).unwrap();
        let settings = default_request
            .settings_with_runtimes(&kv, OWNER)
            .await
            .unwrap();
        assert!(!settings.runtime_enabled("host"));

        kv.put("nodes/ood1/settings", &node);
        let settings = default_request
            .settings_with_runtimes(&kv, OWNER)
            .await
            .unwrap();
        assert!(settings.runtime_enabled("host"));
        assert_eq!(settings.effective_default_runtime(), "host");
        assert_eq!(
            settings.runtimes["host"].target,
            AgentRuntimeTarget::Node {
                node_id: "ood1".into(),
                node_did: device.device_doc.id.to_string(),
            }
        );
        let settings = default_request
            .settings_with_runtimes(&kv, "other-user")
            .await
            .unwrap();
        assert!(!settings.runtime_enabled("host"));

        params["default_runtime_id"] = Value::Null;
        let container_default = AgentCreateRequest::parse(&params).unwrap();
        assert_ne!(
            default_request.fingerprint(),
            container_default.fingerprint()
        );
        assert_eq!(
            container_default
                .settings_with_runtimes(&kv, OWNER)
                .await
                .unwrap()
                .effective_default_runtime(),
            "container",
        );
        params["runtimes"] = json!({"host": null});
        params["default_runtime_id"] = json!("container");
        let disabled = AgentCreateRequest::parse(&params).unwrap();
        assert_ne!(container_default.fingerprint(), disabled.fingerprint());
        let settings = disabled.settings_with_runtimes(&kv, OWNER).await.unwrap();
        assert!(!settings.runtime_enabled("host"));
        assert_eq!(settings.effective_default_runtime(), "container");
        kv.put("nodes/ood1/settings", &NodeSettings::default());
        assert!(!disabled
            .settings_with_runtimes(&kv, OWNER)
            .await
            .unwrap()
            .runtime_enabled("host"));
        kv.put("nodes/ood1/settings", &node);

        params["runtimes"] = json!({"host": {"enabled": true}});
        params["default_runtime_id"] = json!("host");
        let enabled = AgentCreateRequest::parse(&params).unwrap();
        assert_ne!(disabled.fingerprint(), enabled.fingerprint());
        let settings = enabled.settings_with_runtimes(&kv, OWNER).await.unwrap();
        assert!(settings.runtime_enabled("host"));
        assert!(enabled
            .settings_with_runtimes(&kv, "other-user")
            .await
            .is_err());

        // What a runtime allows is the runtime's, never set per Agent.
        for invalid in [
            json!(false),
            json!({"enabled": "false"}),
            json!({"enabled": true, "computer": "observe"}),
            json!({"enabled": true, "baseline": "extended"}),
            json!({"enabled": true, "grant": {}}),
        ] {
            params["runtimes"]["host"] = invalid;
            assert!(AgentCreateRequest::parse(&params)
                .unwrap()
                .settings_with_runtimes(&kv, OWNER)
                .await
                .is_err());
        }

        node.executor.as_mut().unwrap().enabled = false;
        kv.put("nodes/ood1/settings", &node);
        let directory = crate::agent_runtimes::runtime_directory(&kv, OWNER)
            .await
            .unwrap();
        assert!(directory[0].closed);
        assert!(!default_request
            .settings_with_runtimes(&kv, OWNER)
            .await
            .unwrap()
            .runtime_enabled("host"));
        assert!(enabled.settings_with_runtimes(&kv, OWNER).await.is_err());

        node.executor.as_mut().unwrap().enabled = true;
        node.executor
            .as_mut()
            .unwrap()
            .owner_agents
            .as_mut()
            .unwrap()
            .enabled = false;
        kv.put("nodes/ood1/settings", &node);
        assert!(!default_request
            .settings_with_runtimes(&kv, OWNER)
            .await
            .unwrap()
            .runtime_enabled("host"));
        assert!(enabled.settings_with_runtimes(&kv, OWNER).await.is_err());
    }

    /// A device joined by daemon URL is in the directory of the user who
    /// issued it (no zone owner needed), is assigned like a node, and is on
    /// for one Agent at a time; revoking it takes it away from its Agents.
    #[tokio::test]
    async fn a_device_is_assigned_from_the_directory_and_used_by_one_agent_at_a_time() {
        use buckyos_api::{AgentRuntimeTarget, ExecutorOp};
        const DEVICE: &str = "5f0c2b9e-7a1d-4c53-9d0e-0b6a3c1f2e44";
        let kv = MemoryKv::default();
        let device = |enabled: bool, expires_at_ms: Option<u64>| {
            json!({
                "device": {
                    "executor_id": DEVICE, "name": "friend-pc", "owner_user_id": "alice", "enabled": enabled,
                    "expires_at_ms": expires_at_ms, "generation": 1, "created_at_ms": 1,
                    "limits": buckyos_api::ExecutorLimits::default(),
                    "profiles": {"main": {
                        "workdir_roots": ["/home/friend"],
                        "ops": [ExecutorOp::OpenStream, ExecutorOp::Describe, ExecutorOp::Read, ExecutorOp::Stat, ExecutorOp::ComputerObserve],
                    }},
                },
                "credential_sha256": "sha",
            })
        };
        kv.put(&format!("services/control_panel/agent_executors/{DEVICE}"), &device(true, None));
        let id = crate::agent_runtimes::device_runtime_id(DEVICE);
        let offers = crate::agent_runtimes::runtime_directory(&kv, "alice").await.unwrap();
        assert_eq!(offers.len(), 1, "a user who is not the zone owner has devices only");
        let offer = &offers[0];
        assert_eq!((offer.runtime_id.as_str(), offer.read_only, offer.closed), (id.as_str(), true, false));
        assert_eq!(offer.computer, buckyos_api::ComputerAccess::Observe);
        assert!(crate::agent_runtimes::runtime_directory(&kv, "bob").await.unwrap().is_empty(), "another user's device");

        let jarvis = AgentId::parse("jarvis.test.buckyos.io").unwrap();
        let helper = AgentId::parse("helper.test.buckyos.io").unwrap();
        let assign = |enabled: bool| json!({ id.clone(): { "enabled": enabled } });
        let mut first = AgentSettings::default();
        assert!(crate::agent_runtimes::apply_update(&kv, "alice", Some(&jarvis), &mut first, Some(&assign(true)), Some(&json!(id))).await.unwrap());
        assert_eq!(first.runtimes[&id].target, AgentRuntimeTarget::Executor { executor_id: DEVICE.into(), profile_id: None });
        kv.put(&agent_settings_key("alice", &jarvis), &first);

        // The other Agent may be assigned the device, but not switch it on.
        let mut second = AgentSettings::default();
        let refused = crate::agent_runtimes::apply_update(&kv, "alice", Some(&helper), &mut second, Some(&assign(true)), None).await.unwrap_err();
        assert!(refused.to_string().contains("runtime_in_use") && refused.to_string().contains("jarvis.test.buckyos.io"), "{refused}");
        let mut second = AgentSettings::default();
        assert!(crate::agent_runtimes::apply_update(&kv, "alice", Some(&helper), &mut second, Some(&assign(false)), None).await.unwrap());
        kv.put(&agent_settings_key("alice", &helper), &second);
        assert!(!crate::agent_runtimes::apply_update(&kv, "alice", Some(&jarvis), &mut first.clone(), Some(&assign(true)), None).await.unwrap(), "already on for itself");

        // Switched off for the first, the default stays configured; then the second takes it.
        assert!(crate::agent_runtimes::apply_update(&kv, "alice", Some(&jarvis), &mut first, Some(&assign(false)), None).await.unwrap());
        assert_eq!((first.default_runtime_id.as_deref(), first.effective_default_runtime()), (Some(id.as_str()), "container"));
        kv.put(&agent_settings_key("alice", &jarvis), &first);
        assert!(crate::agent_runtimes::apply_update(&kv, "alice", Some(&helper), &mut second, Some(&assign(true)), None).await.unwrap());
        kv.put(&agent_settings_key("alice", &helper), &second);
        let catalog = crate::agent_runtimes::catalog_view(&offers, &crate::agent_runtimes::assignments(&kv, "alice").await.unwrap(), &|_| false, true);
        assert_eq!(
            catalog["runtimes"][0]["assigned_to"],
            json!([
                {"agent_id": "helper.test.buckyos.io", "runtime_id": id, "enabled": true, "default": false},
                {"agent_id": "jarvis.test.buckyos.io", "runtime_id": id, "enabled": false, "default": true},
            ])
        );

        // An expired device cannot be switched on; one taken back is taken away from its Agents.
        kv.put(&format!("services/control_panel/agent_executors/{DEVICE}"), &device(true, Some(1)));
        let mut third = first.clone();
        let closed = crate::agent_runtimes::apply_update(&kv, "alice", Some(&jarvis), &mut third, Some(&assign(true)), None).await.unwrap_err();
        assert!(closed.to_string().contains("runtime_not_offered"), "{closed}");
        let unassigned = crate::agent_runtimes::unassign_device(&kv, "alice", DEVICE).await.unwrap();
        assert_eq!(unassigned.len(), 2);
        let after: AgentSettings = kv.read(&agent_settings_key("alice", &jarvis));
        assert!(after.runtimes.is_empty() && after.default_runtime_id.is_none() && after.validate_runtimes().is_ok());
    }

    /// On a Linux node the owner's new Agent stays in its container (its
    /// Agent Service would otherwise run as the node's service user); the
    /// owner may still choose the host explicitly. Without any container
    /// node the host is the only place and a container default is refused.
    #[tokio::test]
    async fn linux_hosts_default_to_the_container_and_the_owner_chooses() {
        use buckyos_api::{ComputerAccess, ExecutorSettings, NodeSettings, OwnerAgentsPolicy, ZONE_OWNER_USER_ID_KEY};
        use name_lib::{DeviceDocument, DeviceInfo};
        let kv = MemoryKv::default();
        kv.put(ZONE_OWNER_USER_ID_KEY, &OWNER);
        let mut device = DeviceInfo::from_device_doc(&DeviceDocument::new(
            "ood1",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
        ));
        device.os = "linux".into();
        kv.put("devices/ood1/info", &device);
        kv.put("nodes/ood1/settings", &NodeSettings {
            executor: Some(ExecutorSettings {
                enabled: true,
                owner_agents: Some(OwnerAgentsPolicy {
                    enabled: true,
                    workdir_roots: vec!["/opt/buckyos/data/home/devtest/host-runtime".into()],
                    env: BTreeMap::new(),
                    ops: Vec::new(),
                    computer: ComputerAccess::None,
                    run_as: None,
                }),
                ..Default::default()
            }),
        });
        let params = json!({"idempotency_key": "linux", "name": "linux-agent", "template_id": "bundled:jarvis.buckyos.bns.did"});
        let default_request = AgentCreateRequest::parse(&params).unwrap();
        let settings = default_request.settings_with_runtimes(&kv, OWNER).await.unwrap();
        assert_eq!(settings.effective_default_runtime(), "container");
        assert!(!settings.runtime_enabled("host"));
        let offers = crate::agent_runtimes::runtime_directory(&kv, OWNER).await.unwrap();
        let view = crate::agent_runtimes::directory_view(&offers, Some(&settings), true, &[]);
        assert_eq!((view["container_available"].as_bool(), view["host_by_default"].as_bool()), (Some(true), Some(false)));
        assert_eq!(view["runtimes"][0]["os"], "linux");
        assert_eq!(view["agent_service"]["mode"], "container");

        let mut explicit = params.clone();
        explicit["runtimes"] = json!({"host": {"enabled": true}});
        explicit["default_runtime_id"] = json!("host");
        let host = AgentCreateRequest::parse(&explicit).unwrap().settings_with_runtimes(&kv, OWNER).await.unwrap();
        assert_eq!(host.effective_default_runtime(), "host", "the owner may choose the host");
        let view = crate::agent_runtimes::directory_view(&offers, Some(&host), true, &[]);
        assert_eq!(view["agent_service"]["mode"], "container", "with containers the private runtime stays the container");
        let view = crate::agent_runtimes::directory_view(&offers, Some(&host), false, &[]);
        assert_eq!(view["agent_service"], json!({"mode": "native", "node_id": "ood1"}));

        // No node runs containers: the host is the default, a container
        // default is refused.
        device.device_doc.support_container = false;
        kv.put("devices/ood1/info", &device);
        let settings = default_request.settings_with_runtimes(&kv, OWNER).await.unwrap();
        assert_eq!(settings.effective_default_runtime(), "host");
        let mut container = params.clone();
        container["runtimes"] = json!({"host": null});
        container["default_runtime_id"] = json!("container");
        let refused = AgentCreateRequest::parse(&container).unwrap().settings_with_runtimes(&kv, OWNER).await.unwrap_err();
        assert!(refused.to_string().contains("container_unavailable"), "{refused}");
    }

    #[tokio::test]
    async fn constructed_runtime_pikg_rebases_identity_and_packages() {
        let dir = temp_dir("construct");
        let template_path = template_pikg(&dir, "0.7.0").await;
        let template = PikgReader::open(&template_path, None).await.unwrap();
        let agent_id = AgentId::parse("xiaobai.test.buckyos.io").unwrap();
        let built = build_agent_runtime_pikg(
            &template,
            &agent_id,
            "小白",
            AgentPermissionMode::ReadWrite,
            &dir.join("a"),
        )
        .await
        .unwrap();
        let doc = &built.app_doc;
        assert_eq!(doc.app_did().to_string(), "did:web:xiaobai.test.buckyos.io");
        assert_eq!(doc.owner, zone());
        assert_eq!(doc.name, "xiaobai");
        assert_eq!(doc.show_name, "小白");
        assert_eq!(doc.version, "0.7.0");
        assert_eq!(doc.get_app_type(), AppType::Agent);
        let home = doc
            .permissions
            .iter()
            .find(|p| p.scope_path == APP_PERMISSION_USER_HOME)
            .unwrap();
        assert!(home.required);
        assert_eq!(home.actions, ["read", "write"]);
        let params = crate::app_install_planner::default_install_params(
            doc,
            buckyos_api::InstallPolicy::SystemInternal,
        );
        assert!(params.permissions.contains(home));
        assert_eq!(
            doc.base_on.as_ref(),
            Some(&template.inspection().app_doc_object_id)
        );
        let agent = doc.pkg_list.agent.as_ref().unwrap();
        assert_eq!(agent.pkg_id, "all.agent.xiaobai.test.buckyos.io#0.7.0");
        doc.validate().unwrap();

        let reader = PikgReader::open(&built.path, None).await.unwrap();
        reader.verify_all_contents().await.unwrap();
        let inspection = reader.inspection();
        assert_eq!(inspection.app_doc_object_id, built.app_doc_object_id);
        let meta = &inspection.package_meta.package_objects
            [&agent.pkg_objid.as_ref().unwrap().to_string()];
        assert_eq!(meta["name"], "all.agent.xiaobai.test.buckyos.io");
        assert_eq!(meta["version"], "0.7.0");
        let template_meta = template
            .inspection()
            .package_meta
            .package_objects
            .values()
            .next()
            .unwrap();
        assert_eq!(meta["content"], template_meta["content"]);
        assert_eq!(
            inspection
                .package_meta
                .content_index
                .keys()
                .collect::<Vec<_>>(),
            template
                .inspection()
                .package_meta
                .content_index
                .keys()
                .collect::<Vec<_>>()
        );

        let again = build_agent_runtime_pikg(
            &template,
            &agent_id,
            "小白",
            AgentPermissionMode::ReadWrite,
            &dir.join("b"),
        )
        .await
        .unwrap();
        let again = PikgReader::open(&again.path, None).await.unwrap();
        assert_eq!(again.pikg_digest(), reader.pikg_digest());
        let other = build_agent_runtime_pikg(
            &template,
            &AgentId::parse("helper.test.buckyos.io").unwrap(),
            "Helper",
            AgentPermissionMode::ReadOnly,
            &dir.join("c"),
        )
        .await
        .unwrap();
        assert_ne!(other.app_doc_object_id, built.app_doc_object_id);
        let home = other
            .app_doc
            .permissions
            .iter()
            .find(|p| p.scope_path == APP_PERMISSION_USER_HOME)
            .unwrap();
        assert_eq!(home.actions, ["read"]);
        assert!(home.required);
        assert_eq!(
            other
                .app_doc
                .permissions
                .iter()
                .filter(|p| p.scope_path == APP_PERMISSION_USER_HOME)
                .count(),
            1
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn runtime_staging_recovers_from_a_refused_bucket_connection() {
        use crate::app_staging::{tests::test_named_store, PikgStagingStore};
        use crate::buckets::{list_all, tests::MemoryBucket, zone_bucket};
        use buckyos_api::{BucketClient, CONTROL_PANEL_PIKG_STAGING_BUCKET};

        let root = temp_dir("runtime-staging");
        let path = template_pikg(&root, "0.7.0").await;
        let template = PikgReader::open(&path, None).await.unwrap();
        let built = build_agent_runtime_pikg(
            &template,
            &AgentId::parse("xiaobai.test.buckyos.io").unwrap(),
            "小白",
            AgentPermissionMode::ReadWrite,
            &root.join("runtime"),
        )
        .await
        .unwrap();
        let index = Arc::new(MemoryBucket::new(CONTROL_PANEL_PIKG_STAGING_BUCKET));
        let staging = PikgStagingStore::with_parts(
            root.join("incoming"),
            index.clone(),
            test_named_store(&root).await,
        );
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let url = format!("http://{}/kapi/nfs-server", socket.local_addr().unwrap());
        let client = BucketClient::new(::kRPC::kRPC::new(&url, None));
        let bucket = zone_bucket(CONTROL_PANEL_PIKG_STAGING_BUCKET).unwrap();
        let refused = || list_all(&client, &bucket, "");
        let zone = zone();
        let stage = || staging.stage_preinstall_file(&built.path, OWNER, INTERNAL_APP_ID, &zone);

        index.fail_next_list(refused().await.unwrap_err());
        let staged = stage().await.unwrap();
        assert_eq!(stage().await.unwrap().handle, staged.handle);
        assert_eq!(index.list("").await.unwrap().len(), 1);

        index.fail_next_list(RPCErrors::NoPermission("denied".into()));
        assert!(matches!(stage().await, Err(RPCErrors::NoPermission(_))));

        index.fail_next_list(refused().await.unwrap_err());
        let upload = staging
            .finalize_named_object(
                staged.content_obj_id.as_ref().unwrap(),
                Some(&staged.pikg_digest),
                staged.size,
                OWNER,
                "buckyos-tool",
                &zone,
                PikgStagingPurpose::Install,
                Default::default(),
            )
            .await;
        assert!(matches!(upload, Err(RPCErrors::HttpTransportError(e)) if e.is_connect()));

        for _ in 0..4 {
            index.fail_next_list(refused().await.unwrap_err());
        }
        assert!(matches!(stage().await, Err(RPCErrors::HttpTransportError(e)) if e.is_connect()));
        assert_eq!(index.list("").await.unwrap().len(), 1);
        assert_eq!(stage().await.unwrap().handle, staged.handle);

        let _listener = socket.listen(1).unwrap();
        let slow = BucketClient::new(::kRPC::kRPC::new_with_timeout(
            &url,
            None,
            Duration::from_millis(100),
        ));
        index.fail_next_list(list_all(&slow, &bucket, "").await.unwrap_err());
        assert!(matches!(stage().await, Err(RPCErrors::HttpTransportError(e)) if e.is_timeout()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn submitted_agent_templates_are_registered_satisfied_and_updated() {
        use ndn_toolkit::{cacl_file_object, CheckMode};
        let root = temp_dir("templates");
        let kv = MemoryKv::default();
        let source = root.join("src");
        std::fs::create_dir_all(&source).unwrap();
        let named = crate::app_staging::tests::test_named_store(&root).await;
        let bucket = Arc::new(crate::buckets::tests::MemoryBucket::new(
            CONTROL_PANEL_AGENT_TEMPLATES_BUCKET,
        ));
        let templates = InstalledTemplates {
            bucket: bucket.clone(),
            store: named.clone(),
        };
        let staged = |path: PathBuf| {
            let named = named.clone();
            async move {
                let (_, obj_id, _) = cacl_file_object(
                    Some(&named),
                    &path,
                    &ndn_lib::FileObject::default(),
                    true,
                    &CheckMode::ByFullHash,
                    ndn_lib::StoreMode::StoreInNamedMgr,
                    None,
                )
                .await
                .unwrap();
                obj_id
            }
        };
        let first_path = template_pikg(&source, "0.7.0").await;
        let first = PikgReader::open(&first_path, None).await.unwrap();
        let first_obj = staged(first_path).await;
        let store = |reader: &PikgReader, obj_id: ObjId| {
            let inspection = reader.inspection().clone();
            let digest = reader.pikg_digest().to_string();
            let kv = &kv;
            let templates = &templates;
            async move {
                store_agent_template(
                    kv,
                    templates,
                    OWNER,
                    &inspection.app_doc,
                    &inspection.app_doc_object_id,
                    &digest,
                    &obj_id,
                    1,
                    None,
                )
                .await
                .unwrap()
            }
        };
        assert_eq!(
            store(&first, first_obj.clone()).await,
            TemplateStoreAction::Registered
        );
        assert_eq!(
            store(&first, first_obj.clone()).await,
            TemplateStoreAction::Satisfied
        );
        let app_id = AppId::parse("jarvis.buckyos.bns.did").unwrap();
        let record: AgentTemplateRecord = kv.read(&agent_template_record_key(OWNER, &app_id));
        let first_key = format!("{OWNER}/{app_id}/{}.pikg", first.pikg_digest());
        assert_eq!(
            (record.bucket_key.as_str(), record.bucket_version),
            (first_key.as_str(), 1)
        );
        assert_eq!(
            bucket.get(&first_key, None).await.unwrap().unwrap().obj_id,
            Some(first_obj.to_string())
        );

        let second_path = template_pikg(&source, "0.7.1").await;
        let second = PikgReader::open(&second_path, None).await.unwrap();
        let second_obj = staged(second_path).await;
        assert_eq!(
            store(&second, second_obj).await,
            TemplateStoreAction::Updated
        );
        let record: AgentTemplateRecord = kv.read(&agent_template_record_key(OWNER, &app_id));
        assert_eq!(record.version, "0.7.1");
        assert_eq!(
            record.app_doc_object_id,
            second.inspection().app_doc_object_id
        );
        assert!(bucket.get(&first_key, None).await.unwrap().is_none());
        let loaded = load_agent_template(
            &kv,
            &templates,
            &root,
            OWNER,
            "installed:jarvis.buckyos.bns.did",
        )
        .await
        .unwrap();
        assert_eq!(loaded.object_id(), &second.inspection().app_doc_object_id);
        assert!(loaded.summary()["is_default"] == json!(false));

        // The packages an Agent is synced from, as node-daemon deploys them.
        let unpacked = unpack_template(&second, &root.join("unpacked")).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(unpacked.agent.join("agent.toml")).unwrap(),
            "role = \"jarvis 0.7.1\"\n"
        );
        assert!(unpacked.skills.is_none());
        assert_eq!(
            template_change_plan(&second, &root.join("no-such-agent")).await.unwrap(),
            json!({ "available": false, "reason": "agent_root_elsewhere" })
        );

        // Listed with the Agents built from it; deleted only once none is.
        kv.put(
            INSTALL_SETTINGS_KEY,
            &SystemInstallSettings { pre_install_apps: HashMap::new(), agent_templates: HashMap::new() },
        );
        let listed = list_agent_templates(&kv, &templates, &root, OWNER).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (&listed[0]["version"], &listed[0]["deletable"], &listed[0]["used_by"]),
            (&json!("0.7.1"), &json!(true), &json!([]))
        );
        let agent_id = AgentId::from_agent_did(&agent_did_for(&zone(), "xiaobai")).unwrap();
        let (private_key, public_key) = generate_ed25519_key_pair();
        let spec = new_agent_spec(
            &agent_id,
            OWNER,
            DID::from_str("did:web:devtest.test.buckyos.io").unwrap(),
            serde_json::from_value(public_key).unwrap(),
            AgentPermissionMode::ReadWrite,
        )
        .unwrap();
        let request = AgentCreateRequest::parse(&json!({
            "idempotency_key": "key-xiaobai",
            "name": "xiaobai",
            "template_id": "installed:jarvis.buckyos.bns.did",
            "template_auto_update": false,
        }))
        .unwrap();
        let agent = initial_record(
            spec,
            &request,
            &request.fingerprint(),
            request.template_id.clone(),
            AgentTemplateSource::Installed,
            BuiltFromTemplate {
                app_did: DID::from_str("did:bns:jarvis.buckyos").unwrap(),
                app_doc_object_id: first.inspection().app_doc_object_id.clone(),
                version: "0.7.0".to_string(),
            },
            1,
        );
        kv.exec_tx(
            reservation_actions(OWNER, &agent, &private_key, &request.settings(), &request.profile).unwrap(),
            None,
        )
        .await
        .unwrap();
        let listed = list_agent_templates(&kv, &templates, &root, OWNER).await.unwrap();
        assert_eq!(listed[0]["deletable"], json!(false));
        assert_eq!(
            listed[0]["used_by"],
            json!([{
                "agent_id": agent_id,
                "display_name": "xiaobai",
                "version": "0.7.0",
                "follows_template": false,
                "update_available": true,
            }])
        );
        let template = load_agent_template(&kv, &templates, &root, OWNER, "installed:jarvis.buckyos.bns.did")
            .await
            .unwrap();
        let digest = template_update_digest(&agent, &template);
        let mut moved = agent.clone();
        moved.template_app_doc_object_id = second.inspection().app_doc_object_id.clone();
        assert_ne!(digest, template_update_digest(&moved, &template), "bound to the version the Agent is on");
        let refused = delete_agent_template(&kv, &templates, OWNER, &app_id).await.unwrap_err().to_string();
        assert!(refused.contains("template_in_use") && refused.contains(agent_id.as_str()), "{refused}");
        begin_agent_removal(&kv, OWNER, &agent_id, 2).await.unwrap();
        let record: AgentTemplateRecord = kv.read(&agent_template_record_key(OWNER, &app_id));
        let deleted = delete_agent_template(&kv, &templates, OWNER, &app_id).await.unwrap();
        assert_eq!(deleted.version, "0.7.1");
        assert!(!kv.has(&agent_template_record_key(OWNER, &app_id)));
        assert!(bucket.get(&record.bucket_key, None).await.unwrap().is_none());
        assert!(list_agent_templates(&kv, &templates, &root, OWNER).await.unwrap().is_empty());

        // A bundled template whose package is gone is listed with the reason; the others still are.
        let cache = root.join("data/cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::copy(template_pikg(&root, "0.7.1").await, cache.join("jarvis.buckyos.bns.did.pikg")).unwrap();
        let bundled = |id: &str| {
            let config = AgentTemplateConfig { schema_version: 1, pikg_path: format!("data/cache/{id}.pikg") };
            (id.to_string(), config)
        };
        kv.put(
            INSTALL_SETTINGS_KEY,
            &SystemInstallSettings {
                pre_install_apps: HashMap::new(),
                agent_templates: HashMap::from([bundled("gone.buckyos.bns.did"), bundled("jarvis.buckyos.bns.did")]),
            },
        );
        let listed = list_agent_templates(&kv, &templates, &root, OWNER).await.unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0]["template_id"], json!("bundled:gone.buckyos.bns.did"));
        assert!(listed[0]["error"].as_str().unwrap().contains("gone.buckyos.bns.did.pikg"), "{}", listed[0]);
        assert_eq!(
            (&listed[0]["loader"], &listed[0]["deletable"], &listed[0]["is_default"]),
            (&json!(null), &json!(false), &json!(false))
        );
        assert_eq!((&listed[1]["version"], &listed[1]["error"]), (&json!("0.7.1"), &json!(null)));

        let missing = delete_agent_template(&kv, &templates, OWNER, &app_id).await.unwrap_err().to_string();
        assert!(missing.contains("template_not_found"), "{missing}");
        drop(templates);
        drop(named);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn creation_drives_runtime_bind_tunnel_and_start_in_order() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", Some("123:abc")).await;
        assert!(!ops.kv.has(&agent_spec_key(OWNER, &agent_id)));
        ops.submits
            .lock()
            .unwrap()
            .push_back(Ok(RuntimeSubmit::Task("t-install".to_string())));
        ops.task(
            "t-install",
            TaskKind::Install,
            vec![TaskState::Running, TaskState::Succeeded],
        );
        *ops.telegram.lock().unwrap() = Some(Ok("777".to_string()));
        install_runtime(&ops, &agent_id);

        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        let record = ops.record(&agent_id);
        assert_eq!(
            (record.state, record.step),
            (AgentInstallState::Provisioning, AgentCreateStep::Bind)
        );
        assert_eq!(record.runtime_task_id, None);
        assert_eq!(record.template_version, "0.7.0");
        assert_eq!(
            record.template_app_doc_object_id,
            built("0.7.0").app_doc_object_id
        );

        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        let record = ops.record(&agent_id);
        assert_eq!(
            (record.state, record.step),
            (AgentInstallState::Bound, AgentCreateStep::Tunnel)
        );
        assert!(record.pending_spec.is_none());
        let spec: AgentSpec = ops.kv.read(&agent_spec_key(OWNER, &agent_id));
        spec.validate().unwrap();
        assert_eq!(
            spec.binding.target_app_instance_id.to_string(),
            "xiaobai.test.buckyos.io@devtest"
        );
        assert_eq!(
            spec.agent_doc.owner.to_string(),
            "did:web:devtest.test.buckyos.io"
        );

        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        let record = ops.record(&agent_id);
        assert_eq!(record.tunnel_state, AgentTunnelState::Bound);
        let settings: AgentSettings = ops.kv.read(&agent_settings_key(OWNER, &agent_id));
        assert_eq!(
            settings.msg_tunnels[0].bot_account_id.as_deref(),
            Some("777")
        );

        report_loaded(&ops, &agent_id);
        ops.drive(&agent_id).await;
        let record = ops.record(&agent_id);
        assert_eq!(
            (record.state, record.step),
            (AgentInstallState::Ready, AgentCreateStep::Done)
        );
        assert_eq!(
            ops.calls(),
            vec![
                "submit_runtime",
                "refresh_rbac",
                "verify_telegram 123:abc",
                "reload_msg_center",
            ]
        );
        assert!(!needs_drive(&record));
    }

    #[tokio::test]
    async fn creation_resumes_a_running_runtime_task_without_resubmitting() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        let key = agent_install_record_key(OWNER, &agent_id);
        let mut record = ops.record(&agent_id);
        record.runtime_task_id = Some("t-install".to_string());
        ops.kv.put(&key, &record);
        ops.task(
            "t-install",
            TaskKind::Install,
            vec![TaskState::Running, TaskState::Running, TaskState::Succeeded],
        );
        install_runtime(&ops, &agent_id);
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        let record = ops.record(&agent_id);
        assert_eq!(
            (record.state, record.step),
            (AgentInstallState::Bound, AgentCreateStep::Start)
        );
        assert_eq!(ops.calls(), vec!["refresh_rbac"]);
        assert!(needs_drive(&record));

        report_loaded(&ops, &agent_id);
        ops.drive(&agent_id).await;
        assert_eq!(ops.record(&agent_id).state, AgentInstallState::Ready);
        assert_eq!(ops.calls(), vec!["refresh_rbac", "reload_msg_center"]);
    }

    #[tokio::test]
    async fn start_timeout_carries_what_the_node_reported() {
        let mut ops = FakeOps::new();
        ops.start_timeout = 0;
        let agent_id = reserve(&ops, "xiaobai", None).await;
        ops.submits
            .lock()
            .unwrap()
            .push_back(Ok(RuntimeSubmit::Satisfied(built("0.7.0"))));
        install_runtime(&ops, &agent_id);
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        let record = ops.record(&agent_id);
        assert_eq!(record.step, AgentCreateStep::Start);
        let root = format!("services/{}/instances", record.target_app_instance_id);
        let report = |node: &str, observed_at: u64, error: Option<&str>| {
            ops.kv.put(
                &format!("{root}/{node}"),
                &ServiceInstanceReportInfo {
                    node_id: node.to_string(),
                    node_did: DID::from_str("did:web:test.buckyos.io").unwrap(),
                    state: buckyos_api::ServiceInstanceState::Exited,
                    service_ports: HashMap::new(),
                    last_update_time: observed_at,
                    start_time: 0,
                    pid: 0,
                    deployment: None,
                    instance_epoch: String::new(),
                    node_session_id: String::new(),
                    observed_at,
                    expires_at: observed_at + 90,
                    health: buckyos_api::DeploymentHealth::Unhealthy,
                    deployment_error: error.map(|message| DeploymentError {
                        code: "start_failed".to_string(),
                        message: message.to_string(),
                        detail: None,
                    }),
                },
            );
        };
        // An earlier attempt's failure, a node that is fine, and this one's.
        report("ood0", record.updated_at - 1, Some("stale"));
        report("ood1", record.updated_at + 2, None);
        report("ood2", record.updated_at, Some("invalid volume specification"));

        ops.drive(&agent_id).await;
        let error = ops.record(&agent_id).last_error.unwrap();
        assert_eq!((error.step, error.code.as_str()), (AgentCreateStep::Start, "start_timeout"));
        assert!(error.message.starts_with("the Agent runtime did not report the Agent loaded"));
        assert!(error
            .message
            .ends_with("; node ood2 reported start_failed: invalid volume specification"));
    }

    #[tokio::test]
    async fn creation_waits_for_message_contacts_and_retries_sync_failure() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        ops.submits
            .lock()
            .unwrap()
            .push_back(Ok(RuntimeSubmit::Satisfied(built("0.7.0"))));
        install_runtime(&ops, &agent_id);
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        report_loaded(&ops, &agent_id);
        *ops.msg_center_error.lock().unwrap() = Some("contact sync unavailable".to_string());

        ops.drive(&agent_id).await;
        let mut record = ops.record(&agent_id);
        assert_eq!(record.state, AgentInstallState::Failed);
        assert_eq!(record.step, AgentCreateStep::Start);
        let error = record.last_error.as_ref().unwrap();
        assert_eq!(error.step, AgentCreateStep::Start);
        assert_eq!(error.code, "msg_center_reload_failed");
        assert!(error.message.contains("contact sync unavailable"));
        assert!(error.retryable);
        assert!(ops.kv.has(&agent_spec_key(OWNER, &agent_id)));

        *ops.msg_center_error.lock().unwrap() = None;
        prepare_retry(&mut record, None, false, ops.now()).unwrap();
        ops.kv.put(&agent_install_record_key(OWNER, &agent_id), &record);
        ops.drive(&agent_id).await;
        let record = ops.record(&agent_id);
        assert_eq!(record.state, AgentInstallState::Ready);
        assert_eq!(record.step, AgentCreateStep::Done);
        assert!(record.last_error.is_none());
        assert_eq!(
            ops.calls(),
            vec![
                "submit_runtime",
                "refresh_rbac",
                "reload_msg_center",
                "reload_msg_center",
            ]
        );
    }

    #[tokio::test]
    async fn a_finished_runtime_task_is_resubmitted_for_its_replay_outcome() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        let key = agent_install_record_key(OWNER, &agent_id);
        let mut record = ops.record(&agent_id);
        record.runtime_task_id = Some("t-old".to_string());
        ops.kv.put(&key, &record);
        ops.task(
            "t-old",
            TaskKind::Install,
            vec![TaskState::Failed(AgentFailure::new("x", "paused", true))],
        );
        ops.submits
            .lock()
            .unwrap()
            .push_back(Ok(RuntimeSubmit::Task("t-retry".to_string())));
        ops.task("t-retry", TaskKind::Install, vec![TaskState::Succeeded]);
        install_runtime(&ops, &agent_id);
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        let record = ops.record(&agent_id);
        assert_eq!(record.step, AgentCreateStep::Bind);
        assert_eq!(record.runtime_task_id, None);
        assert_eq!(ops.calls(), vec!["submit_runtime"]);
    }

    #[tokio::test]
    async fn a_stalled_runtime_task_is_resumed_instead_of_resubmitted() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        let key = agent_install_record_key(OWNER, &agent_id);
        let mut record = ops.record(&agent_id);
        record.runtime_task_id = Some("t-paused".to_string());
        ops.kv.put(&key, &record);
        ops.task(
            "t-paused",
            TaskKind::Install,
            vec![
                TaskState::Stalled(AgentFailure::new("x", "waiting for trust resolution", true)),
                TaskState::Running,
                TaskState::Succeeded,
            ],
        );
        install_runtime(&ops, &agent_id);
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        let record = ops.record(&agent_id);
        assert_eq!(record.step, AgentCreateStep::Bind);
        assert_eq!(ops.calls(), vec!["resume_runtime t-paused"]);
    }

    #[tokio::test]
    async fn failed_steps_keep_the_name_and_resume_on_retry() {
        let mut ops = FakeOps::new();
        ops.start_timeout = 0;
        let agent_id = reserve(&ops, "xiaobai", Some("123:abc")).await;
        ops.submits.lock().unwrap().push_back(Err(AgentFailure::new(
            "runtime_install_failed",
            "boom",
            true,
        )));
        ops.drive(&agent_id).await;
        let mut record = ops.record(&agent_id);
        assert_eq!(record.state, AgentInstallState::Failed);
        assert_eq!(
            record.last_error.as_ref().unwrap().step,
            AgentCreateStep::Runtime
        );
        assert!(cancel_allowed(&record));
        assert!(ops.kv.has(&reservation_key(&agent_id)));

        assert!(prepare_retry(&mut record, None, false, 1)
            .unwrap()
            .is_none());
        assert_eq!(
            (record.state, record.step),
            (AgentInstallState::Provisioning, AgentCreateStep::Runtime)
        );
        let key = agent_install_record_key(OWNER, &agent_id);
        ops.kv.put(&key, &record);
        ops.submits
            .lock()
            .unwrap()
            .push_back(Ok(RuntimeSubmit::Satisfied(built("0.7.0"))));
        ops.drive(&agent_id).await;
        let record = ops.record(&agent_id);
        assert_eq!(
            record.last_error.as_ref().unwrap().step,
            AgentCreateStep::Bind
        );
        assert_eq!(record.last_error.as_ref().unwrap().code, "runtime_missing");

        let mut record = record;
        prepare_retry(&mut record, None, false, 1).unwrap();
        ops.kv.put(&key, &record);
        install_runtime(&ops, &agent_id);
        *ops.telegram.lock().unwrap() = Some(Err(AgentFailure::new(
            "telegram_bot_invalid",
            "Unauthorized",
            true,
        )));
        ops.drive(&agent_id).await;
        let mut record = ops.record(&agent_id);
        assert_eq!(record.state, AgentInstallState::Failed);
        assert_eq!(record.tunnel_state, AgentTunnelState::Failed);
        assert_eq!(
            record.last_error.as_ref().unwrap().step,
            AgentCreateStep::Tunnel
        );
        assert!(!cancel_allowed(&record));
        assert!(ops.kv.has(&agent_spec_key(OWNER, &agent_id)));

        let settings = ops.kv.read(&agent_settings_key(OWNER, &agent_id));
        let settings = prepare_retry(&mut record, Some(settings), true, 1)
            .unwrap()
            .unwrap();
        assert!(settings.msg_tunnels.is_empty());
        assert_eq!(
            (record.state, record.step, record.tunnel_state),
            (
                AgentInstallState::Bound,
                AgentCreateStep::Start,
                AgentTunnelState::Skipped
            )
        );
        ops.kv.put(&key, &record);
        ops.drive(&agent_id).await;
        let mut record = ops.record(&agent_id);
        assert_eq!(record.last_error.as_ref().unwrap().code, "start_timeout");
        assert!(record.last_error.as_ref().unwrap().retryable);

        prepare_retry(&mut record, None, false, buckyos_get_unix_timestamp()).unwrap();
        ops.kv.put(&key, &record);
        report_loaded(&ops, &agent_id);
        ops.drive(&agent_id).await;
        let record = ops.record(&agent_id);
        assert_eq!(record.state, AgentInstallState::Ready);
        assert!(prepare_retry(&mut record.clone(), None, false, 1).is_err());
    }

    #[tokio::test]
    async fn removal_drops_identity_then_refreshes_reloads_uninstalls_and_releases_name() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        ops.submits
            .lock()
            .unwrap()
            .push_back(Ok(RuntimeSubmit::Satisfied(built("0.7.0"))));
        install_runtime(&ops, &agent_id);
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        report_loaded(&ops, &agent_id);
        ops.drive(&agent_id).await;
        assert_eq!(ops.record(&agent_id).state, AgentInstallState::Ready);
        ops.calls.lock().unwrap().clear();

        begin_agent_removal(&ops.kv, OWNER, &agent_id, 2)
            .await
            .unwrap();
        for key in [
            agent_spec_key(OWNER, &agent_id),
            agent_key_path(OWNER, &agent_id),
            agent_profile_key(OWNER, &agent_id),
            agent_info_key(OWNER, &agent_id),
        ] {
            assert!(!ops.kv.has(&key), "{key} survived removal");
        }
        assert!(ops.kv.has(&agent_settings_key(OWNER, &agent_id)), "the runtime App is still placed");
        assert_eq!(ops.record(&agent_id).state, AgentInstallState::Removed);
        assert!(ops.kv.has(&reservation_key(&agent_id)));
        begin_agent_removal(&ops.kv, OWNER, &agent_id, 3)
            .await
            .unwrap();

        ops.uninstalls
            .lock()
            .unwrap()
            .push_back(Some("t-uninstall".to_string()));
        ops.task(
            "t-uninstall",
            TaskKind::Uninstall,
            vec![TaskState::Running, TaskState::Succeeded],
        );
        ops.drive(&agent_id).await;
        assert_eq!(
            ops.calls(),
            vec![
                "refresh_rbac",
                "reload_msg_center",
                "start_uninstall spec_present=false after=-",
            ]
        );
        assert!(!ops.kv.has(&agent_install_record_key(OWNER, &agent_id)));
        assert!(!ops.kv.has(&reservation_key(&agent_id)));
        assert!(!ops.kv.has(&agent_settings_key(OWNER, &agent_id)));
        let index = AgentNameIndex::load(&ops.kv, &zone()).await.unwrap();
        assert!(index.check("xiaobai").is_ok());
    }

    /// On a product without containers the scheduler can only place the runtime App by the Agent's settings. They
    /// went away with the identity, so the App of a cancelled creation had no node, every scheduling round failed on
    /// it and the install the removal waits for never ended.
    #[tokio::test]
    async fn a_removed_agent_keeps_the_placement_of_its_app_and_nothing_else_of_its_settings() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", Some("123456:abcdefghijklmnopqrstuvwxyzABCDEFGHI")).await;
        let key = agent_settings_key(OWNER, &agent_id);
        let mut settings: AgentSettings = ops.kv.read(&key);
        assert!(!settings.msg_tunnels.is_empty());
        settings.role_supplement = "private".to_string();
        settings.sync_secrets.entry("mail".to_string()).or_default().insert("password".to_string(), "s".to_string());
        settings.runtimes.insert(
            "host".to_string(),
            serde_json::from_value(json!({
                "enabled": true,
                "target": {"kind": "node", "node_id": "ood1", "node_did": "did:web:ood1.test.buckyos.io"},
            }))
            .unwrap(),
        );
        settings.default_runtime_id = Some("host".to_string());
        ops.kv.put(&key, &settings);

        let app_id = AppId::parse(agent_id.as_str()).unwrap();
        let node = || {
            let input = HashMap::from([
                (buckyos_api::ZONE_OWNER_USER_ID_KEY.to_string(), json!(OWNER).to_string()),
                (buckyos_api::PRODUCT_PROFILE_KEY.to_string(), include_str!("../../../product/lite.json").to_string()),
                (
                    buckyos_api::node_settings_key("ood1"),
                    json!({"executor": {"enabled": true, "owner_agents": {"enabled": true, "workdir_roots": ["/home/u"]}}})
                        .to_string(),
                ),
                (key.clone(), json!(ops.kv.read::<AgentSettings>(&key)).to_string()),
            ]);
            buckyos_api::native_agent_node(&input, OWNER, &app_id)
        };
        assert_eq!(node().as_deref(), Some("ood1"));
        begin_agent_removal(&ops.kv, OWNER, &agent_id, 2).await.unwrap();
        assert_eq!(node().as_deref(), Some("ood1"), "the App has no node while its install is awaited");
        let left: AgentSettings = ops.kv.read(&key);
        assert_eq!(
            left,
            AgentSettings {
                runtimes: settings.runtimes,
                default_runtime_id: settings.default_runtime_id,
                ..Default::default()
            }
        );
    }

    #[tokio::test]
    async fn settings_that_cannot_be_read_do_not_keep_an_agent_from_being_removed() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        let key = agent_settings_key(OWNER, &agent_id);
        ops.kv.put(&key, &json!({"schema_version": 99}));
        begin_agent_removal(&ops.kv, OWNER, &agent_id, 2).await.unwrap();
        assert!(!ops.kv.has(&key));
    }

    /// The cancellation wins the record before the driver has written the task it just submitted. The install still
    /// runs, so the removal has to wait for it and uninstall the App.
    #[tokio::test]
    async fn an_install_submitted_during_the_cancellation_is_awaited_and_uninstalled() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        *ops.cancel_in_submit.lock().unwrap() = true;
        ops.submits.lock().unwrap().push_back(Ok(RuntimeSubmit::Task("t-install".to_string())));
        ops.task("t-install", TaskKind::Install, vec![TaskState::Running, TaskState::Running, TaskState::Succeeded]);
        ops.uninstalls.lock().unwrap().push_back(Some("t-uninstall".to_string()));
        ops.task("t-uninstall", TaskKind::Uninstall, vec![TaskState::Running, TaskState::Succeeded]);

        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        let record = ops.record(&agent_id);
        assert_eq!(record.state, AgentInstallState::Removed);
        assert_eq!(record.runtime_task_id.as_deref(), Some("t-install"));
        ops.drive(&agent_id).await;
        assert_eq!(
            ops.calls(),
            vec!["submit_runtime", "refresh_rbac", "reload_msg_center", "start_uninstall spec_present=false after=-"]
        );
        assert!(!ops.kv.has(&agent_install_record_key(OWNER, &agent_id)));
        assert!(!ops.kv.has(&reservation_key(&agent_id)));
    }

    /// A product that runs one Agent (Desktop Lite): of two creations only
    /// the one whose reservation commits gets the run slot, the other leaves
    /// nothing behind; the slot is free again once the first Agent's runtime
    /// is uninstalled, not when it is merely marked removed.
    #[tokio::test]
    async fn the_one_agent_run_slot_is_taken_atomically_and_freed_after_removal() {
        let ops = FakeOps::new();
        let first = try_reserve(&ops, "xiaobai", None, true).await.unwrap();
        let rejected = try_reserve(&ops, "xiaohei", None, true).await;
        assert!(rejected.is_err(), "a second Agent reserved the slot");
        let second = AgentId::from_agent_did(&agent_did_for(&zone(), "xiaohei")).unwrap();
        assert!(!ops.kv.has(&agent_install_record_key(OWNER, &second)));
        assert!(!ops.kv.has(&reservation_key(&second)));
        let slot: AgentSlot = ops.kv.read(AGENT_SLOT_KEY);
        assert!(slot.holds(OWNER, first.as_str()));

        ops.submits
            .lock()
            .unwrap()
            .push_back(Ok(RuntimeSubmit::Satisfied(built("0.7.0"))));
        install_runtime(&ops, &first);
        assert!(drive_agent_step(&ops, OWNER, &first).await.unwrap());
        assert!(drive_agent_step(&ops, OWNER, &first).await.unwrap());
        report_loaded(&ops, &first);
        ops.drive(&first).await;
        assert_eq!(ops.record(&first).state, AgentInstallState::Ready);
        begin_agent_removal(&ops.kv, OWNER, &first, 2).await.unwrap();
        assert!(ops.kv.has(AGENT_SLOT_KEY), "held until the runtime is gone");
        ops.uninstalls
            .lock()
            .unwrap()
            .push_back(Some("t-uninstall".to_string()));
        ops.task("t-uninstall", TaskKind::Uninstall, vec![TaskState::Running, TaskState::Succeeded]);
        ops.drive(&first).await;
        assert!(!ops.kv.has(&agent_install_record_key(OWNER, &first)));
        assert!(!ops.kv.has(AGENT_SLOT_KEY));
        try_reserve(&ops, "xiaohei", None, true).await.unwrap();
    }

    #[tokio::test]
    async fn cancel_waits_for_the_runtime_install_and_retries_failed_uninstall() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        let key = agent_install_record_key(OWNER, &agent_id);
        let mut record = ops.record(&agent_id);
        record.runtime_task_id = Some("t-install".to_string());
        ops.kv.put(&key, &record);
        ops.task(
            "t-install",
            TaskKind::Install,
            vec![TaskState::Running, TaskState::Succeeded],
        );
        begin_agent_removal(&ops.kv, OWNER, &agent_id, 2)
            .await
            .unwrap();
        ops.uninstalls.lock().unwrap().extend([
            Some("t-uninstall".to_string()),
            Some("t-uninstall-2".to_string()),
        ]);
        ops.task(
            "t-uninstall",
            TaskKind::Uninstall,
            vec![TaskState::Failed(AgentFailure::new("x", "busy", true))],
        );
        ops.task(
            "t-uninstall-2",
            TaskKind::Uninstall,
            vec![TaskState::Running, TaskState::Succeeded],
        );
        ops.drive(&agent_id).await;
        let record = ops.record(&agent_id);
        assert_eq!(record.state, AgentInstallState::Removed);
        assert_eq!(record.runtime_task_id.as_deref(), Some("t-uninstall-2"));
        ops.drive(&agent_id).await;
        assert!(!ops.kv.has(&key));
        let uninstall_calls = ops
            .calls()
            .into_iter()
            .filter(|call| call.starts_with("start_uninstall"))
            .collect::<Vec<_>>();
        assert_eq!(
            uninstall_calls,
            vec![
                "start_uninstall spec_present=false after=-",
                "start_uninstall spec_present=false after=t-uninstall",
            ]
        );
    }

    #[tokio::test]
    async fn the_main_agent_stays_read_write_and_is_not_deleted() {
        use AgentPermissionMode::{ReadOnly, ReadWrite};
        let ops = FakeOps::new();
        let kv = &ops.kv;
        let refused = require_writable_main(kv, OWNER, None, ReadOnly).await.unwrap_err().to_string();
        assert!(refused.contains("main_agent_read_only:"), "{refused}");
        require_writable_main(kv, OWNER, None, ReadWrite).await.unwrap();

        let first = reserve(&ops, "xiaobai", None).await;
        let second = reserve(&ops, "xiaohei", None).await;
        require_writable_main(kv, OWNER, None, ReadOnly).await.unwrap();
        let refused = require_writable_main(kv, OWNER, Some(&first), ReadOnly).await.unwrap_err().to_string();
        assert!(refused.contains("main_agent_read_only:"), "{refused}");
        require_writable_main(kv, OWNER, Some(&first), ReadWrite).await.unwrap();
        require_writable_main(kv, OWNER, Some(&second), ReadOnly).await.unwrap();

        let refused = delete_agent(kv, OWNER, &first, 2).await.unwrap_err().to_string();
        assert!(refused.contains("main_agent_undeletable:"), "{refused}");
        assert_eq!(ops.record(&first).state, AgentInstallState::Provisioning);
        delete_agent(kv, OWNER, &second, 2).await.unwrap();
        assert_eq!(ops.record(&second).state, AgentInstallState::Removed);

        // Cancelling the creation of the first, main, Agent is not a deletion.
        assert!(cancel_allowed(&ops.record(&first)));
        begin_agent_removal(kv, OWNER, &first, 3).await.unwrap();
        assert_eq!(ops.record(&first).state, AgentInstallState::Removed);
        assert_eq!(crate::main_agent::main_agent_of(kv, OWNER).await.unwrap().agent_id, None);

        // To replace the main Agent, another one is made main first.
        let old = reserve(&ops, "xiaolan", None).await;
        let new = reserve(&ops, "xiaolv", None).await;
        crate::main_agent::set_main_agent(kv, OWNER, Some(&new)).await.unwrap();
        delete_agent(kv, OWNER, &old, 4).await.unwrap();
        assert!(delete_agent(kv, OWNER, &new, 4).await.is_err());
    }

    #[tokio::test]
    async fn a_tunnel_changed_after_creation_shows_in_the_record() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        record_tunnel_state(&ops.kv, OWNER, &agent_id, true, 2).await.unwrap();
        assert_eq!(ops.record(&agent_id).tunnel_state, AgentTunnelState::None, "creation sets it");
        ops.submits
            .lock()
            .unwrap()
            .push_back(Ok(RuntimeSubmit::Satisfied(built("0.7.0"))));
        install_runtime(&ops, &agent_id);
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        assert!(drive_agent_step(&ops, OWNER, &agent_id).await.unwrap());
        report_loaded(&ops, &agent_id);
        ops.drive(&agent_id).await;
        assert_eq!(ops.record(&agent_id).state, AgentInstallState::Ready);
        record_tunnel_state(&ops.kv, OWNER, &agent_id, true, 3).await.unwrap();
        assert_eq!(ops.record(&agent_id).tunnel_state, AgentTunnelState::Bound);
        record_tunnel_state(&ops.kv, OWNER, &agent_id, false, 4).await.unwrap();
        assert_eq!(ops.record(&agent_id).tunnel_state, AgentTunnelState::None);
    }

    #[test]
    fn an_app_session_changes_only_its_own_agents_tunnels() {
        let agent_id = AgentId::parse("xiaobai.test.buckyos.io").unwrap();
        let caller = |kind: TokenPrincipalKind, app: &str| RpcAuthPrincipal {
            username: OWNER.into(),
            owner_user_id: OWNER.into(),
            authenticated_app_id: app.into(),
            user_type: UserType::Admin,
            owner_did: String::new(),
            is_user_session: kind == TokenPrincipalKind::User,
            is_control_panel_session: false,
            principal_kind: kind,
            agent_permission_mode: Some(AgentPermissionMode::ReadWrite),
            session: crate::PrincipalSession::default(),
        };
        let own = caller(TokenPrincipalKind::App, "app:xiaobai.test.buckyos.io@devtest");
        assert!(require_own_agent_for_app(&own, &agent_id).is_ok());
        for other in [
            "app:xiaohei.test.buckyos.io@devtest",
            "app:buckyos_filebrowser@devtest",
            "system:control-panel",
        ] {
            let app = caller(TokenPrincipalKind::App, other);
            assert!(require_own_agent_for_app(&app, &agent_id).is_err(), "{other}");
        }
        let user = caller(TokenPrincipalKind::User, "system:buckycli");
        assert!(require_own_agent_for_app(&user, &agent_id).is_ok());
    }

    #[tokio::test]
    async fn template_update_task_moves_the_template_version_when_done() {
        let ops = FakeOps::new();
        let agent_id = reserve(&ops, "xiaobai", None).await;
        let key = agent_install_record_key(OWNER, &agent_id);
        let mut record = ops.record(&agent_id);
        record.state = AgentInstallState::Ready;
        record.step = AgentCreateStep::Done;
        record.runtime_task_id = Some("t-update".to_string());
        ops.kv.put(&key, &record);
        let next = built("0.7.10");
        let app_id = AppId::parse(agent_id.as_str()).unwrap();
        ops.kv.put(
            &user_app_spec_key(OWNER, &app_id),
            &runtime_spec(&agent_id, &next.app_doc_object_id, "0.7.10"),
        );
        ops.task(
            "t-update",
            TaskKind::Install,
            vec![TaskState::Running, TaskState::Succeeded],
        );
        assert!(needs_drive(&record));
        ops.drive(&agent_id).await;
        let record = ops.record(&agent_id);
        assert_eq!(record.runtime_task_id, None);
        assert_eq!(record.template_app_doc_object_id, next.app_doc_object_id);
        assert_eq!(record.template_version, "0.7.10");
        assert_eq!(record.state, AgentInstallState::Ready);
    }

    #[test]
    fn template_ids_round_trip() {
        let (source, app_id) = parse_template_id("bundled:jarvis.buckyos.bns.did").unwrap();
        assert_eq!(source, AgentTemplateSource::Bundled);
        assert_eq!(
            template_id_of(source, &app_id),
            "bundled:jarvis.buckyos.bns.did"
        );
        assert!(parse_template_id("installed:jarvis.buckyos.bns.did").is_ok());
        assert!(parse_template_id("market:jarvis.buckyos.bns.did").is_err());
        assert!(parse_template_id("jarvis").is_err());
    }
}
