//! Run settings, resource requests, idle exit and the waiting rules (§4.4, §4.9).
//! Truth lives in system-config (specs, instance configs, node reports); what is
//! kept here is what only the entry can know: requests in flight, waiters, idle
//! timers, engine readiness and failure backoff.

use crate::control::{Clock, ControlPlane, CpError, InstanceView, SpecView};
use crate::feed::ModelAppEntry;
use buckyos_api::{
    alloc_still_valid, choose_node, earliest_available, engines_for, estimate_need_mb, model_engine_port,
    model_node_usable, pool_caps, served_name_for, Availability, LmBlocker, LmModelState, LoadPolicy,
    LocalModelsSettings, ModelFailure, ModelNodeReport, ModelNodeState, ModelPackageInfo, ModelRuntimeStatus,
    ModelSpecSection, NodePools, Occupant, PlacementTier, PoolCap, PoolReservation, DEVICE_AUTO,
    LOCAL_MODELS_SETTINGS_SCHEMA,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;

pub const BACKOFF_INITIAL_SECS: u64 = 30;
pub const BACKOFF_MAX_SECS: u64 = 600;

#[derive(Clone, Debug)]
pub struct ServiceConfig {
    /// The node this service runs on: model Apps run only there (one `local-models` instance per Zone).
    pub node_id: String,
    /// How often a waiting request looks at the instance config, and the tick period.
    pub poll: Duration,
    /// How often model App specs are scanned when nothing is happening.
    pub scan_every: Duration,
    pub health_timeout: Duration,
    pub aicc_retry_initial: Duration,
    pub aicc_retry_max: Duration,
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            node_id: String::new(),
            poll: Duration::from_secs(1),
            scan_every: Duration::from_secs(10),
            health_timeout: Duration::from_secs(2),
            aicc_retry_initial: Duration::from_secs(5),
            aicc_retry_max: Duration::from_secs(300),
        }
    }
}

/// Installable model Apps (the `local-models` feed).
pub trait Catalog: Send + Sync + 'static {
    fn entries(&self) -> (u64, Vec<ModelAppEntry>);
}

pub struct NoCatalog;

impl Catalog for NoCatalog {
    fn entries(&self) -> (u64, Vec<ModelAppEntry>) {
        (0, Vec::new())
    }
}

pub struct FeedCatalog(pub Arc<config_feed::ConfigFeed>);

impl Catalog for FeedCatalog {
    fn entries(&self) -> (u64, Vec<ModelAppEntry>) {
        let merged = self.0.current();
        (merged.generation, crate::feed::model_apps_from_merged(&merged))
    }
}

/// What a weight PackageMeta says, cached by its id (it is immutable).
#[derive(Clone, Debug)]
pub struct MetaInfo {
    pub info: ModelPackageInfo,
    pub content: String,
    pub size_bytes: u64,
}

impl MetaInfo {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let model = value.get("model").ok_or("the PackageMeta has no `model` section")?;
        let info: ModelPackageInfo = serde_json::from_value(model.clone()).map_err(|e| format!("PackageMeta model: {e}"))?;
        info.validate()?;
        let content = value.get("content").and_then(Value::as_str).ok_or("the PackageMeta has no content")?.to_string();
        Ok(Self { info, content, size_bytes: value.get("size").and_then(Value::as_u64).unwrap_or(0) })
    }

    pub fn need_mb(&self, ctx_size: u32) -> u64 {
        estimate_need_mb(self.info.mem_mb.as_ref(), self.size_bytes, ctx_size)
    }
}

/// Everything read from system-config in one go.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub specs: Vec<SpecView>,
    pub instances: Vec<InstanceView>,
    /// The node model Apps go on: the one `local-models` runs on.
    pub nodes: Vec<String>,
    pub statuses: BTreeMap<String, ModelRuntimeStatus>,
    /// Nodes that take model Apps now (`model_node_usable`: not turned off, device Ready).
    pub usable: BTreeSet<String>,
    /// Node reports of served models, by AppId.
    pub reports: BTreeMap<String, ModelNodeReport>,
}

fn install_order(spec: &SpecView) -> (u64, &str) {
    (spec.installed_at, spec.owner_user_id.as_str())
}

impl Snapshot {
    /// One spec per App: the first install that has run settings. A second install of the
    /// same App (another owner) is listed but never served.
    pub fn served(&self) -> Vec<&SpecView> {
        let mut by_app: BTreeMap<&str, &SpecView> = BTreeMap::new();
        for spec in self.specs.iter().filter(|s| s.model.is_some()) {
            by_app
                .entry(spec.app_id.as_str())
                .and_modify(|cur| {
                    if install_order(spec) < install_order(cur) {
                        *cur = spec;
                    }
                })
                .or_insert(spec);
        }
        by_app.into_values().collect()
    }

    pub fn served_app(&self, app_id: &str) -> Option<&SpecView> {
        self.served().into_iter().find(|s| s.app_id == app_id)
    }

    pub fn served_name(&self, name: &str) -> Option<&SpecView> {
        self.served().into_iter().find(|s| s.model.as_ref().is_some_and(|m| m.served_name == name))
    }

    pub fn instance(&self, spec: &SpecView) -> Option<&InstanceView> {
        let id = spec.app_instance_id();
        self.instances.iter().find(|i| i.app_instance_id == id)
    }

    pub fn pools(&self, node_id: &str) -> Vec<PoolCap> {
        self.statuses.get(node_id).map(pool_caps).unwrap_or_default()
    }

    pub fn node_pools(&self) -> Vec<NodePools> {
        self.statuses
            .iter()
            .map(|(node_id, status)| NodePools {
                node_id: node_id.clone(),
                enabled: self.usable.contains(node_id),
                pools: pool_caps(status),
            })
            .collect()
    }

    /// Some node reports this engine (test engines are offered only there).
    pub fn reports_engine(&self, engine: &str) -> bool {
        self.statuses.values().any(|s| s.engines.contains_key(engine))
    }

    /// The model nodes as `deploy_options` takes them.
    pub fn deploy_nodes(&self) -> Vec<(String, Option<ModelRuntimeStatus>)> {
        self.nodes
            .iter()
            .map(|node| {
                let status = self.statuses.get(node).map(|s| ModelRuntimeStatus { enabled: self.usable.contains(node), ..s.clone() });
                (node.clone(), status)
            })
            .collect()
    }
}

