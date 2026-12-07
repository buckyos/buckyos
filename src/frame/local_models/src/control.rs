//! What `local-models` reads and writes in system-config, behind a trait so the
//! entry and the run settings can be tested against a fake control plane.

use async_trait::async_trait;
use buckyos_api::{
    get_buckyos_api_runtime, model_runtime_model_key, model_runtime_settings_key, model_runtime_status_key,
    LocalModelsSettings, ModelInstanceAlloc, ModelNodeReport, ModelRuntimeSettings, ModelRuntimeStatus,
    ModelSpecSection, ServiceInstanceState, ServiceState, SystemConfigClient, SystemConfigError,
    LOCAL_MODELS_SETTINGS_KEY, MODEL_ENGINE_SERVICE_NAME, MODEL_SUB_PKG_KEY,
};
use buckyos_kit::KVAction;
use ndn_lib::{build_named_object_by_json, ObjId, OBJ_TYPE_PKG};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// A model App spec (`users/<owner>/apps/<AppId>/spec`) as `local-models` sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct SpecView {
    pub key: String,
    pub revision: u64,
    pub app_id: String,
    pub owner_user_id: String,
    pub app_did: String,
    pub show_name: String,
    pub version: String,
    /// `pkg_list.model.pkg_objid`: the weight PackageMeta.
    pub pkg_objid: Option<String>,
    pub app_index: u16,
    /// `created_at` of the install record; decides which of two installs of one App is served.
    pub installed_at: u64,
    /// The spec state is `running` (a resource request is open).
    pub running: bool,
    pub model: Option<ModelSpecSection>,
}

impl SpecView {
    pub fn app_instance_id(&self) -> String {
        format!("{}@{}", self.app_id, self.owner_user_id)
    }
}

/// A model App instance in `nodes/<node>/config`.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceView {
    pub app_instance_id: String,
    pub node_id: String,
    /// Target state `started`: the scheduler activated it.
    pub started: bool,
    pub engine_port: Option<u16>,
    pub alloc: Option<ModelInstanceAlloc>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CpError {
    /// The key changed since the revision the write was based on.
    Conflict,
    Other(String),
}

impl std::fmt::Display for CpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CpError::Conflict => write!(f, "the key changed meanwhile"),
            CpError::Other(e) => write!(f, "{e}"),
        }
    }
}

pub type CpResult<T> = Result<T, CpError>;

#[async_trait]
pub trait ControlPlane: Send + Sync + 'static {
    /// Every model App spec (any owner), deleted ones left out.
    async fn model_specs(&self) -> CpResult<Vec<SpecView>>;
    async fn spec(&self, key: &str) -> CpResult<Option<SpecView>>;
    /// Writes the spec's `model` section (and its state when `running` is given) only if the key
    /// is still at `revision`.
    async fn write_spec(&self, key: &str, revision: u64, running: Option<bool>, model: &ModelSpecSection) -> CpResult<()>;
    /// Instances of model Apps on every node.
    async fn instances(&self) -> CpResult<Vec<InstanceView>>;
    /// OOD and Server nodes (the ones that can run model instances).
    async fn model_nodes(&self) -> CpResult<Vec<String>>;
    /// The `state` the device reports in `devices/<node>/info`.
    async fn device_state(&self, node_id: &str) -> CpResult<Option<String>>;
    async fn runtime_status(&self, node_id: &str) -> CpResult<Option<ModelRuntimeStatus>>;
    async fn runtime_settings(&self, node_id: &str) -> CpResult<Option<ModelRuntimeSettings>>;
    async fn put_runtime_settings(&self, node_id: &str, settings: &ModelRuntimeSettings, create_only: bool) -> CpResult<()>;
    async fn model_report(&self, node_id: &str, app_id: &str) -> CpResult<Option<ModelNodeReport>>;
    /// The weight PackageMeta from this node's named store (checked against its id).
    async fn stored_package_meta(&self, pkg_objid: &str) -> CpResult<Option<Value>>;
    async fn load_settings(&self) -> CpResult<Option<LocalModelsSettings>>;
    async fn save_settings(&self, settings: &LocalModelsSettings) -> CpResult<()>;
}

pub trait Clock: Send + Sync + 'static {
    /// Unix seconds.
    fn now(&self) -> u64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
    }
}

