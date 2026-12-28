//! Model Apps (`model` type, notepads/local-model-runtime-todo.md §4.3, §4.6).
//!
//! Their AppDocs come from the signed `local-models` config_feed namespace: every valid item is locked into the
//! local name-client locker (resolved like any App DID, anchored) and its PackageMeta is put into the named store,
//! so a plan expands the weight `cydir` at Inspect. Acquire pulls the `cydir` into the weights cache with the
//! resumable `CyfsNdnClient` pull; weights are released when no installed model App uses them any more.

use crate::app_install_engine::{InstallTaskStatus, InstallTaskStore, InstallTaskView, TaskMgrInstallStore};
use buckyos_api::pikg_trust::{PikgTrustBasis, PikgTrustedBy};
use buckyos_api::{
    default_engine_for, deploy_options, engine_desc, estimate_need_mb, fit_class, get_buckyos_api_runtime,
    model_runtime_status_key, model_unsupported_features, pool_caps, weights_dir_name, ActorRef, AppId, AppInstallTaskData, DeployVariant, ListTasksReq,
    LmDeployOption, LmEngineChoice, LmInstalledVariant, LmUnavailable, APP_INSTALL_TASK_SCHEMA_ID, APP_UPDATE_TASK_SCHEMA_ID,
    LocalModelsSettings, LOCAL_MODELS_SETTINGS_KEY, AppDoc, AppServiceSpec, AppType, CreateDelegatedTaskReq, DownloadTaskData, DownloadTaskRequest,
    DownloadTaskResult, InstallError, InstallErrorCode, InstallInspection, InstallPlan, InstallPlanStatus,
    InstallReadiness, InstallRecord, InstallStage, LmNodeFit, ModelInspectInfo, ModelMode, ModelPackageInfo,
    ModelRuntimeStatus, ReadinessState, StorageDomain, TaskDataProgress, CONTROL_PANEL_SERVICE_NAME, DEVICE_AUTO,
    DOWNLOAD_TASK_SCHEMA_ID, DOWNLOAD_TASK_SCHEMA_NOTIFY_VERSION, MODEL_APP_FEED_KIND, MODEL_SUB_PKG_KEY, MODEL_WEIGHTS_CACHE_DIR,
    OBJ_TYPE_APP_DOC,
};
use config_feed::ConfigFeed;
use local_models::feed::{model_apps_from_merged, open_model_app_feed, parse_model_app, ModelAppEntry};
use log::{info, warn};
use name_lib::DID;
use named_store::NamedDataMgr;
use ndn_lib::{build_named_object_by_json, ObjId, OBJ_TYPE_PKG};
use ndn_toolkit::{release_pulled_dir, CyfsNdnClient, DirPullOptions, DirPullProgress, DirPullResult};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

/// The locker scope of the AppDocs this module registers.
pub(crate) const FEED_LOCK_SCOPE: &str = "local-models";
/// The pin the weight pull holds on a `cydir` (released with the weights).
pub(crate) const WEIGHTS_PIN_OWNER: &str = "control-panel/local-models";
const CHUNK_TIMEOUT: Duration = Duration::from_secs(1800);
const REPORT_INTERVAL: Duration = Duration::from_secs(2);
/// Progress of the Acquire stage in the install task display (`stage_progress` of Acquire and Verify).
const ACQUIRE_PERCENT: (f32, f32) = (50.0, 65.0);

// ---------------------------------------------------------------------------
// The feed and the registry
// ---------------------------------------------------------------------------

fn registry() -> &'static RwLock<BTreeMap<String, Arc<ModelAppEntry>>> {
    static REGISTRY: OnceLock<RwLock<BTreeMap<String, Arc<ModelAppEntry>>>> = OnceLock::new();
    REGISTRY.get_or_init(Default::default)
}

fn feed_slot() -> &'static OnceLock<Arc<ConfigFeed>> {
    static FEED: OnceLock<Arc<ConfigFeed>> = OnceLock::new();
    &FEED
}

/// An item counts when it is signed by a publisher the Zone trusts or is the copy built into BuckyOS; this
/// namespace has no local layer.
pub(crate) fn vouched(origin: &str) -> bool {
    origin == "preinstalled" || origin.starts_with("publisher:")
}

/// Opens the `local-models` feed and registers its model Apps; the registration follows every feed update. Called
/// at startup before the install runner resumes tasks. Without the feed the preinstalled model Apps still resolve.
pub(crate) async fn start_model_app_feed() {
    let Some(name_client) = name_client::get_name_client() else {
        warn!("model Apps are not registered: the name client is not initialized");
        return;
    };
    let store = match get_buckyos_api_runtime() {
        Ok(runtime) => runtime.get_local_named_store().await.ok(),
        Err(_) => None,
    };
    let system_config_url = match get_buckyos_api_runtime() {
        Ok(runtime) => runtime.get_system_config_url(),
        Err(error) => {
            warn!("model App feed: no runtime ({error}); using the preinstalled model Apps");
            apply_entries(name_client, store.as_ref(), preinstalled_entries()).await;
            return;
        }
    };
    let data_dir = buckyos_kit::get_buckyos_service_data_dir(CONTROL_PANEL_SERVICE_NAME);
    let root = buckyos_kit::get_buckyos_root_dir();
    match open_model_app_feed(data_dir, &root, &system_config_url).await {
        Ok(feed) => {
            let mut changes = feed.subscribe();
            apply_entries(name_client, store.as_ref(), model_apps_from_merged(&feed.current())).await;
            let watched = feed.clone();
            tokio::spawn(async move {
                while changes.changed().await.is_ok() {
                    let store = match get_buckyos_api_runtime() {
                        Ok(runtime) => runtime.get_local_named_store().await.ok(),
                        Err(_) => None,
                    };
                    apply_entries(name_client, store.as_ref(), model_apps_from_merged(&watched.current())).await;
                    crate::ext_tools_feed::spawn_sync();
                }
            });
            feed.start().await;
            let _ = feed_slot().set(feed);
            crate::ext_tools_feed::spawn_sync();
        }
        Err(error) => {
            warn!("open the local-models feed failed: {error}; using the preinstalled model Apps");
            apply_entries(name_client, store.as_ref(), preinstalled_entries()).await;
        }
    }
}

/// The open `local-models` feed, once `start_model_app_feed` opened it.
pub(crate) fn model_app_feed() -> Option<Arc<ConfigFeed>> {
    feed_slot().get().cloned()
}

fn preinstalled_entries() -> Vec<ModelAppEntry> {
    let items = match local_models::feed::preinstalled_items() {
        Ok(items) => items,
        Err(error) => {
            warn!("preinstalled model Apps are invalid: {error}");
            return Vec::new();
        }
    };
    items
        .iter()
        .filter(|item| item.header.kind == MODEL_APP_FEED_KIND)
        .filter_map(|item| match parse_model_app(&item.content) {
            Ok(mut entry) => {
                entry.origin = "preinstalled".to_string();
                Some(entry)
            }
            Err(error) => {
                warn!("preinstalled model App `{}` skipped: {error}", item.header.id);
                None
            }
        })
        .collect()
}

/// Makes `entries` the registered model Apps: locks each AppDoc, unlocks the ones gone, stores the PackageMetas.
pub(crate) async fn apply_entries(
    name_client: &name_client::NameClient,
    store: Option<&NamedDataMgr>,
    entries: Vec<ModelAppEntry>,
) {
    let mut next = BTreeMap::new();
    for entry in entries {
        if !vouched(&entry.origin) {
            warn!("model App `{}` from `{}` is not vouched for; skipped", entry.app_did.to_string(), entry.origin);
            continue;
        }
        next.insert(entry.app_did.to_string(), Arc::new(entry));
    }
    let removed: Vec<String> = {
        let mut registry = registry().write().unwrap();
        let removed = registry.keys().filter(|did| !next.contains_key(*did)).cloned().collect();
        *registry = next.clone();
        removed
    };
    for entry in next.values() {
        crate::app_installer::lock_app_doc(name_client, &entry.app_did, entry.item.app_doc.clone(), FEED_LOCK_SCOPE);
    }
    for did in removed {
        if let Ok(did) = DID::from_str(&did) {
            crate::app_installer::unlock_app_doc(name_client, &did);
        }
    }
    if let Some(store) = store {
        for entry in next.values() {
            if let Err(error) = put_package_meta(store, entry).await {
                warn!("store the PackageMeta of `{}` failed: {error}", entry.app_did.to_string());
            }
        }
    }
    info!("{} model Apps registered from the local-models feed", next.len());
}

async fn put_package_meta(store: &NamedDataMgr, entry: &ModelAppEntry) -> Result<(), String> {
    if store.is_object_exist(&entry.package_meta_id).await.unwrap_or(false) {
        return Ok(());
    }
    let (id, text) = build_named_object_by_json(OBJ_TYPE_PKG, &entry.item.package_meta);
    store.put_object(&id, &text).await.map_err(|error| error.to_string())
}

pub(crate) fn lookup(app_did: &DID) -> Option<Arc<ModelAppEntry>> {
    registry().read().unwrap().get(&app_did.to_string()).cloned()
}

/// Who vouched for this AppDoc, when it is the one the `local-models` feed carries.
pub(crate) fn feed_trusted_by(app_did: &DID, app_doc_object_id: &ObjId) -> Option<PikgTrustedBy> {
    let entry = lookup(app_did).filter(|entry| entry.app_doc_object_id == *app_doc_object_id)?;
    Some(PikgTrustedBy {
        via: PikgTrustBasis::ConfigFeed,
        publisher: entry.origin.strip_prefix("publisher:").unwrap_or(&entry.origin).to_string(),
        kid: None,
        origin: None,
        trust: None,
        domain: Some(FEED_LOCK_SCOPE.to_string()),
    })
}