/// What the entry knows about one served model.
pub(crate) struct ModelRt {
    pub in_flight: u32,
    pub waiters: u32,
    pub idle_since: Option<u64>,
    pub last_used_at: Option<u64>,
    /// When this service first saw the current activation (instance target started).
    pub activated_at: Option<u64>,
    /// `/health` answered 200 during the current activation.
    pub ready: bool,
    /// The open request came from `model.load` / `keep_loaded`: not withdrawn when waiters leave.
    pub manual: bool,
    pub requesting: bool,
    pub backoff_until: u64,
    pub backoff_secs: u64,
    pub last_error: Option<String>,
    /// `last_error` came from the node's deploy failure, reported at this time (the node's `updated_at`): cleared once
    /// the node reports the model deployed after it, since its reason no longer holds.
    pub deploy_failed_at: Option<u64>,
    /// A keep_loaded model unloaded for a settings change: load it again once it stopped.
    pub reload_after_stop: bool,
    pub slots: Arc<Semaphore>,
    pub parallel: u32,
}

impl Default for ModelRt {
    fn default() -> Self {
        Self {
            in_flight: 0,
            waiters: 0,
            idle_since: None,
            last_used_at: None,
            activated_at: None,
            ready: false,
            manual: false,
            requesting: false,
            backoff_until: 0,
            backoff_secs: 0,
            last_error: None,
            deploy_failed_at: None,
            reload_after_stop: false,
            slots: Arc::new(Semaphore::new(1)),
            parallel: 1,
        }
    }
}

impl ModelRt {
    fn ensure_slots(&mut self, parallel: u32) {
        let parallel = parallel.max(1);
        if self.parallel != parallel {
            self.parallel = parallel;
            self.slots = Arc::new(Semaphore::new(parallel as usize));
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub models: HashMap<String, ModelRt>,
    pub metas: HashMap<String, MetaInfo>,
    pub fill_errors: HashMap<String, String>,
    pub inventory: Option<Vec<String>>,
    pub keep_pending: BTreeSet<String>,
    pub booted: bool,
}

/// An entry error, answered with an OpenAI error body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub retry_after: Option<u64>,
}

impl EntryError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), retry_after: None }
    }
    pub fn kind(&self) -> &'static str {
        match self.status {
            401 => "authentication_error",
            400 | 404 | 413 => "invalid_request_error",
            _ => "server_error",
        }
    }
}

/// Errors of the management methods.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LmError {
    Invalid(String),
    NotFound(String),
    Unavailable(String),
}

impl std::fmt::Display for LmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LmError::Invalid(m) | LmError::NotFound(m) | LmError::Unavailable(m) => write!(f, "{m}"),
        }
    }
}

impl From<CpError> for LmError {
    fn from(e: CpError) -> Self {
        LmError::Unavailable(e.to_string())
    }
}

impl From<String> for LmError {
    fn from(e: String) -> Self {
        LmError::Unavailable(e)
    }
}

/// When the model can have its memory, as the entry estimates it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Estimate {
    pub availability: Availability,
    pub node_id: Option<String>,
    pub wanted: Vec<PoolReservation>,
    pub blockers: Vec<LmBlocker>,
    /// The node does not take model Apps now (turned off, or not Ready).
    pub node_off: bool,
}

pub struct LocalModels {
    pub(crate) cp: Arc<dyn ControlPlane>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) catalog: Arc<dyn Catalog>,
    pub(crate) config: ServiceConfig,
    pub(crate) http: reqwest::Client,
    settings: RwLock<LocalModelsSettings>,
    settings_write: tokio::sync::Mutex<()>,
    pub(crate) state: Mutex<State>,
    snapshot: tokio::sync::Mutex<Option<(Instant, Arc<Snapshot>)>>,
    pub(crate) inventory_changed: Notify,
}

pub fn random_key() -> String {
    use rand::distributions::Alphanumeric;
    use rand::Rng;
    rand::thread_rng().sample_iter(&Alphanumeric).take(48).map(char::from).collect()
}

/// Loads `services/local-models/settings`, creating it (with a random key) on first start.
pub async fn ensure_settings(cp: &dyn ControlPlane) -> Result<LocalModelsSettings, CpError> {
    let mut settings = cp.load_settings().await?.unwrap_or_default();
    if settings.schema != LOCAL_MODELS_SETTINGS_SCHEMA {
        return Err(CpError::Other(buckyos_api::completed_install::pre_release_data(
            "services/local-models/settings",
            &settings.schema,
            LOCAL_MODELS_SETTINGS_SCHEMA,
        )));
    }
    if settings.api_key.is_empty() {
        settings.api_key = random_key();
        cp.save_settings(&settings).await?;
    }
    Ok(settings)
}

pub(crate) fn derive_state(spec: &SpecView, inst: Option<&InstanceView>, rt: Option<&ModelRt>) -> LmModelState {
    let started = inst.is_some_and(|i| i.started);
    if !spec.running {
        return if started {
            LmModelState::Stopping
        } else if rt.is_some_and(|r| r.last_error.is_some()) {
            LmModelState::Failed
        } else {
            LmModelState::Stopped
        };
    }
    if !started {
        return LmModelState::Waiting;
    }
    match rt {
        Some(r) if r.ready && r.in_flight > 0 => LmModelState::Busy,
        Some(r) if r.ready => LmModelState::Ready,
        _ => LmModelState::Starting,
    }
}

/// The node has the model deployed: it is not deploying it, and its deploy did not fail.
fn deployed(report: &ModelNodeReport) -> bool {
    !matches!(report.state, ModelNodeState::Deploying | ModelNodeState::Failed)
}

/// A start that cannot succeed. A failed deploy counts whenever it was reported (the node tries it again only after
/// its backoff); an engine that exited after it was ready does not (the node restarts it).
fn node_failure(report: Option<&ModelNodeReport>, requested_at: u64) -> Option<String> {
    let report = report.filter(|r| r.state == ModelNodeState::Failed)?;
    let counts = match report.failure {
        Some(ModelFailure::Deploy) => true,
        Some(ModelFailure::Exited) => false,
        Some(ModelFailure::Start) | None => report.updated_at >= requested_at,
    };
    counts.then(|| report.reason.clone().unwrap_or_else(|| "the engine failed to start".to_string()))
}

/// The node reports this model's engine starting or running: only then is the engine port its engine (another App
/// could answer there; the engine could not bind a port held by another, and the node would report it failed).
fn reports_running(report: Option<&ModelNodeReport>) -> bool {
    report.is_some_and(|r| matches!(r.state, ModelNodeState::Starting | ModelNodeState::Ready))
}

pub(crate) fn served_name_of(spec: &SpecView) -> String {
    spec.model.as_ref().map(|m| m.served_name.clone()).unwrap_or_else(|| spec.app_id.clone())
}