/// Parses a spec document; None when it is not a live `model` App.
pub fn parse_spec_view(key: &str, revision: u64, value: &Value) -> Option<SpecView> {
    let app_doc = value.get("app_doc")?;
    if app_doc.get("app_type").and_then(Value::as_str) != Some("model") {
        return None;
    }
    let state = value.get("state").cloned().and_then(|s| serde_json::from_value::<ServiceState>(s).ok());
    if state == Some(ServiceState::Deleted) {
        return None;
    }
    let mut segments = key.split('/');
    let (Some("users"), Some(owner), Some("apps"), Some(app_id)) =
        (segments.next(), segments.next(), segments.next(), segments.next())
    else {
        return None;
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or_default().to_string();
    let model = match value.get("model") {
        Some(Value::Null) | None => None,
        Some(section) => match serde_json::from_value::<ModelSpecSection>(section.clone()) {
            Ok(section) => Some(section),
            Err(error) => {
                log::warn!("{key}: unreadable model section: {error}");
                None
            }
        },
    };
    Some(SpecView {
        key: key.to_string(),
        revision,
        app_id: app_id.to_string(),
        owner_user_id: owner.to_string(),
        app_did: text(value.get("app_did")),
        show_name: text(app_doc.get("show_name")),
        version: text(app_doc.get("version")),
        pkg_objid: app_doc
            .get("pkg_list")
            .and_then(|l| l.get(MODEL_SUB_PKG_KEY))
            .and_then(|p| p.get("pkg_objid"))
            .and_then(Value::as_str)
            .map(str::to_string),
        app_index: value.get("app_index").and_then(Value::as_u64).unwrap_or(0) as u16,
        installed_at: 0,
        running: state == Some(ServiceState::Running),
        model,
    })
}

/// Parses one entry of `nodes/<node>/config` `apps`; None unless it is a model App instance.
pub fn parse_instance_view(node_id: &str, app_instance_id: &str, value: &Value) -> Option<InstanceView> {
    let alloc = match value.get("model") {
        Some(Value::Null) | None => return None,
        Some(v) => serde_json::from_value::<ModelInstanceAlloc>(v.clone()).ok(),
    };
    let target = value.get("target_state").cloned().and_then(|s| serde_json::from_value::<ServiceInstanceState>(s).ok());
    let engine_port = value
        .get("service_ports_config")
        .and_then(|p| p.get(MODEL_ENGINE_SERVICE_NAME))
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok());
    Some(InstanceView {
        app_instance_id: app_instance_id.to_string(),
        node_id: value.get("node_id").and_then(Value::as_str).unwrap_or(node_id).to_string(),
        started: target == Some(ServiceInstanceState::Started),
        engine_port,
        alloc,
    })
}

/// The real control plane: system-config with the service's own session.
#[derive(Default)]
pub struct SystemConfigControl {
    /// Spec keys known to belong to other App types (an App never changes type).
    not_models: Mutex<HashSet<String>>,
    /// Spec key → (revision, `installed_at`): the install record is read again only when the spec changed.
    installed: Mutex<HashMap<String, (u64, u64)>>,
}

fn other<E: std::fmt::Display>(e: E) -> CpError {
    CpError::Other(e.to_string())
}

async fn client() -> CpResult<Arc<SystemConfigClient>> {
    get_buckyos_api_runtime().map_err(other)?.get_system_config_client().await.map_err(other)
}

async fn get_optional(client: &SystemConfigClient, key: &str) -> CpResult<Option<(String, u64)>> {
    match client.get(key).await {
        Ok(v) => Ok(Some((v.value, v.version))),
        Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
        Err(e) => Err(other(e)),
    }
}

async fn list_optional(client: &SystemConfigClient, key: &str) -> CpResult<Vec<String>> {
    match client.list(key).await {
        Ok(v) => Ok(v),
        Err(SystemConfigError::KeyNotFound(_)) => Ok(Vec::new()),
        Err(e) => Err(other(e)),
    }
}

async fn get_json<T: serde::de::DeserializeOwned>(client: &SystemConfigClient, key: &str) -> CpResult<Option<T>> {
    match get_optional(client, key).await? {
        Some((raw, _)) => serde_json::from_str(&raw).map(Some).map_err(|e| CpError::Other(format!("{key}: {e}"))),
        None => Ok(None),
    }
}