/// Puts the PackageMeta of a model App's weights into the named store before planning, from the registered item.
pub(crate) async fn ensure_package_meta(app_doc: &AppDoc) -> Result<(), InstallError> {
    if app_doc.get_app_type() != AppType::Model {
        return Ok(());
    }
    let Some(meta_id) = app_doc.pkg_list.get(MODEL_SUB_PKG_KEY).and_then(|desc| desc.pkg_objid.clone()) else {
        return Ok(());
    };
    let Some(entry) = lookup(app_doc.app_did()).filter(|entry| entry.package_meta_id == meta_id) else {
        return Ok(());
    };
    let store = runtime_store(InstallStage::Inspect).await?;
    put_package_meta(&store, &entry).await.map_err(|error| {
        InstallError::new(
            InstallStage::Inspect,
            InstallErrorCode::AcquisitionFailed,
            true,
            format!("store the weights PackageMeta failed: {error}"),
        )
    })
}

async fn runtime_store(stage: InstallStage) -> Result<NamedDataMgr, InstallError> {
    let runtime = get_buckyos_api_runtime()
        .map_err(|error| InstallError::new(stage, InstallErrorCode::Internal, true, error.to_string()))?;
    runtime
        .get_local_named_store()
        .await
        .map_err(|error| InstallError::new(stage, InstallErrorCode::Internal, true, error.to_string()))
}

// ---------------------------------------------------------------------------
// Inspect
// ---------------------------------------------------------------------------

/// The weights of a plan: the `dir` payload of its `model` sub-package and the `model` section of its PackageMeta.
pub(crate) struct PlanWeights {
    pub content: String,
    pub size: u64,
    pub model: ModelPackageInfo,
}

pub(crate) async fn plan_weights(store: &NamedDataMgr, plan: &InstallPlan) -> Option<PlanWeights> {
    let planned = plan.required_contents.iter().find(|content| {
        content.sub_pkg_name.as_deref() == Some(MODEL_SUB_PKG_KEY) && content.format.as_deref() == Some("dir")
    })?;
    let meta = read_json(store, planned.package_meta_id.as_ref()?).await?;
    let model = serde_json::from_value(meta.get("model")?.clone()).ok()?;
    Some(PlanWeights {
        content: planned.content_id.clone(),
        size: planned.size.unwrap_or(0),
        model,
    })
}

async fn read_json(store: &NamedDataMgr, id: &ObjId) -> Option<Value> {
    let text = store.get_object(id).await.ok()?;
    serde_json::from_str(&text).ok()
}

pub(crate) fn weights_root() -> PathBuf {
    buckyos_kit::get_buckyos_root_dir().join(MODEL_WEIGHTS_CACHE_DIR)
}

pub(crate) fn weights_dir_in(root: &Path, content: &str) -> PathBuf {
    root.join(weights_dir_name(content))
}

/// Free bytes of the filesystem `path` is (or would be) on.
pub(crate) fn disk_free_bytes(path: &Path) -> Option<u64> {
    let mut existing = path.to_path_buf();
    while !existing.exists() {
        existing = existing.parent()?.to_path_buf();
    }
    let existing = existing.canonicalize().ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .iter()
        .filter(|disk| existing.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(|disk| disk.available_space())
}

/// Bytes the files under `dir` take already (a running pull preallocates its `.part` files).
fn bytes_on_disk(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => bytes_on_disk(&entry.path()),
            Ok(_) => entry.metadata().map(|meta| meta.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

/// The model part of `apps.inspect` (§4.6 "资源够不够"). `download_bytes`: what is not on the disk yet, the number
/// the disk check uses.
pub(crate) fn inspect_info(
    weights: &PlanWeights,
    disk_free_bytes: Option<u64>,
    nodes: &[(String, ModelRuntimeStatus)],
    download_bytes: u64,
) -> ModelInspectInfo {
    let need_mb = estimate_need_mb(weights.model.mem_mb.as_ref(), weights.size, weights.model.defaults.ctx_size);
    ModelInspectInfo {
        size_bytes: weights.size,
        download_bytes,
        engine: None,
        disk_free_bytes,
        catalog: weights.model.catalog.clone(),
        variant: weights.model.variant.clone(),
        defaults: None,
        license: weights.model.license.clone(),
        need_mb,
        fits: nodes
            .iter()
            .filter(|(_, status)| status.enabled)
            .map(|(node_id, status)| LmNodeFit {
                node_id: node_id.clone(),
                fit: fit_class(&pool_caps(status), need_mb, DEVICE_AUTO),
                need_mb,
            })
            .collect(),
        no_engine: Vec::new(),
        variant_installed: None,
    }
}

/// Every engine × node option of one model App (variant), on the nodes that reported model hardware.
pub(crate) fn variant_options(
    app_did: &str,
    app_id: &str,
    weights: &PlanWeights,
    need_mb: u64,
    nodes: &[(String, ModelRuntimeStatus)],
) -> Vec<LmDeployOption> {
    let model = &weights.model;
    let variant = DeployVariant {
        app_did: app_did.to_string(),
        app_id: app_id.to_string(),
        variant: model.variant.clone(),
        format: model.format.clone(),
        mode: model.mode,
        size_bytes: weights.size,
        need_mb,
    };
    let nodes: Vec<(String, Option<ModelRuntimeStatus>)> =
        nodes.iter().map(|(node, status)| (node.clone(), Some(status.clone()))).collect();
    deploy_options(std::slice::from_ref(&variant), &nodes, false)
}

/// The engine the install dialog shows: the one chosen in the model page (`deploy.prepare` wrote it into the
/// `local-models` settings) if it can run these weights, else the one `local-models` will pick (§4.8).
pub(crate) fn engine_choice(
    app_did: &str,
    weights: &PlanWeights,
    chosen: Option<&str>,
    options: &[LmDeployOption],
) -> Option<LmEngineChoice> {
    let model = &weights.model;
    let chosen = chosen.and_then(engine_desc).filter(|e| !e.test_only && e.serves(&model.format, model.mode));
    let (engine, was_chosen) = match chosen {
        Some(engine) => (engine.id.to_string(), true),
        None => (default_engine_for(options, app_did, &model.format, model.mode)?, false),
    };
    let desc = engine_desc(&engine)?;
    let backend = options.iter().filter(|o| o.engine == engine).find(|o| o.available).and_then(|o| o.backend.clone());
    Some(LmEngineChoice {
        engine,
        display_name: desc.display_name.to_string(),
        backend,
        unsupported_features: Vec::new(),
        chosen: was_chosen,
    })
}

fn add_chat_preview(info: &mut ModelInspectInfo, model: &ModelPackageInfo, inspect_only: bool) {
    if !inspect_only || model.mode != ModelMode::Chat {
        return;
    }
    info.defaults = Some(model.defaults);
    if let Some(choice) = &mut info.engine {
        if let Some(engine) = engine_desc(&choice.engine) {
            choice.unsupported_features = model_unsupported_features(engine, &model.format, model.mode, &model.files);
        }
    }
}

/// The options of a variant when no engine can run it on any node and that is certain: every option is unavailable for
/// a reason the node will not outgrow by itself (not `not_detected`, not the administrator's `node_disabled`).
pub(crate) fn no_engine(options: &[LmDeployOption]) -> Option<Vec<LmDeployOption>> {
    let transient = |o: &LmDeployOption| matches!(o.unavailable, Some(LmUnavailable::NotDetected | LmUnavailable::NodeDisabled));
    if options.is_empty() || options.iter().any(|o| o.available || transient(o)) {
        return None;
    }
    Some(options.to_vec())
}

/// The `no_engine` blocker: each engine and node with its reason.
pub(crate) fn no_engine_issue(unavailable: &[LmDeployOption]) -> String {
    let reasons: Vec<String> = unavailable
        .iter()
        .map(|o| {
            let reason = o
                .unavailable
                .and_then(|u| serde_json::to_value(u).ok())
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "unavailable".to_string());
            let reason = match (&o.requires, &o.detail) {
                (Some(requires), _) => format!("{reason} {requires}"),
                (None, Some(detail)) => format!("{reason}: {detail}"),
                (None, None) => reason,
            };
            format!("{} on {}: {reason}", o.engine, o.node_id)
        })
        .collect();
    format!("no engine can run this model on any device of this Zone: {} (no_engine)", reasons.join(", "))
}

/// A model App installed in the Zone, as the one-variant-per-model check sees it.
#[derive(Clone, Debug)]
pub(crate) struct InstalledVariant {
    pub app_did: String,
    pub app_id: String,
    pub catalog_id: String,
    pub variant: String,
}

/// P6: one variant of a catalog model per Zone. AICC matches a local model by its served name, and only the first
/// variant is served under the catalog id; another AppId of the same catalog model is refused (an upgrade of the
/// installed one is not).
pub(crate) fn other_variant(catalog_id: &str, app_did: &str, installed: &[InstalledVariant]) -> Option<LmInstalledVariant> {
    let other = installed.iter().find(|v| v.catalog_id == catalog_id && v.app_did != app_did)?;
    Some(LmInstalledVariant { catalog_id: other.catalog_id.clone(), app_id: other.app_id.clone(), variant: other.variant.clone() })
}

/// Owner 12-04 (TODO §7.1 item 1): the Control Panel downloads the weights into its own node's named store and a node
/// deploys only from its own, while model Apps run only on the node `local-models` runs on. Where those are two nodes
/// local models are not supported yet (0.8.0), so the install is refused before anything is downloaded.
pub(crate) fn other_node_issue(this_node: &str, models_node: Option<&str>) -> Option<String> {
    let models_node = models_node.filter(|node| *node != this_node)?;
    Some(format!(
        "local models run on {models_node}, where local-models runs, but their weights would be downloaded to \
         {this_node}, where the Control Panel runs; local models are not supported yet in a Zone where these are two \
         nodes (local_models_on_another_node)"
    ))
}

/// The node model Apps run on: the first node (by id) whose config holds the `local-models` kernel service, as the
/// scheduler picks it.
async fn local_models_node() -> Option<String> {
    let runtime = get_buckyos_api_runtime().ok()?;
    let client = runtime.get_system_config_client().await.ok()?;
    let mut nodes = client.list("nodes").await.ok()?;
    nodes.sort();
    for node in nodes {
        let Ok(value) = client.get(&buckyos_api::node_config_key(&node)).await else {
            continue;
        };
        let holds = serde_json::from_str::<serde_json::Value>(&value.value)
            .ok()
            .is_some_and(|config| config.get("kernel").and_then(|kernel| kernel.get(buckyos_api::LOCAL_MODELS_UNIQUE_ID)).is_some());
        if holds {
            return Some(node);
        }
    }
    None
}

/// The `model_variant_installed` blocker.
pub(crate) fn variant_installed_issue(other: &LmInstalledVariant) -> String {
    format!(
        "{} is installed already as {} (variant {}): one variant of a model per Zone; uninstall it first \
         (model_variant_installed)",
        other.catalog_id, other.app_id, other.variant
    )
}

fn block(status: &mut InstallPlanStatus, issue: String) {
    status.target_issues.push(issue);
    status.readiness.target = ReadinessState::NotReady;
    if status.readiness.install != InstallReadiness::IdentityRevoked {
        status.readiness.install = InstallReadiness::UnsupportedTarget;
    }
}

/// Puts `info` into the plan status: not enough disk for the bytes still to download, and each of `blockers`, block
/// the installation; no node with enough memory is a warning only (P4).
pub(crate) fn apply_inspect_info(status: &mut InstallPlanStatus, info: ModelInspectInfo, blockers: Vec<String>) {
    let missing_bytes = info.download_bytes;
    if let Some(free) = info.disk_free_bytes.filter(|free| missing_bytes > *free) {
        block(
            status,
            format!(
                "not enough disk space for the model weights: {} to download, {} free (disk_full)",
                crate::download_mgr::format_bytes(missing_bytes),
                crate::download_mgr::format_bytes(free)
            ),
        );
    }
    for issue in blockers {
        block(status, issue);
    }
    if !info.fits.is_empty() && info.fits.iter().all(|fit| fit.fit == buckyos_api::FitClass::NoFit) {
        status.warnings.push(format!(
            "no device of this Zone has enough memory to run this model (about {} MiB): it can be installed, but \
             will not start until memory is freed or added (model_no_fit)",
            info.need_mb
        ));
    }
    status.model = Some(info);
}

async fn node_runtime_statuses() -> Vec<(String, ModelRuntimeStatus)> {
    let Ok(runtime) = get_buckyos_api_runtime() else {
        return Vec::new();
    };
    let Ok(client) = runtime.get_system_config_client().await else {
        return Vec::new();
    };
    let mut nodes = client.list("nodes").await.unwrap_or_default();
    nodes.sort();
    let mut statuses = Vec::new();
    for node in nodes {
        let Ok(value) = client.get(&model_runtime_status_key(&node)).await else {
            continue;
        };
        match serde_json::from_str::<ModelRuntimeStatus>(&value.value) {
            Ok(status) => statuses.push((node, status)),
            Err(error) => warn!("nodes/{node}/model_runtime/status is invalid: {error}"),
        }
    }
    statuses
}

/// Adds the model information to an inspection of a model App.
pub(crate) async fn complete_inspection(inspection: &mut InstallInspection, inspect_only: bool) {
    if inspection.plan.app_doc.get_app_type() != AppType::Model {
        return;
    }
    let Ok(store) = runtime_store(InstallStage::Inspect).await else {
        return;
    };
    let Some(weights) = plan_weights(&store, &inspection.plan).await else {
        return;
    };
    let missing = inspection
        .status
        .contents
        .iter()
        .any(|content| content.content_id == weights.content && content.location == buckyos_api::ContentLocation::Missing);
    let dir = weights_dir_in(&weights_root(), &weights.content);
    let missing_bytes = if missing { weights.size.saturating_sub(bytes_on_disk(&dir)) } else { 0 };
    let nodes = node_runtime_statuses().await;
    let mut info = inspect_info(&weights, disk_free_bytes(&weights_root()), &nodes, missing_bytes);
    let app_did = inspection.plan.app_doc.app_did().to_string();
    let mut blockers = Vec::new();
    let this_node = get_buckyos_api_runtime().ok().and_then(|runtime| runtime.device_config.as_ref().map(|device| device.name.clone()));
    if let Some(this_node) = this_node {
        if let Some(issue) = other_node_issue(&this_node, local_models_node().await.as_deref()) {
            blockers.push(issue);
        }
    }
    if let Ok(app_id) = AppId::from_app_did(inspection.plan.app_doc.app_did()) {
        let options = variant_options(&app_did, app_id.as_str(), &weights, info.need_mb, &nodes);
        let settings = local_models_settings().await;
        let chosen = settings.as_ref().and_then(|s| s.models.get(app_id.as_str())).and_then(|m| m.engine.as_deref());
        info.engine = engine_choice(&app_did, &weights, chosen, &options);
        if let Some(unavailable) = no_engine(&options) {
            blockers.push(no_engine_issue(&unavailable));
            info.no_engine = unavailable;
        }
    }
    match installed_variants(&store).await {
        Ok(installed) => {
            if let Some(other) = other_variant(&weights.model.catalog.id, &app_did, &installed) {
                blockers.push(variant_installed_issue(&other));
                info.variant_installed = Some(other);
            }
        }
        Err(error) => warn!("inspect {app_did}: can not list the installed model Apps: {error}"),
    }
    add_chat_preview(&mut info, &weights.model, inspect_only);
    apply_inspect_info(&mut inspection.status, info, blockers);
}

async fn local_models_settings() -> Option<LocalModelsSettings> {
    let runtime = get_buckyos_api_runtime().ok()?;
    let client = runtime.get_system_config_client().await.ok()?;
    let value = client.get(LOCAL_MODELS_SETTINGS_KEY).await.ok()?;
    LocalModelsSettings::parse(&value.value).map_err(|error| warn!("{error}")).ok()
}

// ---------------------------------------------------------------------------
// Acquire: the weight pull
// ---------------------------------------------------------------------------

fn running_pulls() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static PULLS: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    PULLS.get_or_init(Default::default)
}

fn pulling_contents() -> &'static Mutex<HashSet<String>> {
    static CONTENTS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    CONTENTS.get_or_init(Default::default)
}