impl LocalModels {
    pub async fn new(
        cp: Arc<dyn ControlPlane>,
        clock: Arc<dyn Clock>,
        catalog: Arc<dyn Catalog>,
        config: ServiceConfig,
    ) -> anyhow::Result<Arc<Self>> {
        let settings = ensure_settings(cp.as_ref()).await.map_err(|e| anyhow::anyhow!("local-models settings: {e}"))?;
        let http = reqwest::Client::builder().no_proxy().connect_timeout(Duration::from_secs(5)).build()?;
        Ok(Arc::new(Self {
            cp,
            clock,
            catalog,
            config,
            http,
            settings: RwLock::new(settings),
            settings_write: tokio::sync::Mutex::new(()),
            state: Mutex::new(State::default()),
            snapshot: tokio::sync::Mutex::new(None),
            inventory_changed: Notify::new(),
        }))
    }

    pub fn settings(&self) -> LocalModelsSettings {
        self.settings.read().unwrap().clone()
    }

    pub(crate) async fn update_settings(&self, f: impl FnOnce(&mut LocalModelsSettings)) -> Result<(), LmError> {
        let _serial = self.settings_write.lock().await;
        let mut next = self.settings();
        f(&mut next);
        self.cp.save_settings(&next).await?;
        *self.settings.write().unwrap() = next;
        Ok(())
    }

    pub(crate) fn idle_secs(&self, app_id: &str) -> u64 {
        let s = self.settings.read().unwrap();
        s.models.get(app_id).and_then(|m| m.idle_exit_secs).unwrap_or(s.defaults.idle_exit_secs)
    }

    pub(crate) fn load_policy(&self, app_id: &str) -> LoadPolicy {
        self.settings.read().unwrap().models.get(app_id).map(|m| m.load_policy).unwrap_or_default()
    }

    // ------------------------------------------------------------------
    // reading system-config
    // ------------------------------------------------------------------

    pub(crate) async fn snapshot(&self, max_age: Duration) -> Result<Arc<Snapshot>, String> {
        let mut slot = self.snapshot.lock().await;
        if let Some((at, snap)) = slot.as_ref() {
            if at.elapsed() < max_age {
                return Ok(snap.clone());
            }
        }
        let snap = Arc::new(self.read_snapshot().await.map_err(|e| e.to_string())?);
        *slot = Some((Instant::now(), snap.clone()));
        Ok(snap)
    }

    pub(crate) async fn invalidate(&self) {
        *self.snapshot.lock().await = None;
    }

    async fn read_snapshot(&self) -> Result<Snapshot, CpError> {
        let specs = self.cp.model_specs().await?;
        let instances = self.cp.instances().await?;
        let node = self.config.node_id.clone();
        let mut statuses = BTreeMap::new();
        if let Some(status) = self.cp.runtime_status(&node).await? {
            statuses.insert(node.clone(), status);
        }
        let settings = self.cp.runtime_settings(&node).await?;
        let device_state = self.cp.device_state(&node).await?;
        let usable = model_node_usable(settings.as_ref(), device_state.as_deref())
            .then(|| node.clone())
            .into_iter()
            .collect();
        let mut snap = Snapshot { specs, instances, nodes: vec![node], statuses, usable, reports: BTreeMap::new() };
        let placed: Vec<(String, String)> = snap
            .served()
            .into_iter()
            .filter_map(|s| snap.instance(s).map(|i| (i.node_id.clone(), s.app_id.clone())))
            .collect();
        for (node, app_id) in placed {
            if let Some(report) = self.cp.model_report(&node, &app_id).await? {
                snap.reports.insert(app_id, report);
            }
        }
        Ok(snap)
    }