impl SystemConfigControl {
    async fn read_spec(&self, client: &SystemConfigClient, key: &str) -> CpResult<Option<SpecView>> {
        client.invalidate_cache(key).await;
        let Some((raw, revision)) = get_optional(client, key).await? else {
            return Ok(None);
        };
        let value: Value = serde_json::from_str(&raw).map_err(|e| CpError::Other(format!("{key}: {e}")))?;
        let Some(mut view) = parse_spec_view(key, revision, &value) else {
            if value.pointer("/app_doc/app_type").and_then(Value::as_str) != Some("model") {
                self.not_models.lock().unwrap().insert(key.to_string());
            }
            return Ok(None);
        };
        let cached = self.installed.lock().unwrap().get(key).filter(|(at, _)| *at == revision).map(|(_, installed)| *installed);
        view.installed_at = match cached {
            Some(installed) => installed,
            None => {
                let record_key = format!("users/{}/apps/{}/install_record", view.owner_user_id, view.app_id);
                let installed = match get_optional(client, &record_key).await? {
                    Some((record, _)) => serde_json::from_str::<Value>(&record)
                        .ok()
                        .and_then(|r| r.get("created_at").and_then(Value::as_u64))
                        .unwrap_or(0),
                    None => 0,
                };
                self.installed.lock().unwrap().insert(key.to_string(), (revision, installed));
                installed
            }
        };
        Ok(Some(view))
    }
}

#[async_trait]
impl ControlPlane for SystemConfigControl {
    async fn model_specs(&self) -> CpResult<Vec<SpecView>> {
        let client = client().await?;
        let mut out = Vec::new();
        for user in list_optional(&client, "users").await? {
            for app in list_optional(&client, &format!("users/{user}/apps")).await? {
                let key = format!("users/{user}/apps/{app}/spec");
                if self.not_models.lock().unwrap().contains(&key) {
                    continue;
                }
                if let Some(view) = self.read_spec(&client, &key).await? {
                    out.push(view);
                }
            }
        }
        Ok(out)
    }

    async fn spec(&self, key: &str) -> CpResult<Option<SpecView>> {
        let client = client().await?;
        self.read_spec(&client, key).await
    }

    async fn write_spec(&self, key: &str, revision: u64, running: Option<bool>, model: &ModelSpecSection) -> CpResult<()> {
        let client = client().await?;
        client.invalidate_cache(key).await;
        let Some((raw, current)) = get_optional(&client, key).await? else {
            return Err(CpError::Other(format!("{key} is gone")));
        };
        if current != revision {
            return Err(CpError::Conflict);
        }
        let mut value: Value = serde_json::from_str(&raw).map_err(other)?;
        let object = value.as_object_mut().ok_or_else(|| CpError::Other(format!("{key} is not an object")))?;
        if let Some(running) = running {
            let state = if running { ServiceState::Running } else { ServiceState::Stopped };
            object.insert("state".to_string(), serde_json::to_value(state).map_err(other)?);
        }
        object.insert("model".to_string(), serde_json::to_value(model).map_err(other)?);
        let actions = HashMap::from([(key.to_string(), KVAction::Update(value.to_string()))]);
        // A failed transaction is almost always the revision check: the caller re-reads and retries.
        client.exec_tx(actions, Some((key.to_string(), revision))).await.map(|_| ()).map_err(|e| {
            log::debug!("{key}: write at revision {revision} refused: {e}");
            CpError::Conflict
        })
    }

    async fn instances(&self) -> CpResult<Vec<InstanceView>> {
        let client = client().await?;
        let mut out = Vec::new();
        for node in list_optional(&client, "nodes").await? {
            let Some(config) = get_json::<Value>(&client, &format!("nodes/{node}/config")).await? else {
                continue;
            };
            let Some(apps) = config.get("apps").and_then(Value::as_object) else {
                continue;
            };
            for (instance_id, value) in apps {
                if let Some(view) = parse_instance_view(&node, instance_id, value) {
                    out.push(view);
                }
            }
        }
        Ok(out)
    }

    async fn model_nodes(&self) -> CpResult<Vec<String>> {
        let client = client().await?;
        let mut out = Vec::new();
        for device in list_optional(&client, "devices").await? {
            let Some(info) = get_json::<Value>(&client, &format!("devices/{device}/info")).await? else {
                continue;
            };
            if matches!(info.get("device_type").and_then(Value::as_str), Some("ood") | Some("server")) {
                out.push(device);
            }
        }
        out.sort();
        Ok(out)
    }

    async fn device_state(&self, node_id: &str) -> CpResult<Option<String>> {
        let client = client().await?;
        let info = get_json::<Value>(&client, &format!("devices/{node_id}/info")).await?;
        Ok(info.and_then(|i| i.get("state").and_then(Value::as_str).map(str::to_string)))
    }