fn weights_download_tasks() -> &'static Mutex<HashSet<String>> {
    static TASKS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    TASKS.get_or_init(Default::default)
}

/// A `download/v1` task this process runs for a weight pull (the startup sweep leaves it alone).
pub(crate) fn is_weights_download_task(task_id: &str) -> bool {
    weights_download_tasks().lock().unwrap().contains(task_id)
}

/// Stops the weight pull of an install task (its cancellation).
pub(crate) fn abort_pull(install_task_id: &str) {
    if let Some(flag) = running_pulls().lock().unwrap().get(install_task_id) {
        flag.store(true, Ordering::Relaxed);
    }
}

/// Drops the bookkeeping of one running pull whatever way it ends.
struct PullGuard {
    install_task_id: String,
    content: String,
}

impl Drop for PullGuard {
    fn drop(&mut self) {
        running_pulls().lock().unwrap().remove(&self.install_task_id);
        pulling_contents().lock().unwrap().remove(&self.content);
    }
}

/// `<prefix>` of a sub-package `source_url` `<prefix>/<PackageMeta id>`: every object and chunk of the App is there.
pub(crate) fn weights_base_url(sources: &[String], package_meta_id: &ObjId) -> Option<String> {
    let meta = package_meta_id.to_string();
    sources.iter().find_map(|source| {
        let url = source.split(['?', '#']).next()?.trim_end_matches('/');
        let (prefix, last) = url.rsplit_once('/')?;
        (last == meta && (prefix.starts_with("https://") || prefix.starts_with("http://")))
            .then(|| prefix.to_string())
    })
}

/// Pulls `dir_id` from `base_url` into `target_dir`, registers it in `store` and pins it (the weights pull without
/// task bookkeeping). Runs on the NDN worker; the request carries no Zone credential.
pub(crate) async fn pull_weights_into(
    store: NamedDataMgr,
    base_url: String,
    dir_id: ObjId,
    target_dir: PathBuf,
    options: DirPullOptions,
) -> Result<DirPullResult, String> {
    crate::ndn_download::run_on_ndn_worker(move || async move {
        let client = CyfsNdnClient::builder().build().map_err(|error| error.to_string())?;
        client
            .pull_dir_resumable(&base_url, &dir_id, &target_dir, &store, options)
            .await
            .map_err(|error| error.to_string())
    })
    .await?
}

pub(crate) struct WeightsPull<'a> {
    pub install_task_id: &'a str,
    pub creator_user_id: &'a str,
    pub creator_app_id: &'a str,
    pub show_name: &'a str,
    pub content_id: &'a str,
    pub size: u64,
    pub package_meta_id: &'a ObjId,
    pub sources: &'a [String],
}

fn acquire_error(retryable: bool, message: impl Into<String>) -> InstallError {
    InstallError::new(InstallStage::Acquire, InstallErrorCode::AcquisitionFailed, retryable, message)
}