    pub(crate) async fn package_meta(&self, pkg_objid: &str) -> Result<MetaInfo, String> {
        if let Some(meta) = self.state.lock().unwrap().metas.get(pkg_objid) {
            return Ok(meta.clone());
        }
        let (_, entries) = self.catalog.entries();
        let value = match entries.into_iter().find(|e| e.package_meta_id.to_string() == pkg_objid) {
            Some(entry) => entry.item.package_meta,
            None => self
                .cp
                .stored_package_meta(pkg_objid)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("PackageMeta {pkg_objid} is neither in the feed nor in the named store"))?,
        };
        let meta = MetaInfo::parse(&value)?;
        self.state.lock().unwrap().metas.insert(pkg_objid.to_string(), meta.clone());
        Ok(meta)
    }

    // ------------------------------------------------------------------
    // writing specs (always against the revision just read)
    // ------------------------------------------------------------------

    pub(crate) async fn edit_spec(
        &self,
        key: &str,
        edit: impl Fn(&SpecView, &mut Option<bool>, &mut ModelSpecSection) -> bool,
    ) -> Result<bool, String> {
        for _ in 0..5 {
            let Some(current) = self.cp.spec(key).await.map_err(|e| e.to_string())? else {
                return Err(format!("{key} is gone"));
            };
            let Some(mut model) = current.model.clone() else {
                return Err(format!("{key} has no run settings yet"));
            };
            let mut running = None;
            if !edit(&current, &mut running, &mut model) {
                return Ok(false);
            }
            match self.cp.write_spec(key, current.revision, running, &model).await {
                Ok(()) => {
                    self.invalidate().await;
                    return Ok(true);
                }
                Err(CpError::Conflict) => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err(format!("{key} kept changing"))
    }

    /// Opens (`running`) or releases the resource request of a model.
    pub(crate) async fn write_running(&self, key: &str, running: bool) -> Result<bool, String> {
        let now = self.clock.now();
        self.edit_spec(key, |current, state, model| {
            if current.running == running {
                return false;
            }
            *state = Some(running);
            if running {
                model.requested_at = now;
            }
            true
        })
        .await
    }

    /// One request per model, shared by everyone waiting for it.
    pub(crate) async fn request_load(&self, key: &str, app_id: &str, manual: bool) -> Result<(), String> {
        {
            let now = self.clock.now();
            let mut st = self.state.lock().unwrap();
            let rt = st.models.entry(app_id.to_string()).or_default();
            if manual {
                rt.manual = true;
                rt.backoff_until = 0;
            }
            if rt.requesting {
                return Ok(());
            }
            rt.requesting = true;
            rt.idle_since = Some(now);
        }
        let result = self.write_running(key, true).await;
        if let Some(rt) = self.state.lock().unwrap().models.get_mut(app_id) {
            rt.requesting = false;
        }
        result.map(|_| ())
    }

    async fn engine_failed(&self, spec: &SpecView, reason: String) {
        let now = self.clock.now();
        let name = served_name_of(spec);
        let backoff = {
            let mut st = self.state.lock().unwrap();
            let rt = st.models.entry(spec.app_id.clone()).or_default();
            rt.backoff_secs = if rt.backoff_secs == 0 { BACKOFF_INITIAL_SECS } else { (rt.backoff_secs * 2).min(BACKOFF_MAX_SECS) };
            rt.backoff_until = now + rt.backoff_secs;
            rt.last_error = Some(reason.clone());
            rt.ready = false;
            rt.activated_at = None;
            rt.manual = false;
            rt.backoff_secs
        };
        log::warn!("{name}: start failed ({reason}); request released, new requests fail for {backoff} s");
        if let Err(e) = self.write_running(&spec.key, false).await {
            log::warn!("{name}: could not release the request: {e}");
        }
    }

    pub(crate) fn engine_unreachable(&self, app_id: &str) {
        let now = self.clock.now();
        if let Some(rt) = self.state.lock().unwrap().models.get_mut(app_id) {
            rt.ready = false;
            rt.activated_at = Some(now);
        }
    }

    async fn probe(&self, port: u16) -> bool {
        let url = format!("http://127.0.0.1:{port}/health");
        matches!(
            self.http.get(&url).timeout(self.config.health_timeout).send().await,
            Ok(resp) if resp.status() == reqwest::StatusCode::OK
        )
    }

    pub(crate) fn engine_port(spec: &SpecView, inst: Option<&InstanceView>) -> u16 {
        inst.and_then(|i| i.engine_port).unwrap_or_else(|| model_engine_port(spec.app_index))
    }

    // ------------------------------------------------------------------
    // estimates (§4.9 resource rules)
    // ------------------------------------------------------------------

    /// When a model holding pool memory gives it back; None: never (keep_loaded).
    pub(crate) fn release_at(&self, spec: &SpecView, now: u64) -> Option<u64> {
        if self.load_policy(&spec.app_id) == LoadPolicy::KeepLoaded {
            return None;
        }
        if !spec.running {
            return Some(now);
        }
        let idle = self.idle_secs(&spec.app_id);
        let st = self.state.lock().unwrap();
        match st.models.get(&spec.app_id) {
            Some(rt) if rt.ready && rt.in_flight == 0 && rt.waiters == 0 => Some(rt.idle_since.unwrap_or(now) + idle),
            _ => Some(now + idle),
        }
    }

    pub(crate) fn estimate(&self, snap: &Snapshot, spec: &SpecView, now: u64) -> Estimate {
        let section = spec.model.as_ref().expect("served specs have run settings");
        // The scheduler's rule: a started instance keeps its allocation; a stopped one only while its node takes models,
        // it still matches the current need (a new measurement or new settings change it) and fits the node's pools;
        // otherwise it is placed again. Reading a stale allocation here said "fits now" while the scheduler could not
        // start it.
        let placed = snap.instance(spec).and_then(|i| {
            let alloc = i.alloc.as_ref()?;
            let holds = i.started
                || (snap.usable.contains(&i.node_id)
                    && alloc_still_valid(&snap.pools(&i.node_id), alloc, section.need_mb, section.need_host_mb, &section.device));
            holds.then(|| (i.node_id.clone(), alloc.reservations.clone()))
        });
        let unplaced = |availability, node_id: Option<&String>, node_off| Estimate {
            availability,
            node_id: node_id.cloned(),
            wanted: Vec::new(),
            blockers: Vec::new(),
            node_off,
        };
        let (node_id, wanted) = match placed {
            Some(p) => p,
            None if snap.usable.is_empty() => return unplaced(Availability::Never, snap.nodes.first(), true),
            None => match choose_node(&snap.node_pools(), section.need_mb, section.need_host_mb, &section.device) {
                Some(choice) => (choice.node_id, choice.placement.reservations),
                // The node has not reported model hardware yet: the scheduler places it once it does.
                None if snap.statuses.is_empty() => return unplaced(Availability::Now, None, false),
                None => return unplaced(Availability::Never, snap.nodes.first(), false),
            },
        };
        let pools = snap.pools(&node_id);
        if pools.is_empty() {
            return Estimate { availability: Availability::Now, node_id: Some(node_id), wanted, blockers: Vec::new(), node_off: false };
        }
        // Requests are activated first come first served (`plan_activations`): one that came earlier takes its memory
        // first, and a model not requested yet comes after every open request.
        let turn = (if spec.running { section.requested_at } else { u64::MAX }, spec.app_id.as_str());
        let mut occupants = Vec::new();
        let mut blockers = Vec::new();
        for other in snap.served() {
            if other.app_id == spec.app_id {
                continue;
            }
            let Some(inst) = snap.instance(other).filter(|i| i.node_id == node_id) else {
                continue;
            };
            let ahead = !inst.started
                && other.running
                && other.model.as_ref().is_some_and(|m| (m.requested_at, other.app_id.as_str()) < turn);
            if !inst.started && !ahead {
                continue;
            }
            let Some(alloc) = inst.alloc.as_ref() else {
                continue;
            };
            // As the scheduler books it: a running instance holds its current need when that grew past its allocation.
            let reservations = match other.model.as_ref() {
                Some(m) if inst.started => alloc.held_reservations(m.need_mb, m.need_host_mb),
                _ => alloc.reservations.clone(),
            };
            let release_at = self.release_at(other, now);
            if reservations.iter().any(|r| wanted.iter().any(|w| w.pool == r.pool)) {
                blockers.push(LmBlocker { served_name: served_name_of(other), app_id: other.app_id.clone(), release_at });
            }
            occupants.push(Occupant { app_id: other.app_id.clone(), reservations, release_at });
        }
        let availability = earliest_available(&pools, &wanted, &occupants, now);
        Estimate { availability, node_id: Some(node_id), wanted, blockers, node_off: false }
    }

    /// Models holding memory that a requested model is waiting for: it cannot be placed now and shares their pools.
    /// Waiting means requests wait for it, or `model.load` / `keep_loaded` asked for it.
    fn held_from_waiters(&self, snap: &Snapshot, now: u64) -> BTreeSet<String> {
        let mut held = BTreeSet::new();
        for spec in snap.served() {
            if !spec.running || snap.instance(spec).is_some_and(|i| i.started) {
                continue;
            }
            let wanted = self.load_policy(&spec.app_id) == LoadPolicy::KeepLoaded
                || self
                    .state
                    .lock()
                    .unwrap()
                    .models
                    .get(&spec.app_id)
                    .is_some_and(|rt| rt.waiters > 0 || rt.requesting || rt.manual);
            if !wanted {
                continue;
            }
            let est = self.estimate(snap, spec, now);
            if est.availability != Availability::Now {
                held.extend(est.blockers.into_iter().map(|b| b.app_id));
            }
        }
        held
    }

    pub(crate) fn describe_wait(&self, spec: &SpecView, est: &Estimate, now: u64) -> String {
        let name = served_name_of(spec);
        let need = spec.model.as_ref().map(|m| m.need_mb).unwrap_or(0);
        let node = est.node_id.as_deref().unwrap_or("any node");
        let pools: Vec<String> = est.wanted.iter().map(|w| format!("{} MiB in {}", w.mb, w.pool)).collect();
        let wants = if pools.is_empty() { format!("{need} MiB") } else { pools.join(" + ") };
        if est.node_off {
            return format!("{name} cannot be loaded: local models are turned off on {node}, or the node is not ready");
        }
        if est.blockers.is_empty() {
            return match est.availability {
                Availability::Never => format!("{name} needs {wants}, more than {node} can hold"),
                _ => format!("{name} needs {wants} on {node}"),
            };
        }
        let held: Vec<String> = est
            .blockers
            .iter()
            .map(|b| match b.release_at {
                None => format!("{} (stays loaded)", b.served_name),
                Some(t) => format!("{} (until {t}, in {} s)", b.served_name, t.saturating_sub(now)),
            })
            .collect();
        format!("{name} needs {wants} on {node}, held by {}", held.join(", "))
    }

    // ------------------------------------------------------------------
    // the background passes
    // ------------------------------------------------------------------

    /// Engine readiness, load timeouts, node failures, idle exit. Runs every `poll`.
    pub async fn tick(self: &Arc<Self>) {
        let busy = {
            let st = self.state.lock().unwrap();
            st.models.values().any(|r| r.waiters > 0 || r.in_flight > 0 || r.requesting || (r.activated_at.is_some() && !r.ready))
        };
        let max_age = if busy { self.config.poll } else { self.config.scan_every.max(self.config.poll) };
        let snap = match self.snapshot(max_age).await {
            Ok(s) => s,
            Err(e) => {
                log::warn!("reading model state failed: {e}");
                return;
            }
        };
        let load_timeout = self.settings().defaults.load_timeout_secs;
        let now = self.clock.now();
        let wanted_back = self.held_from_waiters(&snap, now);
        for spec in snap.served() {
            let section = spec.model.as_ref().unwrap();
            let name = &section.served_name;
            let inst = snap.instance(spec);
            let started = inst.is_some_and(|i| i.started);
            let report = snap.reports.get(&spec.app_id);
            let policy = self.load_policy(&spec.app_id);
            let idle = self.idle_secs(&spec.app_id);
            let mut probe = None;
            let mut fail = None;
            let mut fail_deploy_at = None;
            let mut stop_idle = false;
            let mut reload = false;
            {
                let mut st = self.state.lock().unwrap();
                let rt = st.models.entry(spec.app_id.clone()).or_default();
                rt.ensure_slots(section.parallel);
                if rt.deploy_failed_at.is_some_and(|at| report.is_some_and(|r| r.updated_at > at && deployed(r))) {
                    log::info!("{name}: the node deployed it after its failed deploy; the failure is cleared");
                    rt.deploy_failed_at = None;
                    rt.last_error = None;
                    rt.backoff_until = 0;
                    rt.backoff_secs = 0;
                }
                if !spec.running {
                    rt.activated_at = None;
                    rt.ready = false;
                    rt.manual = false;
                    rt.idle_since = None;
                    if !started && rt.reload_after_stop {
                        rt.reload_after_stop = false;
                        reload = true;
                    } else if !started
                        && policy == LoadPolicy::KeepLoaded
                        && rt.last_error.is_some()
                        && rt.backoff_until != 0
                        && now >= rt.backoff_until
                    {
                        // A keep_loaded model is asked for again once the backoff after its failed start is over.
                        reload = true;
                    }
                } else if !started {
                    rt.activated_at = None;
                    rt.ready = false;
                } else if !rt.ready {
                    let since = rt.activated_at.get_or_insert(now);
                    // The node starts an engine that exited again after its backoff: loading counts from that start.
                    if let Some(started_at) = report.map(|r| r.last_start_at).filter(|t| *t > *since) {
                        *since = started_at;
                    }
                    let activated = *since;
                    if let Some(reason) = node_failure(report, section.requested_at) {
                        fail_deploy_at = report.filter(|r| r.failure == Some(ModelFailure::Deploy)).map(|r| r.updated_at);
                        fail = Some(reason);
                    } else if now.saturating_sub(activated) > load_timeout {
                        fail = Some(format!("loading did not finish within {load_timeout} s"));
                    } else if reports_running(report) {
                        probe = Some(Self::engine_port(spec, inst));
                    }
                }
                if spec.running
                    && policy == LoadPolicy::OnDemand
                    && rt.in_flight == 0
                    && rt.waiters == 0
                    && !rt.requesting
                    && (rt.ready || (!started && !rt.manual))
                {
                    let since = *rt.idle_since.get_or_insert(now);
                    // A loaded model stays past its idle time until another model waits for its memory (V9);
                    // a request that never started is withdrawn.
                    stop_idle = now >= since + idle && (!rt.ready || wanted_back.contains(&spec.app_id));
                }
            }
            if let Some(reason) = fail {
                self.engine_failed(spec, reason).await;
                if let Some(rt) = self.state.lock().unwrap().models.get_mut(&spec.app_id) {
                    rt.deploy_failed_at = fail_deploy_at;
                }
                continue;
            }
            if let Some(port) = probe {
                if self.probe(port).await {
                    let mut st = self.state.lock().unwrap();
                    let rt = st.models.entry(spec.app_id.clone()).or_default();
                    if rt.activated_at.is_some() {
                        rt.ready = true;
                        rt.last_error = None;
                        rt.deploy_failed_at = None;
                        rt.backoff_secs = 0;
                        if rt.in_flight == 0 && rt.waiters == 0 {
                            rt.idle_since = Some(now);
                        }
                        log::info!("{name}: engine ready on port {port}");
                    }
                }
            }
            if stop_idle {
                log::info!("{name}: unused for {idle} s and its memory is wanted, releasing it");
                if let Err(e) = self.write_running(&spec.key, false).await {
                    log::warn!("{name}: idle release failed: {e}");
                }
            }
            if reload {
                if let Err(e) = self.request_load(&spec.key, &spec.app_id, true).await {
                    log::warn!("{name}: reload failed: {e}");
                }
            }
        }
    }

    /// Discovers installed / removed model Apps, fills run settings, keeps node settings and
    /// measured memory in step, and tells AICC when the inventory changed.
    pub async fn scan(self: &Arc<Self>) {
        let snap = match self.snapshot(Duration::ZERO).await {
            Ok(s) => s,
            Err(e) => {
                log::warn!("scanning model Apps failed: {e}");
                return;
            }
        };
        let now = self.clock.now();
        let first = {
            let mut st = self.state.lock().unwrap();
            let first = !st.booted;
            st.booted = true;
            first
        };
        if first {
            let mut st = self.state.lock().unwrap();
            for spec in snap.served() {
                if spec.running {
                    st.models.entry(spec.app_id.clone()).or_default().idle_since = Some(now);
                }
                if self.load_policy(&spec.app_id) == LoadPolicy::KeepLoaded {
                    st.keep_pending.insert(spec.app_id.clone());
                }
            }
        }

        let mut changed = self.fill_new(&snap).await;
        changed |= self.refresh_contents(&snap).await;
        changed |= self.apply_measured(&snap).await;
        let snap = if changed {
            match self.snapshot(Duration::ZERO).await {
                Ok(s) => s,
                Err(_) => return,
            }
        } else {
            snap
        };

        let pending: Vec<String> = std::mem::take(&mut self.state.lock().unwrap().keep_pending).into_iter().collect();
        for app_id in pending {
            let Some(spec) = snap.served_app(&app_id) else { continue };
            if !spec.running && self.load_policy(&app_id) == LoadPolicy::KeepLoaded {
                log::info!("{}: keep_loaded, requesting it", served_name_of(spec));
                if let Err(e) = self.request_load(&spec.key, &app_id, true).await {
                    log::warn!("{}: keep_loaded request failed: {e}", served_name_of(spec));
                }
            }
        }

        {
            let served: BTreeSet<String> = snap.served().into_iter().map(|s| s.app_id.clone()).collect();
            let mut st = self.state.lock().unwrap();
            st.models.retain(|app_id, rt| served.contains(app_id) || rt.in_flight > 0 || rt.waiters > 0);
            let installed: BTreeSet<&str> = snap.specs.iter().map(|s| s.app_id.as_str()).collect();
            st.fill_errors.retain(|app_id, _| installed.contains(app_id.as_str()));
        }

        let node = &self.config.node_id;
        if let Err(e) = self.ensure_node_settings(node).await {
            log::warn!("{node}: model runtime settings: {e}");
        }
        self.check_inventory(&snap);
    }

    /// Creating a node's settings is what turns model hardware detection on there; only the node this service runs on
    /// gets them.
    pub(crate) async fn ensure_node_settings(&self, node: &str) -> Result<buckyos_api::ModelRuntimeSettings, CpError> {
        if let Some(settings) = self.cp.runtime_settings(node).await? {
            return Ok(settings);
        }
        let settings = buckyos_api::ModelRuntimeSettings::default();
        if let Err(e) = self.cp.put_runtime_settings(node, &settings, true).await {
            if let Some(existing) = self.cp.runtime_settings(node).await? {
                return Ok(existing);
            }
            return Err(e);
        }
        log::info!("{node}: local model detection turned on");
        Ok(settings)
    }

    async fn fill_new(&self, snap: &Snapshot) -> bool {
        let mut taken: Vec<String> =
            snap.specs.iter().filter_map(|s| s.model.as_ref().map(|m| m.served_name.clone())).collect();
        let mut groups: BTreeMap<&str, Vec<&SpecView>> = BTreeMap::new();
        for spec in &snap.specs {
            groups.entry(spec.app_id.as_str()).or_default().push(spec);
        }
        let mut unfilled: Vec<&SpecView> = groups
            .values()
            .filter(|g| g.iter().all(|s| s.model.is_none()))
            .filter_map(|g| g.iter().copied().min_by(|a, b| install_order(a).cmp(&install_order(b))))
            .collect();
        unfilled.sort_by(|a, b| install_order(a).cmp(&install_order(b)).then_with(|| a.app_id.cmp(&b.app_id)));
        let mut changed = false;
        for spec in unfilled {
            match self.fill(snap, spec, &taken).await {
                Ok(name) => {
                    taken.push(name);
                    changed = true;
                    let mut st = self.state.lock().unwrap();
                    st.fill_errors.remove(&spec.app_id);
                    if self.load_policy(&spec.app_id) == LoadPolicy::KeepLoaded {
                        st.keep_pending.insert(spec.app_id.clone());
                    }
                }
                Err(e) => {
                    log::warn!("{}: run settings not filled: {e}", spec.app_id);
                    self.state.lock().unwrap().fill_errors.insert(spec.app_id.clone(), e);
                }
            }
        }
        changed
    }

    async fn fill(&self, snap: &Snapshot, spec: &SpecView, taken: &[String]) -> Result<String, String> {
        let pkg = spec.pkg_objid.as_deref().ok_or("the AppDoc pins no weight PackageMeta (pkg_list.model.pkg_objid)")?;
        let meta = self.package_meta(pkg).await?;
        let info = &meta.info;
        // Chosen at deploy time, else recommended, else the first engine that serves it (§4.8).
        let chosen = self
            .settings()
            .models
            .get(&spec.app_id)
            .and_then(|m| m.engine.clone())
            .filter(|e| buckyos_api::engine_desc(e).is_some_and(|d| d.serves(&info.format, info.mode)));
        let engine = match chosen {
            Some(engine) => engine,
            None => {
                let variant = buckyos_api::DeployVariant {
                    app_did: spec.app_did.clone(),
                    app_id: spec.app_id.clone(),
                    variant: info.variant.clone(),
                    format: info.format.clone(),
                    mode: info.mode,
                    size_bytes: meta.size_bytes,
                    need_mb: meta.need_mb(info.defaults.ctx_size),
                };
                let options = buckyos_api::deploy_options(&[variant], &snap.deploy_nodes(), false);
                buckyos_api::default_engine_for(&options, &spec.app_did, &info.format, info.mode)
                    .ok_or_else(|| format!("no engine serves the `{}` format in {:?} mode", info.format, info.mode))?
            }
        };
        let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
        let served_name = served_name_for(&info.catalog.id, &info.variant, &taken);
        let section = ModelSpecSection {
            content: meta.content.clone(),
            format: info.format.clone(),
            mode: info.mode,
            files: info.files.clone(),
            catalog: info.catalog.clone(),
            variant: info.variant.clone(),
            engine: engine.to_string(),
            device: DEVICE_AUTO.to_string(),
            served_name: served_name.clone(),
            need_mb: meta.need_mb(info.defaults.ctx_size),
            need_host_mb: 0,
            ctx_size: info.defaults.ctx_size,
            parallel: info.defaults.parallel,
            api_key: random_key(),
            requested_at: 0,
        };
        self.cp.write_spec(&spec.key, spec.revision, None, &section).await.map_err(|e| e.to_string())?;
        self.invalidate().await;
        log::info!("{}: served as `{served_name}` with {engine}", spec.app_id);
        Ok(served_name)
    }

    /// After an upgrade that replaced the weights, the run settings follow the new PackageMeta.
    async fn refresh_contents(&self, snap: &Snapshot) -> bool {
        let mut changed = false;
        for spec in snap.served() {
            let section = spec.model.as_ref().unwrap();
            let Some(pkg) = spec.pkg_objid.as_deref() else { continue };
            let Ok(meta) = self.package_meta(pkg).await else { continue };
            if meta.content == section.content {
                continue;
            }
            let result = self
                .edit_spec(&spec.key, |_, _, model| {
                    if model.content == meta.content {
                        return false;
                    }
                    model.content = meta.content.clone();
                    model.format = meta.info.format.clone();
                    model.mode = meta.info.mode;
                    model.files = meta.info.files.clone();
                    model.catalog = meta.info.catalog.clone();
                    model.variant = meta.info.variant.clone();
                    model.need_mb = meta.need_mb(model.ctx_size);
                    model.need_host_mb = 0;
                    if !buckyos_api::engine_desc(&model.engine).is_some_and(|e| e.serves(&model.format, model.mode)) {
                        if let Some(engine) = engines_for(&model.format, model.mode, false).first() {
                            model.engine = engine.id.to_string();
                        }
                    }
                    true
                })
                .await;
            match result {
                Ok(true) => {
                    log::info!("{}: new weights {}", section.served_name, meta.content);
                    changed = true;
                }
                Ok(false) => {}
                Err(e) => log::warn!("{}: new weights not applied: {e}", section.served_name),
            }
        }
        changed
    }

    /// The node measured what a model really takes: later requests ask for that. Of a run wholly on a GPU (`gpu`
    /// tier) the part that stayed in system memory is written as `need_host_mb`.
    async fn apply_measured(&self, snap: &Snapshot) -> bool {
        let mut changed = false;
        for spec in snap.served() {
            let section = spec.model.as_ref().unwrap();
            let Some(report) = snap.reports.get(&spec.app_id) else { continue };
            let Some(measured) = report.measured_mb.filter(|mb| *mb > 0) else { continue };
            // Only a measurement of a run with the current settings counts.
            let Some(inst) = snap.instance(spec) else { continue };
            let Some(alloc) = inst.alloc.as_ref() else { continue };
            let Some(ran) = alloc.spec.as_ref() else { continue };
            if ran.engine != section.engine
                || ran.ctx_size != section.ctx_size
                || ran.parallel != section.parallel
                || ran.content != section.content
            {
                continue;
            }
            // The host part only of a ready run under this allocation: a stopped instance may have been placed again
            // since the reading.
            let host = report
                .measured_gpu_mb
                .filter(|_| inst.started && report.state == ModelNodeState::Ready && alloc.tier == PlacementTier::Gpu)
                .map(|gpu| measured.saturating_sub(gpu));
            // An engine takes more memory on first use (the TTS codec, the vision encoder), so a reading may lower
            // the reservation only once this run has served a request, is idle and was measured after that last use; a
            // larger reading counts at once. The host part follows the same rule.
            let lowers = measured < section.need_mb || host.is_some_and(|mb| mb < section.need_host_mb);
            let served = lowers
                && self.state.lock().unwrap().models.get(&spec.app_id).is_some_and(|rt| {
                    rt.in_flight == 0
                        && rt.last_used_at.is_some_and(|used| used >= report.last_start_at && report.measured_at > used)
                });
            let need_mb = if measured > section.need_mb || served { measured } else { section.need_mb };
            let need_host_mb = match host {
                Some(mb) if mb > section.need_host_mb || served => mb,
                _ => section.need_host_mb,
            };
            if (need_mb, need_host_mb) == (section.need_mb, section.need_host_mb) {
                continue;
            }
            let result = self
                .edit_spec(&spec.key, |_, _, model| {
                    if (model.need_mb, model.need_host_mb) == (need_mb, need_host_mb) {
                        return false;
                    }
                    model.need_mb = need_mb;
                    model.need_host_mb = need_host_mb;
                    true
                })
                .await;
            match result {
                Ok(true) => {
                    let host = if need_host_mb > 0 { format!(", {need_host_mb} MiB of it in system memory") } else { String::new() };
                    log::info!("{}: measured {need_mb} MiB{host}, requests now reserve that", section.served_name);
                    changed = true;
                }
                Ok(false) => {}
                Err(e) => log::warn!("{}: measured memory not written: {e}", section.served_name),
            }
        }
        changed
    }

    pub(crate) fn check_inventory(&self, snap: &Snapshot) {
        let inventory: Vec<String> = snap
            .served()
            .into_iter()
            .map(|s| {
                let m = s.model.as_ref().unwrap();
                format!("{}|{}|{}|{:?}|{}|{}|{}", m.served_name, s.app_id, m.engine, m.mode, m.ctx_size, m.parallel, m.content)
            })
            .collect();
        let mut st = self.state.lock().unwrap();
        if st.inventory.as_ref() != Some(&inventory) {
            st.inventory = Some(inventory);
            drop(st);
            self.inventory_changed.notify_one();
        }
    }

    pub fn spawn_loops(self: &Arc<Self>, aicc: Arc<dyn crate::aicc::AiccPort>) -> Vec<JoinHandle<()>> {
        let scan = {
            let svc = self.clone();
            tokio::spawn(async move {
                loop {
                    svc.scan().await;
                    tokio::time::sleep(svc.config.scan_every).await;
                }
            })
        };
        let tick = {
            let svc = self.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(svc.config.poll).await;
                    svc.tick().await;
                }
            })
        };
        let aicc = tokio::spawn(crate::aicc::run(self.clone(), aicc));
        vec![scan, tick, aicc]
    }

    // ------------------------------------------------------------------
    // waiting for an engine (§4.9 steps 2–8)
    // ------------------------------------------------------------------

    /// The latest time a request that arrives now may wait for its engine.
    pub(crate) fn request_deadline(&self) -> u64 {
        self.clock.now() + self.settings().defaults.start_deadline_secs
    }

    pub(crate) async fn acquire(self: &Arc<Self>, app_id: &str, deadline: u64) -> Result<Lease, EntryError> {
        let guard = WaiterGuard::new(self.clone(), app_id);
        let result = self.wait_for_engine(app_id, deadline).await;
        guard.finish().await;
        result
    }

    async fn wait_for_engine(self: &Arc<Self>, app_id: &str, deadline: u64) -> Result<Lease, EntryError> {
        loop {
            let snap = self
                .snapshot(self.config.poll)
                .await
                .map_err(|e| EntryError::new(503, "service_unavailable", format!("model state unavailable: {e}")))?;
            let Some(spec) = snap.served_app(app_id) else {
                return Err(EntryError::new(404, buckyos_api::LM_ERR_MODEL_NOT_INSTALLED, format!("{app_id} is not installed")));
            };
            let section = spec.model.as_ref().unwrap();
            let name = section.served_name.as_str();
            let inst = snap.instance(spec);
            let now = self.clock.now();
            let (state, failed, slots) = {
                let mut st = self.state.lock().unwrap();
                let rt = st.models.entry(app_id.to_string()).or_default();
                rt.ensure_slots(section.parallel);
                let failed = (rt.backoff_until > now).then(|| rt.last_error.clone().unwrap_or_default());
                (derive_state(spec, inst, Some(rt)), failed, rt.slots.clone())
            };
            if let Some(reason) = failed {
                let reason = match snap.reports.get(app_id).and_then(|r| r.reason.clone()) {
                    Some(node) if !reason.contains(&node) => format!("{reason}; node: {node}"),
                    _ => reason,
                };
                return Err(EntryError::new(502, buckyos_api::LM_ERR_ENGINE_FAILED, format!("{name} failed to start: {reason}")));
            }
            match state {
                LmModelState::Ready | LmModelState::Busy => {
                    if let Ok(Ok(permit)) = tokio::time::timeout(self.config.poll, slots.acquire_owned()).await {
                        return Ok(self.lease(spec, inst, permit));
                    }
                    if self.clock.now() >= deadline {
                        let mut e = EntryError::new(
                            503,
                            buckyos_api::LM_ERR_RESOURCE_BUSY,
                            format!("all {} slots of {name} stayed busy", section.parallel),
                        );
                        e.retry_after = Some(10);
                        return Err(e);
                    }
                    continue;
                }
                LmModelState::Stopped | LmModelState::Failed => {
                    let est = self.estimate(&snap, spec, now);
                    self.judge(spec, &est, now, deadline)?;
                    if let Err(e) = self.request_load(&spec.key, app_id, false).await {
                        log::warn!("{name}: resource request failed: {e}");
                    }
                }
                LmModelState::Waiting => {
                    let est = self.estimate(&snap, spec, now);
                    self.judge(spec, &est, now, deadline)?;
                    if now >= deadline {
                        let mut e = EntryError::new(503, buckyos_api::LM_ERR_RESOURCE_BUSY, self.describe_wait(spec, &est, now));
                        e.retry_after = Some(10);
                        return Err(e);
                    }
                }
                LmModelState::Stopping => {
                    if now >= deadline {
                        let mut e = EntryError::new(503, buckyos_api::LM_ERR_RESOURCE_BUSY, format!("{name} is still stopping"));
                        e.retry_after = Some(10);
                        return Err(e);
                    }
                }
                LmModelState::Starting => {
                    if now >= deadline {
                        let mut e = EntryError::new(
                            503,
                            buckyos_api::LM_ERR_MODEL_LOAD_TIMEOUT,
                            format!("{name} is still loading; it keeps loading, retry later"),
                        );
                        e.retry_after = Some(30);
                        return Err(e);
                    }
                }
            }
            tokio::time::sleep(self.config.poll).await;
        }
    }

    /// Never → insufficient_memory; later than the budget → resource_busy (with who holds it).
    fn judge(&self, spec: &SpecView, est: &Estimate, now: u64, deadline: u64) -> Result<(), EntryError> {
        match est.availability {
            Availability::Never => {
                Err(EntryError::new(503, buckyos_api::LM_ERR_INSUFFICIENT_MEMORY, self.describe_wait(spec, est, now)))
            }
            Availability::At(t) if t > deadline => {
                let mut e = EntryError::new(503, buckyos_api::LM_ERR_RESOURCE_BUSY, self.describe_wait(spec, est, now));
                e.retry_after = Some(t.saturating_sub(now).max(1));
                Err(e)
            }
            _ => Ok(()),
        }
    }

    fn lease(self: &Arc<Self>, spec: &SpecView, inst: Option<&InstanceView>, permit: OwnedSemaphorePermit) -> Lease {
        let now = self.clock.now();
        {
            let mut st = self.state.lock().unwrap();
            let rt = st.models.entry(spec.app_id.clone()).or_default();
            rt.in_flight += 1;
            rt.idle_since = None;
            rt.last_used_at = Some(now);
        }
        let section = spec.model.as_ref().unwrap();
        Lease {
            svc: self.clone(),
            app_id: spec.app_id.clone(),
            served_name: section.served_name.clone(),
            port: Self::engine_port(spec, inst),
            engine_key: section.api_key.clone(),
            _permit: permit,
        }
    }

    async fn release_waiter(&self, app_id: &str) {
        let candidate = {
            let mut st = self.state.lock().unwrap();
            let Some(rt) = st.models.get_mut(app_id) else { return };
            rt.waiters = rt.waiters.saturating_sub(1);
            rt.waiters == 0 && rt.in_flight == 0 && !rt.manual && !rt.requesting
        };
        if !candidate || self.load_policy(app_id) == LoadPolicy::KeepLoaded {
            return;
        }
        let Ok(snap) = self.snapshot(Duration::ZERO).await else { return };
        let Some(spec) = snap.served_app(app_id) else { return };
        if !spec.running || snap.instance(spec).is_some_and(|i| i.started) {
            return;
        }
        if self.state.lock().unwrap().models.get(app_id).is_some_and(|rt| rt.waiters > 0 || rt.manual) {
            return;
        }
        log::info!("{}: nobody waits for it any more, request withdrawn", served_name_of(spec));
        if let Err(e) = self.write_running(&spec.key, false).await {
            log::warn!("{}: withdrawing the request failed: {e}", served_name_of(spec));
        }
    }

    #[cfg(test)]
    pub(crate) fn waiters(&self, app_id: &str) -> u32 {
        self.state.lock().unwrap().models.get(app_id).map(|r| r.waiters).unwrap_or(0)
    }

    #[cfg(test)]
    pub(crate) fn is_ready(&self, app_id: &str) -> bool {
        self.state.lock().unwrap().models.get(app_id).is_some_and(|r| r.ready)
    }
}