    async fn runtime_status(&self, node_id: &str) -> CpResult<Option<ModelRuntimeStatus>> {
        let client = client().await?;
        get_json(&client, &model_runtime_status_key(node_id)).await
    }

    async fn runtime_settings(&self, node_id: &str) -> CpResult<Option<ModelRuntimeSettings>> {
        let client = client().await?;
        let Some((raw, _)) = get_optional(&client, &model_runtime_settings_key(node_id)).await? else {
            return Ok(None);
        };
        ModelRuntimeSettings::parse(node_id, &raw).map(Some).map_err(CpError::Other)
    }

    async fn put_runtime_settings(&self, node_id: &str, settings: &ModelRuntimeSettings, create_only: bool) -> CpResult<()> {
        let client = client().await?;
        let key = model_runtime_settings_key(node_id);
        let raw = serde_json::to_string(settings).map_err(other)?;
        let result = if create_only { client.create(&key, &raw).await } else { client.set(&key, &raw).await };
        result.map(|_| ()).map_err(other)
    }

    async fn model_report(&self, node_id: &str, app_id: &str) -> CpResult<Option<ModelNodeReport>> {
        let client = client().await?;
        get_json(&client, &model_runtime_model_key(node_id, app_id)).await
    }

    async fn stored_package_meta(&self, pkg_objid: &str) -> CpResult<Option<Value>> {
        let obj_id = ObjId::new(pkg_objid).map_err(other)?;
        let store = get_buckyos_api_runtime().map_err(other)?.get_local_named_store().await.map_err(other)?;
        let Ok(raw) = store.get_object(&obj_id).await else {
            return Ok(None);
        };
        let value: Value = serde_json::from_str(&raw).map_err(other)?;
        let (computed, _) = build_named_object_by_json(OBJ_TYPE_PKG, &value);
        if computed != obj_id {
            return Err(CpError::Other(format!("stored PackageMeta {pkg_objid} does not match its id")));
        }
        Ok(Some(value))
    }

    async fn load_settings(&self) -> CpResult<Option<LocalModelsSettings>> {
        let client = client().await?;
        client.invalidate_cache(LOCAL_MODELS_SETTINGS_KEY).await;
        let Some((raw, _)) = get_optional(&client, LOCAL_MODELS_SETTINGS_KEY).await? else {
            return Ok(None);
        };
        LocalModelsSettings::parse(&raw).map(Some).map_err(CpError::Other)
    }

    async fn save_settings(&self, settings: &LocalModelsSettings) -> CpResult<()> {
        let raw = serde_json::to_string(settings).map_err(other)?;
        client().await?.set(LOCAL_MODELS_SETTINGS_KEY, &raw).await.map(|_| ()).map_err(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_model_specs_and_instances() {
        let spec = json!({
            "app_did": "did:bns:qwen3-5-4b-q4-k-m.buckyos",
            "app_index": 3,
            "state": "running",
            "app_doc": {"app_type": "model", "show_name": "Qwen", "version": "1.0.0",
                        "pkg_list": {"model": {"pkg_id": "x", "pkg_objid": "pkg:1234"}}},
        });
        let view = parse_spec_view("users/alice/apps/qwen.buckyos.bns.did/spec", 7, &spec).unwrap();
        assert_eq!(view.owner_user_id, "alice");
        assert_eq!(view.app_id, "qwen.buckyos.bns.did");
        assert_eq!(view.pkg_objid.as_deref(), Some("pkg:1234"));
        assert!(view.running && view.model.is_none());
        assert_eq!(view.app_index, 3);
        let mut deleted = spec.clone();
        deleted["state"] = json!("deleted");
        assert!(parse_spec_view("users/alice/apps/q/spec", 1, &deleted).is_none());
        let mut web = spec;
        web["app_doc"]["app_type"] = json!("web");
        assert!(parse_spec_view("users/alice/apps/q/spec", 1, &web).is_none());

        let inst = json!({"target_state": "started", "node_id": "ood1", "service_ports_config": {"engine": 10056},
                          "model": {"tier": "cpu", "reservations": [{"pool": "mem", "mb": 4000}], "need_mb": 4000, "device": "auto"}});
        let view = parse_instance_view("ood1", "q@alice", &inst).unwrap();
        assert!(view.started);
        assert_eq!(view.engine_port, Some(10056));
        assert_eq!(view.alloc.unwrap().reservations[0].mb, 4000);
        assert!(parse_instance_view("ood1", "web@alice", &json!({"target_state": "started"})).is_none());
    }
}