/// The Acquire stage for a model App's weights: disk check, pull with progress (install task display and a tray
/// `download/v1` task), cancellation by the install task or the download task, resume by calling again.
pub(crate) async fn pull_weights(request: WeightsPull<'_>) -> Result<(), InstallError> {
    let dir_id = ObjId::new(request.content_id)
        .ok()
        .filter(|id| id.is_dir_object())
        .ok_or_else(|| acquire_error(false, format!("`{}` is not a cydir", request.content_id)))?;
    let base_url = weights_base_url(request.sources, request.package_meta_id).ok_or_else(|| {
        acquire_error(false, "the model App has no source_url `<prefix>/<PackageMeta id>` to download its weights from")
    })?;
    let root = weights_root();
    let target_dir = weights_dir_in(&root, request.content_id);
    let missing = request.size.saturating_sub(bytes_on_disk(&target_dir));
    if let Some(free) = disk_free_bytes(&root).filter(|free| missing > *free) {
        return Err(acquire_error(
            true,
            format!(
                "not enough disk space for the model weights: {} to download, {} free",
                crate::download_mgr::format_bytes(missing),
                crate::download_mgr::format_bytes(free)
            ),
        ));
    }
    let store = runtime_store(InstallStage::Acquire).await?;

    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut pulls = running_pulls().lock().unwrap();
        if pulls.contains_key(request.install_task_id) {
            return Err(acquire_error(true, "the weights of this installation are already being downloaded"));
        }
        pulls.insert(request.install_task_id.to_string(), cancel.clone());
        pulling_contents().lock().unwrap().insert(request.content_id.to_string());
    }
    let guard = PullGuard {
        install_task_id: request.install_task_id.to_string(),
        content: request.content_id.to_string(),
    };

    let tracker = Arc::new(Mutex::new(DirPullProgress { total_bytes: request.size, ..Default::default() }));
    let reporter = ProgressReporter::start(&request, tracker.clone(), cancel.clone()).await;
    let options = DirPullOptions {
        chunk_timeout: CHUNK_TIMEOUT,
        pin_owner: Some(WEIGHTS_PIN_OWNER.to_string()),
        cancel: Some(cancel.clone()),
        progress: Some(Arc::new(move |progress: DirPullProgress| {
            *tracker.lock().unwrap() = progress;
        })),
        ..Default::default()
    };
    info!(
        "install task {}: pulling model weights {} ({} bytes)",
        request.install_task_id, request.content_id, request.size
    );
    let result = pull_weights_into(store, base_url, dir_id, target_dir, options).await;
    let canceled = cancel.load(Ordering::Relaxed);
    reporter.finish(&result, canceled).await;
    match result {
        Ok(pulled) => {
            info!(
                "install task {}: model weights {} complete ({} bytes reused)",
                request.install_task_id, request.content_id, pulled.reused_bytes
            );
            Ok(())
        }
        Err(_) if canceled => {
            drop(guard);
            release_weights_unless_used(request.content_id).await;
            Err(InstallError::new(
                InstallStage::Acquire,
                InstallErrorCode::Canceled,
                false,
                "the weights download was canceled",
            ))
        }
        Err(error) => Err(acquire_error(true, format!("download the model weights failed: {error}"))),
    }
}

/// Writes pull progress to the install task display and the tray download task; turns a cancel request on either
/// task into the pull's cancel flag.
struct ProgressReporter {
    stop: tokio::sync::watch::Sender<bool>,
    handle: tokio::task::JoinHandle<()>,
    download_task: Option<String>,
}

impl ProgressReporter {
    async fn start(request: &WeightsPull<'_>, tracker: Arc<Mutex<DirPullProgress>>, cancel: Arc<AtomicBool>) -> Self {
        let download_task = create_download_task(request).await;
        let (stop, mut stopped) = tokio::sync::watch::channel(false);
        let install_task = request.install_task_id.to_string();
        let child = download_task.clone();
        let handle = tokio::spawn(async move {
            let client = match get_buckyos_api_runtime() {
                Ok(runtime) => runtime.get_task_mgr_client().await.ok(),
                Err(_) => None,
            };
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(REPORT_INTERVAL) => {}
                    _ = stopped.changed() => return,
                }
                let progress = tracker.lock().unwrap().clone();
                let Some(client) = client.as_ref() else {
                    continue;
                };
                if let Ok(task) = client.get_task(&install_task).await {
                    if task.phase.is_terminal() || crate::download_mgr::cancel_requested(&task) {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
                // a cancellation writes the install task now: leave it the revision
                if cancel.load(Ordering::Relaxed) {
                    continue;
                }
                let (percent, message) = display_of(&progress);
                let _ = TaskMgrInstallStore
                    .set_status(&install_task, InstallTaskStatus::Running, Some(percent), Some(message.clone()))
                    .await;
                if let Some(child) = child.as_deref() {
                    let value = serde_json::to_value(TaskDataProgress::with_bytes(
                        progress.done_bytes,
                        Some(progress.total_bytes),
                    ))
                    .ok();
                    match client.runner_progress(child, value, Some(message)).await {
                        Ok(task) if crate::download_mgr::cancel_requested(&task) => {
                            cancel.store(true, Ordering::Relaxed)
                        }
                        Ok(task) if task.phase.is_terminal() => cancel.store(true, Ordering::Relaxed),
                        _ => {}
                    }
                }
            }
        });
        Self { stop, handle, download_task }
    }

    async fn finish(self, result: &Result<DirPullResult, String>, canceled: bool) {
        let _ = self.stop.send(true);
        let _ = self.handle.await;
        let Some(task_id) = self.download_task else {
            return;
        };
        weights_download_tasks().lock().unwrap().remove(&task_id);
        let Ok(client) = (match get_buckyos_api_runtime() {
            Ok(runtime) => runtime.get_task_mgr_client().await.map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        }) else {
            return;
        };
        let ended = match result {
            Ok(pulled) => {
                let value = serde_json::to_value(DownloadTaskResult {
                    state: Some("completed".to_string()),
                    downloaded_bytes: Some(pulled.total_bytes),
                    total_bytes: Some(pulled.total_bytes),
                    completed_at: Some(buckyos_kit::buckyos_get_unix_timestamp()),
                    ..Default::default()
                })
                .unwrap_or(Value::Null);
                client.runner_complete(&task_id, value).await.map(|_| ())
            }
            Err(_) if canceled => match client.get_task(&task_id).await {
                Ok(task) if crate::download_mgr::cancel_requested(&task) => client
                    .ack_control(buckyos_api::AckControlReq {
                        envelope: crate::download_mgr::envelope(&task),
                        request_id: task.pending_control.as_ref().unwrap().request_id.clone(),
                        applied: true,
                        reject_reason: None,
                    })
                    .await
                    .map(|_| ()),
                _ => client
                    .runner_fail(&task_id, "install_canceled", "The installation was canceled.", None)
                    .await
                    .map(|_| ()),
            },
            Err(error) => client.runner_fail(&task_id, "download_failed", error.clone(), None).await.map(|_| ()),
        };
        if let Err(error) = ended {
            warn!("end the weights download task {task_id} failed: {error}");
        }
    }
}

fn display_of(progress: &DirPullProgress) -> (f32, String) {
    let total = progress.total_bytes.max(1);
    let ratio = (progress.done_bytes.min(total) as f32) / (total as f32);
    let (from, to) = ACQUIRE_PERCENT;
    (
        from + (to - from) * ratio,
        format!(
            "Downloading model weights: {} / {}",
            crate::download_mgr::format_bytes(progress.done_bytes),
            crate::download_mgr::format_bytes(progress.total_bytes)
        ),
    )
}

/// The tray entry of a weight pull: a `download/v1` task on behalf of whoever started the installation. Without it
/// the pull still runs (the install task shows the progress).
async fn create_download_task(request: &WeightsPull<'_>) -> Option<String> {
    let client = get_buckyos_api_runtime().ok()?.get_task_mgr_client().await.ok()?;
    let mut input = DownloadTaskData {
        request: DownloadTaskRequest {
            download_url: None,
            urls: Vec::new(),
            objid: Some(request.content_id.to_string()),
            resolved_objid: None,
            options: None,
        },
        progress: None,
        result: None,
        extra: Default::default(),
    };
    input.extra.insert("install_task_id".to_string(), Value::String(request.install_task_id.to_string()));
    let create = CreateDelegatedTaskReq {
        task_id: None,
        name: format!("Download {}", request.show_name),
        schema_id: DOWNLOAD_TASK_SCHEMA_ID.to_string(),
        schema_version: Some(DOWNLOAD_TASK_SCHEMA_NOTIFY_VERSION),
        input: serde_json::to_value(&input).ok()?,
        creator: ActorRef::new(request.creator_user_id.to_string(), request.creator_app_id.to_string()),
        runner_app_instance_id: None,
        parent_id: None,
        child_control_policy: None,
        policy_preset: None,
        permission_boundary: false,
        storage_domain: Some(StorageDomain::User),
        idempotency_key: format!("model-weights/{}/{}", request.install_task_id, uuid::Uuid::new_v4().simple()),
        retry_of: None,
        supersedes: None,
        message: None,
    };
    let task = match crate::download_mgr::create_notify_download_task(&client, create).await {
        Ok(task) => task,
        Err(error) => {
            warn!("create the tray task of a weights download failed: {error}");
            return None;
        }
    };
    weights_download_tasks().lock().unwrap().insert(task.task_id.clone());
    if let Err(error) = client.runner_start(&task.task_id).await {
        warn!("start the weights download task {} failed: {error}", task.task_id);
    }
    Some(task.task_id)
}

// ---------------------------------------------------------------------------
// Release (upgrade with other weights, uninstall)
// ---------------------------------------------------------------------------

/// The weights a spec's AppDoc installs (from its PackageMeta), else what `local-models` wrote into it.
async fn spec_weights(store: &NamedDataMgr, spec: &AppServiceSpec) -> Option<String> {
    if let Some(content) = app_doc_weights(store, &spec.app_doc).await {
        return Some(content);
    }
    spec.model.as_ref().map(|model| model.content.clone())
}

async fn app_doc_weights(store: &NamedDataMgr, app_doc: &AppDoc) -> Option<String> {
    let meta_id = app_doc.pkg_list.get(MODEL_SUB_PKG_KEY)?.pkg_objid.clone()?;
    let meta = read_json(store, &meta_id).await?;
    meta.get("content")?.as_str().map(str::to_string)
}