/// A request holding one of the model's concurrency slots until its response is done.
pub struct Lease {
    svc: Arc<LocalModels>,
    pub app_id: String,
    pub served_name: String,
    pub port: u16,
    pub engine_key: String,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let now = self.svc.clock.now();
        if let Some(rt) = self.svc.state.lock().unwrap().models.get_mut(&self.app_id) {
            rt.in_flight = rt.in_flight.saturating_sub(1);
            rt.last_used_at = Some(now);
            if rt.in_flight == 0 {
                rt.idle_since = Some(now);
            }
        }
    }
}

/// Counts a request waiting for its model; when the caller goes away (the future is dropped)
/// and nobody else waits, the request is withdrawn.
struct WaiterGuard {
    svc: Arc<LocalModels>,
    app_id: String,
    done: bool,
}

impl WaiterGuard {
    fn new(svc: Arc<LocalModels>, app_id: &str) -> Self {
        svc.state.lock().unwrap().models.entry(app_id.to_string()).or_default().waiters += 1;
        Self { svc, app_id: app_id.to_string(), done: false }
    }

    async fn finish(mut self) {
        self.done = true;
        self.svc.release_waiter(&self.app_id).await;
    }
}

impl Drop for WaiterGuard {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let svc = self.svc.clone();
            let app_id = std::mem::take(&mut self.app_id);
            handle.spawn(async move { svc.release_waiter(&app_id).await });
        }
    }
}