/// Every installed model App spec (any user).
async fn installed_model_specs() -> Result<Vec<AppServiceSpec>, String> {
    let client = get_buckyos_api_runtime()
        .map_err(|error| error.to_string())?
        .get_system_config_client()
        .await
        .map_err(|error| error.to_string())?;
    let mut specs = Vec::new();
    for user in client.list("users").await.map_err(|error| error.to_string())? {
        let apps = match client.list(&format!("users/{user}/apps")).await {
            Ok(apps) => apps,
            Err(_) => continue,
        };
        for app in apps {
            let Ok(value) = client.get(&format!("users/{user}/apps/{app}/spec")).await else {
                continue;
            };
            let Ok(spec) = serde_json::from_str::<AppServiceSpec>(&value.value) else {
                continue;
            };
            if spec.app_doc.get_app_type() == AppType::Model && spec.is_installed() {
                specs.push(spec);
            }
        }
    }
    Ok(specs)
}

/// Every `cydir` an installed model App (any user) uses.
async fn installed_weights(store: &NamedDataMgr) -> Result<HashSet<String>, String> {
    let mut used = HashSet::new();
    for spec in installed_model_specs().await? {
        if let Some(content) = spec_weights(store, &spec).await {
            used.insert(content);
        }
    }
    Ok(used)
}

/// The installed model Apps with their catalog model: what `local-models` wrote into the spec, else the AppDoc's
/// PackageMeta.
async fn installed_variants(store: &NamedDataMgr) -> Result<Vec<InstalledVariant>, String> {
    let mut installed = Vec::new();
    for spec in installed_model_specs().await? {
        let known = match &spec.model {
            Some(model) => Some((model.catalog.id.clone(), model.variant.clone())),
            None => app_doc_model(store, &spec.app_doc).await.map(|model| (model.catalog.id, model.variant)),
        };
        if let Some((catalog_id, variant)) = known {
            installed.push(InstalledVariant {
                app_did: spec.app_did.to_string(),
                app_id: spec.app_id().to_string(),
                catalog_id,
                variant,
            });
        }
    }
    Ok(installed)
}

async fn app_doc_model(store: &NamedDataMgr, app_doc: &AppDoc) -> Option<ModelPackageInfo> {
    let meta_id = app_doc.pkg_list.get(MODEL_SUB_PKG_KEY)?.pkg_objid.clone()?;
    let meta = read_json(store, &meta_id).await?;
    serde_json::from_value(meta.get("model")?.clone()).ok()
}

/// Removes the weights `content` (files, Local Links, stored objects, pin) unless an installed model App or a
/// running pull uses them. True when they went.
pub(crate) async fn release_weights_unless_used(content: &str) -> bool {
    let store = match runtime_store(InstallStage::Activate).await {
        Ok(store) => store,
        Err(error) => {
            warn!("release model weights {content}: {}", error.message);
            return false;
        }
    };
    let used = match installed_weights(&store).await {
        Ok(used) => used,
        Err(error) => {
            warn!("release model weights {content}: can not list the installed model Apps: {error}");
            return false;
        }
    };
    match release_weights_if_unused(store, &weights_root(), content, &used).await {
        Ok(released) => {
            if released {
                info!("model weights {content} released");
            }
            released
        }
        Err(error) => {
            warn!("release model weights {content} failed: {error}");
            false
        }
    }
}

/// Removes the weights `content` from `root` unless a running pull or `used` holds them.
async fn release_weights_if_unused(
    store: NamedDataMgr,
    root: &Path,
    content: &str,
    used: &HashSet<String>,
) -> Result<bool, String> {
    if pulling_contents().lock().unwrap().contains(content) || used.contains(content) {
        return Ok(false);
    }
    release_weights(store, content, root).await?;
    Ok(true)
}

/// The weights of a model App plan, released unless used: a canceled or abandoned installation.
pub(crate) async fn release_plan_weights(plan: &InstallPlan) -> bool {
    if plan.app_doc.get_app_type() != AppType::Model {
        return false;
    }
    let Ok(store) = runtime_store(InstallStage::Activate).await else {
        return false;
    };
    match plan_weights(&store, plan).await {
        Some(weights) => release_weights_unless_used(&weights.content).await,
        None => false,
    }
}

pub(crate) async fn release_weights(store: NamedDataMgr, content: &str, root: &Path) -> Result<(), String> {
    let dir_id = ObjId::new(content).map_err(|error| error.to_string())?;
    let target_dir = weights_dir_in(root, content);
    crate::ndn_download::run_on_ndn_worker(move || async move {
        release_pulled_dir(&store, &dir_id, &target_dir, WEIGHTS_PIN_OWNER)
            .await
            .map_err(|error| error.to_string())
    })
    .await?
}

// ---------------------------------------------------------------------------
// Failed installations: the weights stay for a retry until abandoned
// ---------------------------------------------------------------------------

/// The task note `apps.install.abandon` adds to a failed model App installation.
pub(crate) const ABANDONED_NOTE: &str = "model_install_abandoned";
/// How many of the newest tasks of each install schema `apps.install.model_failures` looks at.
const FAILURE_SCAN_LIMIT: u32 = 50;

/// The tasks to list (indexes into `tasks`, newest first): the newest task of each model App, when it failed and that
/// App is not installed. A retry or a later installation hides an older failure.
fn latest_failures(tasks: &[(String, InstallTaskStatus)], installed: &HashSet<String>) -> Vec<usize> {
    let mut seen = HashSet::new();
    let mut picked = Vec::new();
    for (index, (app_did, status)) in tasks.iter().enumerate() {
        if seen.insert(app_did.as_str()) && *status == InstallTaskStatus::Failed && !installed.contains(app_did) {
            picked.push(index);
        }
    }
    picked
}

/// The plan of a model App install task, from its transaction.
pub(crate) fn model_plan(data: &AppInstallTaskData) -> Option<&InstallPlan> {
    data.state.plan.as_ref().filter(|plan| plan.app_doc.get_app_type() == AppType::Model)
}

/// `apps.install.model_failures`: the failed model App installations still to retry or abandon, of `creator` (every
/// user's when None).
pub(crate) async fn model_install_failures(creator: Option<&str>) -> Result<Vec<Value>, String> {
    let runtime = get_buckyos_api_runtime().map_err(|error| error.to_string())?;
    let client = runtime.get_task_mgr_client().await.map_err(|error| error.to_string())?;
    let mut summaries = Vec::new();
    for schema_id in [APP_INSTALL_TASK_SCHEMA_ID, APP_UPDATE_TASK_SCHEMA_ID] {
        let page = client
            .list_tasks(ListTasksReq {
                schema_id: Some(schema_id.to_string()),
                runner_app_id: Some(CONTROL_PANEL_SERVICE_NAME.to_string()),
                creator_user_id: creator.map(str::to_string),
                newest_first: true,
                limit: Some(FAILURE_SCAN_LIMIT),
                ..Default::default()
            })
            .await
            .map_err(|error| error.to_string())?;
        summaries.extend(page.tasks);
    }
    summaries.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let mut tasks = Vec::new();
    for summary in summaries {
        let Ok(view) = TaskMgrInstallStore.load(&summary.task_id).await else {
            continue;
        };
        let Ok(data) = serde_json::from_value::<AppInstallTaskData>(view.data.clone()) else {
            continue;
        };
        if model_plan(&data).is_some() {
            tasks.push((view, data));
        }
    }
    let keys: Vec<(String, InstallTaskStatus)> = tasks
        .iter()
        .map(|(view, data)| (model_plan(data).unwrap().app_doc.app_did().to_string(), view.status))
        .collect();
    let installed: HashSet<String> =
        installed_model_specs().await?.into_iter().map(|spec| spec.app_did.to_string()).collect();
    let store = runtime_store(InstallStage::Acquire).await.map_err(|error| error.message)?;
    let root = weights_root();
    let mut failures = Vec::new();
    for index in latest_failures(&keys, &installed) {
        let (view, data) = &tasks[index];
        let notes = client.list_task_notes(&view.id).await.map_err(|error| error.to_string())?;
        if notes.iter().any(|note| note.note_type == ABANDONED_NOTE) {
            continue;
        }
        let plan = model_plan(data).unwrap();
        let weights = plan_weights(&store, plan).await;
        let error = data.state.last_error.clone();
        failures.push(serde_json::json!({
            "task_id": view.id,
            "app_did": plan.app_doc.app_did().to_string(),
            "app_id": AppId::from_app_did(plan.app_doc.app_did()).ok().map(|id| id.to_string()),
            "app_name": plan.app_doc.show_name,
            "app_version": plan.app_doc.version,
            "owner_user_id": data.request.owner_user_id,
            "retryable": error.as_ref().is_some_and(|error| error.retryable),
            "error": error,
            "failed_at": view.updated_at / 1000,
            "size_bytes": weights.as_ref().map(|w| w.size).unwrap_or(0),
            "downloaded_bytes": weights.as_ref().map(|w| bytes_on_disk(&weights_dir_in(&root, &w.content))).unwrap_or(0),
        }));
    }
    Ok(failures)
}

/// `apps.install.abandon`: gives up a failed (or canceled) model App installation; its weights go unless used, and the
/// task is noted so `model_install_failures` no longer lists it. True when weights were released.
pub(crate) async fn abandon_failed_install(view: &InstallTaskView, data: &AppInstallTaskData) -> Result<bool, InstallError> {
    let plan = model_plan(data).ok_or_else(|| {
        InstallError::new(InstallStage::Resolve, InstallErrorCode::InvalidRequest, false, "not a model App installation")
    })?;
    if !matches!(view.status, InstallTaskStatus::Failed | InstallTaskStatus::Canceled) {
        return Err(InstallError::new(
            InstallStage::Resolve,
            InstallErrorCode::Conflict,
            false,
            format!("task {} has not failed: cancel a running installation instead", view.id),
        ));
    }
    let released = release_plan_weights(plan).await;
    let client = get_buckyos_api_runtime()
        .map_err(|error| acquire_error(true, error.to_string()))?
        .get_task_mgr_client()
        .await
        .map_err(|error| acquire_error(true, error.to_string()))?;
    client
        .add_task_note(
            &view.id,
            Some(ABANDONED_NOTE),
            "the failed installation was abandoned",
            Some(serde_json::json!({ "released": released })),
        )
        .await
        .map_err(|error| acquire_error(true, format!("note the abandoned installation: {error}")))?;
    Ok(released)
}

/// Uninstall: the weights of the spec being removed (read before its package bindings go).
pub(crate) async fn weights_of_spec(spec: &AppServiceSpec) -> Option<String> {
    if spec.app_doc.get_app_type() != AppType::Model {
        return None;
    }
    let store = runtime_store(InstallStage::Activate).await.ok()?;
    spec_weights(&store, spec).await
}

/// An upgrade that changed the weights: the replaced version's weights (no rollback for model Apps, §4.6).
pub(crate) async fn replaced_weights(plan: &InstallPlan, record: Option<&InstallRecord>) -> Option<String> {
    if plan.app_doc.get_app_type() != AppType::Model {
        return None;
    }
    let previous = record?.previous.as_ref()?;
    let store = runtime_store(InstallStage::Activate).await.ok()?;
    let doc = read_json(&store, &previous.app.object_id).await?;
    let (doc_id, _) = build_named_object_by_json(OBJ_TYPE_APP_DOC, &doc);
    if doc_id != previous.app.object_id {
        return None;
    }
    let app_doc: AppDoc = serde_json::from_value(doc).ok()?;
    let old = app_doc_weights(&store, &app_doc).await?;
    let new = plan_weights(&store, plan).await.map(|weights| weights.content);
    (new.as_deref() != Some(old.as_str())).then_some(old)
}

#[cfg(test)]
mod tests {
    use super::*;
    use buckyos_api::{FitClass, ModelCatalogRef, ModelLicense, ModelMemEstimate, PlanReadiness};
    use bytes::Bytes;
    use http_body_util::Full;

    fn model(mem: Option<ModelMemEstimate>) -> ModelPackageInfo {
        serde_json::from_value(serde_json::json!({
            "schema": buckyos_api::MODEL_PACKAGE_SCHEMA,
            "catalog": { "driver": "qwen", "id": "qwen3.5-4b" },
            "variant": "q4_k_m",
            "format": "gguf",
            "files": [ { "role": "model", "name": "qwen3.5-4b-q4_k_m.gguf" } ],
            "mem_mb": mem,
            "license": { "name": "Apache-2.0", "url": "https://www.apache.org/licenses/LICENSE-2.0" },
        }))
        .unwrap()
    }

    fn weights(size: u64) -> PlanWeights {
        PlanWeights {
            content: "cydir:0000".to_string(),
            size,
            model: model(Some(ModelMemEstimate { base: 3000, per_1k_ctx: 50 })),
        }
    }

    fn node(mem_mb: u64, enabled: bool) -> ModelRuntimeStatus {
        ModelRuntimeStatus {
            schema: buckyos_api::MODEL_RUNTIME_STATUS_SCHEMA.to_string(),
            platform: "linux-x86_64".to_string(),
            os_version: None,
            devices: Vec::new(),
            pools: vec![buckyos_api::make_pool("mem", buckyos_api::PoolKind::Mem, mem_mb, None, None)],
            engines: Default::default(),
            detect_seq: 0,
            enabled,
        }
    }

    fn status() -> InstallPlanStatus {
        InstallPlanStatus {
            plan_fingerprint: "fp".to_string(),
            target_snapshot: serde_json::from_value(serde_json::json!({ "os": "linux", "arch": "x86_64" })).unwrap(),
            readiness: PlanReadiness::compose(
                ReadinessState::Ready,
                ReadinessState::Ready,
                ReadinessState::Ready,
                ReadinessState::NotReady,
                ReadinessState::Ready,
                ReadinessState::Ready,
                buckyos_api::DocumentStatus::Active,
            ),
            contents: Vec::new(),
            target_issues: Vec::new(),
            config_issues: Vec::new(),
            permission_options: Vec::new(),
            estimated_download_bytes: 0,
            warnings: Vec::new(),
            inspected_at: 0,
            upgrade_from: None,
            new_permissions: Vec::new(),
            interrupts_service: false,
            model: None,
        }
    }

    #[test]
    fn inspect_info_reports_size_license_and_fit_per_enabled_node() {
        let w = weights(2_500_000_000);
        let info = inspect_info(
            &w,
            Some(10_000_000_000),
            &[("big".to_string(), node(64_000, true)), ("off".to_string(), node(64_000, false))],
            2_500_000_000,
        );
        assert_eq!(info.size_bytes, 2_500_000_000);
        assert_eq!(info.need_mb, 3000 + 50 * 16384 / 1000 + 1);
        assert_eq!(info.license, ModelLicense { name: "Apache-2.0".into(), url: "https://www.apache.org/licenses/LICENSE-2.0".into() });
        assert_eq!(info.catalog, ModelCatalogRef { driver: "qwen".into(), id: "qwen3.5-4b".into() });
        assert_eq!(info.fits.len(), 1);
        assert_eq!(info.fits[0].node_id, "big");
        assert_ne!(info.fits[0].fit, FitClass::NoFit);

        // no estimate in the PackageMeta: size × 1.2 + 1 GiB
        let mut plain = weights(1024 * 1024 * 1000);
        plain.model = model(None);
        assert_eq!(inspect_info(&plain, None, &[], 0).need_mb, 1000 + 200 + 1024);
    }

    #[test]
    fn chat_defaults_and_engine_limits_are_only_in_read_only_inspections() {
        let mut w = weights(2_500_000_000);
        w.model.defaults = buckyos_api::ModelRunDefaults { ctx_size: 32768, parallel: 2 };
        let mut info = inspect_info(&w, None, &[], 0);
        info.engine = engine_choice("did:bns:qwen", &w, Some("llama.cpp"), &[]);
        add_chat_preview(&mut info, &w.model, false);
        let saved = serde_json::to_value(&info).unwrap();
        assert!(saved.get("defaults").is_none());
        assert!(saved["engine"].get("unsupported_features").is_none());
        assert_eq!(serde_json::from_value::<ModelInspectInfo>(saved.clone()).unwrap(), info);

        let mut preview = info.clone();
        add_chat_preview(&mut preview, &w.model, true);
        let response = serde_json::to_value(preview).unwrap();
        assert_eq!(response["defaults"], serde_json::json!({"ctx_size": 32768, "parallel": 2}));
        assert_eq!(response["engine"]["unsupported_features"], serde_json::json!(["vision", "web_search"]));

        w.model.files.push(buckyos_api::ModelFile { name: "mmproj.gguf".into(), role: buckyos_api::MODEL_FILE_ROLE_MMPROJ.into() });
        let mut seeing = info.clone();
        add_chat_preview(&mut seeing, &w.model, true);
        assert_eq!(seeing.engine.unwrap().unsupported_features, ["web_search"]);

        w.model.mode = ModelMode::Embedding;
        add_chat_preview(&mut info, &w.model, true);
        assert_eq!(serde_json::to_value(info).unwrap(), saved);
    }

    #[test]
    fn a_full_disk_blocks_and_no_fit_only_warns() {
        let w = weights(5_000);
        let mut blocked = status();
        apply_inspect_info(&mut blocked, inspect_info(&w, Some(4_000), &[], 5_000), Vec::new());
        assert_eq!(blocked.readiness.install, InstallReadiness::UnsupportedTarget);
        assert!(blocked.target_issues[0].contains("disk_full"), "{:?}", blocked.target_issues);
        assert_eq!(blocked.model.as_ref().unwrap().disk_free_bytes, Some(4_000));

        // already downloaded: nothing to fit on the disk
        let mut present = status();
        apply_inspect_info(&mut present, inspect_info(&w, Some(4_000), &[], 0), Vec::new());
        assert!(present.target_issues.is_empty());

        // half downloaded: only the rest has to fit, and the dialog shows that number
        let mut half = status();
        apply_inspect_info(&mut half, inspect_info(&w, Some(4_000), &[], 2_500), Vec::new());
        assert!(half.target_issues.is_empty());
        assert_eq!(half.model.as_ref().unwrap().download_bytes, 2_500);

        let mut tight = status();
        apply_inspect_info(&mut tight, inspect_info(&w, Some(1 << 40), &[("small".to_string(), node(512, true))], 5_000), Vec::new());
        assert_eq!(tight.readiness.install, InstallReadiness::ContentDownloadRequired);
        assert!(tight.target_issues.is_empty());
        assert!(tight.warnings.iter().any(|warning| warning.contains("model_no_fit")), "{:?}", tight.warnings);
        assert_eq!(tight.model.as_ref().unwrap().fits[0].fit, FitClass::NoFit);
    }

    #[test]
    fn the_install_dialog_shows_the_chosen_engine_else_the_recommended_one() {
        let w = weights(2_500_000_000);
        let nodes = [("ood1".to_string(), node(64_000, true))];
        let options = variant_options("did:bns:qwen", "qwen", &w, 3000, &nodes);
        let recommended = engine_choice("did:bns:qwen", &w, None, &options).unwrap();
        assert_eq!((recommended.engine.as_str(), recommended.chosen), ("llama.cpp", false));
        assert_eq!(recommended.display_name, "llama.cpp");
        let chosen = engine_choice("did:bns:qwen", &w, Some("llama.cpp"), &options).unwrap();
        assert!(chosen.chosen);
        let unusable = engine_choice("did:bns:qwen", &w, Some("mlx"), &options).unwrap();
        assert_eq!((unusable.engine.as_str(), unusable.chosen), ("llama.cpp", false), "mlx cannot read gguf");
        assert_eq!(engine_choice("did:bns:qwen", &w, Some("test"), &options).unwrap().engine, "llama.cpp");
    }

    fn engine_status(backends: Vec<buckyos_api::BackendStatus>) -> buckyos_api::EngineNodeStatus {
        buckyos_api::EngineNodeStatus { requested: "auto".to_string(), selected: None, reason: None, backends }
    }

    fn backend(id: &str) -> buckyos_api::BackendStatus {
        buckyos_api::BackendStatus {
            backend: id.to_string(),
            build: format!("linux-x86_64-{id}"),
            build_state: buckyos_api::BuildState::Ready,
            probe: buckyos_api::ProbeState::Usable,
            reason: None,
            engine_devices: Vec::new(),
            download_bytes: 0,
            unavailable: None,
            requires: None,
        }
    }

    #[test]
    fn a_variant_no_device_can_run_blocks_the_installation() {
        let mut mlx = weights(2_500_000_000);
        mlx.model.format = buckyos_api::MODEL_FORMAT_MLX.to_string();
        let mut linux = node(64_000, true);
        linux.engines.insert(buckyos_api::ENGINE_LLAMA_CPP.to_string(), engine_status(vec![backend("cpu")]));
        let nodes = [("ood1".to_string(), linux.clone())];

        let options = variant_options("did:bns:qwen-mlx", "qwen-mlx", &mlx, 3000, &nodes);
        let unavailable = no_engine(&options).unwrap();
        assert_eq!(
            unavailable.iter().map(|o| (o.engine.as_str(), o.node_id.as_str(), o.unavailable)).collect::<Vec<_>>(),
            [(buckyos_api::ENGINE_MLX, "ood1", Some(LmUnavailable::Platform))]
        );
        let issue = no_engine_issue(&unavailable);
        assert!(issue.contains("mlx on ood1: platform darwin-arm64") && issue.ends_with("(no_engine)"), "{issue}");
        let mut blocked = status();
        apply_inspect_info(&mut blocked, inspect_info(&mlx, Some(1 << 40), &nodes, 0), vec![issue]);
        assert_eq!(blocked.readiness.install, InstallReadiness::UnsupportedTarget);
        assert_eq!(blocked.readiness.target, ReadinessState::NotReady);
        assert!(blocked.target_issues[0].ends_with("(no_engine)"), "{:?}", blocked.target_issues);

        // the same node runs a gguf variant
        let gguf = weights(2_500_000_000);
        assert!(no_engine(&variant_options("did:bns:qwen", "qwen", &gguf, 3000, &nodes)).is_none());
        // nothing reported yet, or the engine not detected yet: nothing certain to block on
        assert!(no_engine(&variant_options("did:bns:qwen", "qwen", &gguf, 3000, &[])).is_none());
        let fresh = [("ood1".to_string(), node(64_000, true))];
        assert!(no_engine(&variant_options("did:bns:qwen", "qwen", &gguf, 3000, &fresh)).is_none());

        // the node's ext-model-loader is too old for every build
        let mut outdated = backend("cpu");
        outdated.probe = buckyos_api::ProbeState::Unusable;
        outdated.unavailable = Some(buckyos_api::LmUnavailable::EngineOutdated);
        outdated.requires = Some("1.2.0".to_string());
        linux.engines.insert(buckyos_api::ENGINE_LLAMA_CPP.to_string(), engine_status(vec![outdated]));
        let options = variant_options("did:bns:qwen", "qwen", &gguf, 3000, &[("ood1".to_string(), linux)]);
        let unavailable = no_engine(&options).unwrap();
        assert_eq!(unavailable[0].requires.as_deref(), Some("1.2.0"));
        let issue = no_engine_issue(&unavailable);
        assert!(issue.contains("llama.cpp on ood1: engine_outdated 1.2.0"), "{issue}");
    }

    /// Owner 12-04 (TODO §7.1 item 1): the weights land on the Control Panel's node, models run on the local-models
    /// node; when the two differ the install is refused before any download.
    #[test]
    fn a_model_is_refused_where_the_weights_and_local_models_are_on_different_nodes() {
        let issue = other_node_issue("ood1", Some("ood2")).unwrap();
        assert!(issue.contains("ood1") && issue.contains("ood2") && issue.ends_with("(local_models_on_another_node)"), "{issue}");
        assert_eq!(other_node_issue("ood1", Some("ood1")), None);
        assert_eq!(other_node_issue("ood1", None), None, "local-models not placed yet: nothing to say");
    }

    #[test]
    fn a_second_variant_of_an_installed_model_is_refused() {
        let installed = vec![InstalledVariant {
            app_did: "did:bns:qwen3-5-4b-q4-k-m".to_string(),
            app_id: "qwen3-5-4b-q4-k-m".to_string(),
            catalog_id: "qwen3.5-4b".to_string(),
            variant: "q4_k_m".to_string(),
        }];
        let other = other_variant("qwen3.5-4b", "did:bns:qwen3-5-4b-q8-0", &installed).unwrap();
        assert_eq!(
            other,
            LmInstalledVariant {
                catalog_id: "qwen3.5-4b".to_string(),
                app_id: "qwen3-5-4b-q4-k-m".to_string(),
                variant: "q4_k_m".to_string()
            }
        );
        let issue = variant_installed_issue(&other);
        assert!(issue.contains("qwen3-5-4b-q4-k-m") && issue.ends_with("(model_variant_installed)"), "{issue}");
        assert!(other_variant("qwen3.5-4b", "did:bns:qwen3-5-4b-q4-k-m", &installed).is_none(), "an upgrade of the same App");
        assert!(other_variant("qwen3.5-9b", "did:bns:qwen3-5-9b-q4-k-m", &installed).is_none());
    }

    #[test]
    fn the_base_url_is_the_source_url_prefix() {
        let meta = ObjId::new("pkg:d0e3ae4d030ef2ad25d0c9b37af6b095e04cd389ef4c0226f41a00ca5450da9b").unwrap();
        let sources = vec![
            "cyfs://elsewhere".to_string(),
            format!("https://models.example/ndn/{}?x=1", meta.to_string()),
        ];
        assert_eq!(weights_base_url(&sources, &meta).as_deref(), Some("https://models.example/ndn"));
        assert_eq!(weights_base_url(&["https://models.example/ndn/other".to_string()], &meta), None);
    }

    /// A model App item as the feed carries it.
    fn entry(origin: &str) -> ModelAppEntry {
        let owner = DID::from_str("did:bns:buckyos").unwrap();
        let mut meta = package_lib::PackageMeta::new("all.model.tiny-q8-0.buckyos.bns.did", "1.0.0", "buckyos", &owner, None);
        meta.size = 6144;
        meta.content = "cydir:5a4d8c3a6b7f0e1d2c3b4a5968778695a4b3c2d1e0f9e8d7c6b5a49382716051".to_string();
        let mut meta_value = serde_json::to_value(&meta).unwrap();
        meta_value["model"] = serde_json::to_value(model(None)).unwrap();
        let (meta_id, _) = build_named_object_by_json(OBJ_TYPE_PKG, &meta_value);
        let mut desc = buckyos_api::SubPkgDesc::new("all.model.tiny-q8-0.buckyos.bns.did#1.0.0");
        desc.pkg_objid = Some(meta_id.clone());
        desc.source_url = Some(format!("https://models.example/ndn/{}", meta_id.to_string()));
        let app_doc = AppDoc::builder(AppType::Model, "tiny-q8-0", "1.0.0", "buckyos", &owner)
            .other_pkg(MODEL_SUB_PKG_KEY, desc)
            .build()
            .unwrap();
        let item = serde_json::json!({
            "schema_version": buckyos_api::MODEL_APP_FEED_SCHEMA_VERSION,
            "app_did": app_doc.app_did().to_string(),
            "app_doc": app_doc,
            "package_meta": meta_value,
        });
        let mut entry = parse_model_app(&item).unwrap();
        entry.origin = origin.to_string();
        entry
    }

    #[tokio::test]
    async fn feed_app_docs_resolve_as_anchored_and_name_the_publisher() {
        let client = name_client::NameClient::new(name_client::NameClientConfig::for_test());
        let signed = entry("publisher:did:web:models.buckyos.org");
        let did = signed.app_did.clone();
        let doc_id = signed.app_doc_object_id.clone();
        apply_entries(&client, None, vec![signed.clone()]).await;

        let resolved = client
            .resolve_did_ex(
                &did,
                Some(name_client::DidDocType::Custom(crate::app_install_resolver::APP_DID_DOC_TYPE.to_string())),
                name_client::Revision::current(),
                name_client::ResolveOpts::default(),
            )
            .await
            .unwrap();
        let choice = resolved.select(&name_client::Revision::current()).unwrap();
        assert_eq!(
            crate::app_install_resolver::NameClientAppResolver::map_evidence(choice),
            buckyos_api::DidEvidenceLevel::Anchored
        );
        assert_eq!(build_named_object_by_json(OBJ_TYPE_APP_DOC, &choice.doc.clone().to_json_value().unwrap()).0, doc_id);

        let trusted = feed_trusted_by(&did, &doc_id).unwrap();
        assert_eq!(trusted.via, PikgTrustBasis::ConfigFeed);
        assert_eq!(trusted.publisher, "did:web:models.buckyos.org");
        assert_eq!(trusted.domain.as_deref(), Some(FEED_LOCK_SCOPE));
        let other = ObjId::new("pkg:d0e3ae4d030ef2ad25d0c9b37af6b095e04cd389ef4c0226f41a00ca5450da9b").unwrap();
        assert!(feed_trusted_by(&did, &other).is_none());

        // an unsigned item never registers, and a dropped item no longer resolves
        apply_entries(&client, None, vec![entry("local:system_config")]).await;
        assert!(lookup(&did).is_none());
        let gone = client
            .resolve_did_ex(
                &did,
                Some(name_client::DidDocType::Custom(crate::app_install_resolver::APP_DID_DOC_TYPE.to_string())),
                name_client::Revision::current(),
                name_client::ResolveOpts::default(),
            )
            .await;
        assert!(gone.map_or(true, |result| result.select(&name_client::Revision::current()).is_none()));

        // offline, the copy built into BuckyOS still resolves
        apply_entries(&client, None, vec![entry("preinstalled")]).await;
        assert_eq!(feed_trusted_by(&did, &doc_id).unwrap().publisher, "preinstalled");
        apply_entries(&client, None, Vec::new()).await;
    }

    // -- the pull, against a local download service ---------------------------------------------------------

    struct Served {
        objects: BTreeMap<String, String>,
        chunks: BTreeMap<String, Vec<u8>>,
        denied: Mutex<HashSet<String>>,
        corrupt: Mutex<HashSet<String>>,
        hits: Mutex<HashMap<String, usize>>,
    }

    async fn serve(served: Arc<Served>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let served = served.clone();
                tokio::spawn(async move {
                    let service = hyper::service::service_fn(move |req: http::Request<hyper::body::Incoming>| {
                        let served = served.clone();
                        async move {
                            let id = req.uri().path().trim_start_matches("/ndn/").to_string();
                            *served.hits.lock().unwrap().entry(id.clone()).or_default() += 1;
                            let denied = served.denied.lock().unwrap().contains(&id);
                            let body = if denied {
                                None
                            } else if let Some(text) = served.objects.get(&id) {
                                Some(Bytes::from(text.clone()))
                            } else {
                                served.chunks.get(&id).map(|bytes| {
                                    let mut bytes = bytes.clone();
                                    if served.corrupt.lock().unwrap().contains(&id) {
                                        bytes[0] ^= 0xff;
                                    }
                                    Bytes::from(bytes)
                                })
                            };
                            let response = match body {
                                Some(body) => http::Response::new(Full::new(body)),
                                None => http::Response::builder().status(404).body(Full::new(Bytes::new())).unwrap(),
                            };
                            Ok::<_, std::convert::Infallible>(response)
                        }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        format!("http://{addr}/ndn")
    }

    fn weights_tree(dir: &Path) -> (ObjId, Arc<Served>, Vec<String>) {
        let tree = dir.join("upstream");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a-model.gguf"), vec![7u8; 4096]).unwrap();
        std::fs::write(tree.join("b-mmproj.gguf"), vec![9u8; 2048]).unwrap();
        let content = buckyos_api::pikg::PikgDirContent::from_local_dir(&tree, MODEL_SUB_PKG_KEY).unwrap();
        let mut chunks = BTreeMap::new();
        let mut order = Vec::new();
        for (id, (path, offset, length)) in &content.chunks {
            let bytes = std::fs::read(path).unwrap();
            chunks.insert(id.clone(), bytes[*offset as usize..(*offset + *length) as usize].to_vec());
            order.push((path.file_name().unwrap().to_string_lossy().to_string(), id.clone()));
        }
        order.sort();
        let served = Arc::new(Served {
            objects: content.objects.clone(),
            chunks,
            denied: Default::default(),
            corrupt: Default::default(),
            hits: Default::default(),
        });
        (content.root.clone(), served, order.into_iter().map(|(_, id)| id).collect())
    }

    fn options() -> DirPullOptions {
        DirPullOptions {
            retry_initial: Duration::from_millis(10),
            retry_max: Duration::from_millis(10),
            max_attempts_per_chunk: 1,
            pin_owner: Some(WEIGHTS_PIN_OWNER.to_string()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn weights_resume_without_refetching_and_release_cleans_up() {
        let root = std::env::temp_dir().join(format!("cp-model-weights-{}", uuid::Uuid::new_v4().simple()));
        let store = crate::app_staging::tests::test_named_store(&root.join("store")).await;
        let (dir_id, served, chunks) = weights_tree(&root);
        let base = serve(served.clone()).await;
        let weights = root.join("weights");
        let target = weights_dir_in(&weights, &dir_id.to_string());

        // the second file's chunk is not there yet: the pull fails, nothing is registered
        served.denied.lock().unwrap().insert(chunks[1].clone());
        let failed = pull_weights_into(store.clone(), base.clone(), dir_id.clone(), target.clone(), options()).await;
        assert!(failed.is_err());
        assert!(!store.is_object_stored(&dir_id, None).await.unwrap_or(false));

        // again: the finished file is not fetched a second time
        served.denied.lock().unwrap().clear();
        let pulled = pull_weights_into(store.clone(), base.clone(), dir_id.clone(), target.clone(), options())
            .await
            .unwrap();
        assert_eq!(pulled.reused_bytes, 4096);
        assert_eq!(served.hits.lock().unwrap().get(&chunks[0]).copied(), Some(1));
        assert!(store.is_object_stored(&dir_id, None).await.unwrap());
        assert!(target.join("a-model.gguf").is_file() && target.join("b-mmproj.gguf").is_file());

        // the same weights again (an upgrade that kept them): nothing is downloaded
        let before: usize = served.hits.lock().unwrap().values().sum::<usize>();
        let again = pull_weights_into(store.clone(), base, dir_id.clone(), target.clone(), options()).await.unwrap();
        assert_eq!(again.reused_bytes, 4096 + 2048);
        let chunk_hits: usize = chunks.iter().map(|id| served.hits.lock().unwrap().get(id).copied().unwrap_or(0)).sum();
        assert_eq!(chunk_hits, 1 + 2);
        assert!(served.hits.lock().unwrap().values().sum::<usize>() >= before);

        release_weights(store.clone(), &dir_id.to_string(), &weights).await.unwrap();
        assert!(!target.exists());
        assert!(!store.is_object_stored(&dir_id, None).await.unwrap_or(false));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// U5: a canceled installation (or an abandoned failed one) releases the weights it downloaded, the finished files
    /// and the pin included, unless a pull or an installed model App still uses them.
    #[tokio::test]
    async fn released_weights_leave_no_files_and_no_pin() {
        let root = std::env::temp_dir().join(format!("cp-model-weights-{}", uuid::Uuid::new_v4().simple()));
        let store = crate::app_staging::tests::test_named_store(&root.join("store")).await;
        let (dir_id, served, chunks) = weights_tree(&root);
        let base = serve(served.clone()).await;
        let weights = root.join("weights");
        let content = dir_id.to_string();
        let target = weights_dir_in(&weights, &content);
        let pins = |store: NamedDataMgr| async move { store.list_pins_by_owner(WEIGHTS_PIN_OWNER, None, 10).await.unwrap() };

        // stopped halfway: one file is there, nothing is registered yet
        served.denied.lock().unwrap().insert(chunks[1].clone());
        assert!(pull_weights_into(store.clone(), base.clone(), dir_id.clone(), target.clone(), options()).await.is_err());
        assert!(target.join("a-model.gguf").is_file());
        pulling_contents().lock().unwrap().insert(content.clone());
        assert!(!release_weights_if_unused(store.clone(), &weights, &content, &HashSet::new()).await.unwrap());
        pulling_contents().lock().unwrap().remove(&content);
        assert!(target.exists(), "a running pull keeps them");
        assert!(release_weights_if_unused(store.clone(), &weights, &content, &HashSet::new()).await.unwrap());
        assert!(!target.exists());
        assert!(pins(store.clone()).await.is_empty());

        // canceled after the download: the weights are complete and pinned
        served.denied.lock().unwrap().clear();
        pull_weights_into(store.clone(), base, dir_id.clone(), target.clone(), options()).await.unwrap();
        assert_eq!(pins(store.clone()).await.len(), 1);
        let used = HashSet::from([content.clone()]);
        assert!(!release_weights_if_unused(store.clone(), &weights, &content, &used).await.unwrap());
        assert!(target.join("b-mmproj.gguf").is_file(), "an installed model App keeps them");
        assert!(release_weights_if_unused(store.clone(), &weights, &content, &HashSet::new()).await.unwrap());
        assert!(!target.exists());
        assert!(!store.is_object_stored(&dir_id, None).await.unwrap_or(false));
        assert!(pins(store.clone()).await.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_newest_failed_task_of_a_model_not_installed_is_listed() {
        let tasks: Vec<(String, InstallTaskStatus)> = [
            ("did:bns:a", InstallTaskStatus::Running),
            ("did:bns:b", InstallTaskStatus::Failed),
            ("did:bns:a", InstallTaskStatus::Failed),
            ("did:bns:c", InstallTaskStatus::Canceled),
            ("did:bns:d", InstallTaskStatus::Failed),
            ("did:bns:b", InstallTaskStatus::Failed),
            ("did:bns:e", InstallTaskStatus::Failed),
        ]
        .into_iter()
        .map(|(app, status)| (app.to_string(), status))
        .collect();
        let installed = HashSet::from(["did:bns:d".to_string()]);
        // a's retry is running, c was canceled, d got installed later, b's older failure is shadowed
        assert_eq!(latest_failures(&tasks, &installed), vec![1, 6]);
    }

    #[tokio::test]
    async fn a_chunk_with_wrong_bytes_fails_the_pull() {
        let root = std::env::temp_dir().join(format!("cp-model-weights-{}", uuid::Uuid::new_v4().simple()));
        let store = crate::app_staging::tests::test_named_store(&root.join("store")).await;
        let (dir_id, served, chunks) = weights_tree(&root);
        let base = serve(served.clone()).await;
        served.corrupt.lock().unwrap().insert(chunks[0].clone());
        let target = weights_dir_in(&root.join("weights"), &dir_id.to_string());
        let error = pull_weights_into(store.clone(), base, dir_id.clone(), target.clone(), options())
            .await
            .unwrap_err();
        assert!(!error.is_empty());
        assert!(!store.is_object_stored(&dir_id, None).await.unwrap_or(false));
        assert!(!target.join("a-model.gguf").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn display_maps_bytes_into_the_acquire_band() {
        let (percent, message) = display_of(&DirPullProgress { total_bytes: 200, done_bytes: 100, ..Default::default() });
        assert!((percent - 57.5).abs() < 0.01, "{percent}");
        assert!(message.contains('/'));
    }
}
