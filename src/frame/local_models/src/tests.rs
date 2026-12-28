//! The §8 entry tests against a fake control plane: a fake scheduler that binds and activates
//! with the shared placement functions, a manual clock, and stub engines on real ports.

use crate::aicc::AiccPort;
use crate::control::{Clock, ControlPlane, CpError, CpResult, InstanceView, SpecView};
use crate::entry::HttpBody;
use crate::server::{dispatch, Caller};
use crate::service::{LocalModels, NoCatalog, ServiceConfig};
use async_trait::async_trait;
use axum::extract::State;
use buckyos_api::{
    choose_node, model_node_usable, plan_activations, pool_caps, AiccPolicy, EngineNodeStatus, LedgerApp,
    LmDeployState, LmModelEntry, LmModelSetRequest, LmModelState, LoadPolicy, LocalModelsDefaults,
    LocalModelsSettings, ModelDeployProgress, ModelEntrySettings, ModelFailure, ModelInstanceAlloc, ModelNodeReport,
    ModelNodeState, ModelPool, ModelRuntimeSettings, ModelRuntimeStatus, ModelSpecSection, NodePools, PlacementTier,
    PoolKind, PolicyBody, PolicySource, PolicySubject, PolicyUpsertRequest, PriceEntry, PriceGetResponse, PriceUpdateRequest,
    ProviderVisibility, ENGINE_LLAMA_CPP, ENGINE_TEST, LOCAL_MODELS_INFER_PATH, LOCAL_MODELS_SETTINGS_SCHEMA,
};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinHandle;

const NODE: &str = "ood1";
const KEY: &str = "entry-key";
const T0: u64 = 1_000_000;

// ----------------------------------------------------------------------------
// stub engine
// ----------------------------------------------------------------------------

struct Stub {
    port: u16,
    up: AtomicBool,
    fail_load: AtomicBool,
    engine: Mutex<String>,
    key: Mutex<String>,
    hits: AtomicU32,
}

async fn start_stub() -> Arc<Stub> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stub = Arc::new(Stub {
        port: listener.local_addr().unwrap().port(),
        up: AtomicBool::new(false),
        fail_load: AtomicBool::new(false),
        engine: Mutex::new(String::new()),
        key: Mutex::new(String::new()),
        hits: AtomicU32::new(0),
    });
    let app = axum::Router::new()
        .route("/health", axum::routing::get(health))
        .route("/v1/chat/completions", axum::routing::post(infer))
        .route("/v1/embeddings", axum::routing::post(infer))
        .route("/v1/audio/speech", axum::routing::post(infer))
        .route("/chat/completions", axum::routing::post(infer))
        .route("/test/echo", axum::routing::post(infer))
        .with_state(stub.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    stub
}

async fn health(State(stub): State<Arc<Stub>>) -> http::StatusCode {
    if stub.up.load(Ordering::SeqCst) {
        http::StatusCode::OK
    } else {
        http::StatusCode::SERVICE_UNAVAILABLE
    }
}

async fn infer(State(stub): State<Arc<Stub>>, uri: http::Uri, headers: http::HeaderMap, body: Bytes) -> (http::StatusCode, String) {
    let expected = format!("Bearer {}", stub.key.lock().unwrap());
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
        return (http::StatusCode::UNAUTHORIZED, "{}".to_string());
    }
    if !stub.up.load(Ordering::SeqCst) {
        return (http::StatusCode::SERVICE_UNAVAILABLE, "{}".to_string());
    }
    stub.hits.fetch_add(1, Ordering::SeqCst);
    let model = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v.get("model").cloned()).unwrap_or(Value::Null);
    let engine = stub.engine.lock().unwrap().clone();
    (http::StatusCode::OK, json!({"engine": engine, "path": uri.path(), "model": model, "port": stub.port}).to_string())
}

// ----------------------------------------------------------------------------
// fake control plane + scheduler + node
// ----------------------------------------------------------------------------

/// What the node does to an engine when its instance's target changes.
enum EngineOp {
    Stop(String),
    Start { app_id: String, engine: String, key: String },
}

#[derive(Default)]
struct World {
    specs: BTreeMap<String, SpecView>,
    instances: BTreeMap<String, InstanceView>,
    statuses: BTreeMap<String, ModelRuntimeStatus>,
    node_settings: BTreeMap<String, ModelRuntimeSettings>,
    device_states: BTreeMap<String, String>,
    reports: BTreeMap<String, ModelNodeReport>,
    metas: BTreeMap<String, Value>,
    settings: Option<LocalModelsSettings>,
    stubs: BTreeMap<String, Arc<Stub>>,
    /// (spec key, running) for every write that changed the state.
    state_writes: Vec<(String, bool)>,
    paused: bool,
    /// The scheduler reads the specs a round late and the node acts on targets and publishes reports a round late.
    lag: bool,
    seen_specs: Vec<SpecView>,
    pending_ops: Vec<EngineOp>,
    pending_reports: BTreeMap<String, ModelNodeReport>,
    /// Control plane calls by method.
    calls: BTreeMap<&'static str, u32>,
    /// The node's clock: it reports `Starting` with `last_start_at` when it starts an engine.
    clock: Option<Arc<FakeClock>>,
    /// The node publishes no reports.
    silent: bool,
}

#[derive(Default)]
struct FakeCp {
    w: Mutex<World>,
}

impl FakeCp {
    fn world(&self, call: &'static str) -> std::sync::MutexGuard<'_, World> {
        let mut w = self.w.lock().unwrap();
        *w.calls.entry(call).or_default() += 1;
        w
    }
}

#[async_trait]
impl ControlPlane for FakeCp {
    async fn model_specs(&self) -> CpResult<Vec<SpecView>> {
        Ok(self.world("model_specs").specs.values().cloned().collect())
    }
    async fn spec(&self, key: &str) -> CpResult<Option<SpecView>> {
        Ok(self.world("spec").specs.get(key).cloned())
    }
    async fn write_spec(&self, key: &str, revision: u64, running: Option<bool>, model: &ModelSpecSection) -> CpResult<()> {
        let mut w = self.world("write_spec");
        let spec = w.specs.get_mut(key).ok_or_else(|| CpError::Other("gone".into()))?;
        if spec.revision != revision {
            return Err(CpError::Conflict);
        }
        spec.revision += 1;
        spec.model = Some(model.clone());
        if let Some(running) = running {
            if spec.running != running {
                spec.running = running;
                w.state_writes.push((key.to_string(), running));
            }
        }
        Ok(())
    }
    async fn instances(&self) -> CpResult<Vec<InstanceView>> {
        Ok(self.world("instances").instances.values().cloned().collect())
    }
    async fn model_nodes(&self) -> CpResult<Vec<String>> {
        Ok(self.world("model_nodes").statuses.keys().cloned().collect())
    }
    async fn device_state(&self, node_id: &str) -> CpResult<Option<String>> {
        Ok(self.world("device_state").device_states.get(node_id).cloned())
    }
    async fn runtime_status(&self, node_id: &str) -> CpResult<Option<ModelRuntimeStatus>> {
        Ok(self.world("runtime_status").statuses.get(node_id).cloned())
    }
    async fn runtime_settings(&self, node_id: &str) -> CpResult<Option<ModelRuntimeSettings>> {
        Ok(self.world("runtime_settings").node_settings.get(node_id).cloned())
    }
    async fn put_runtime_settings(&self, node_id: &str, settings: &ModelRuntimeSettings, create_only: bool) -> CpResult<()> {
        let mut w = self.world("put_runtime_settings");
        if create_only && w.node_settings.contains_key(node_id) {
            return Err(CpError::Other("exists".into()));
        }
        w.node_settings.insert(node_id.to_string(), settings.clone());
        Ok(())
    }
    async fn model_report(&self, _node_id: &str, app_id: &str) -> CpResult<Option<ModelNodeReport>> {
        Ok(self.world("model_report").reports.get(app_id).cloned())
    }
    async fn stored_package_meta(&self, pkg_objid: &str) -> CpResult<Option<Value>> {
        Ok(self.world("stored_package_meta").metas.get(pkg_objid).cloned())
    }
    async fn load_settings(&self) -> CpResult<Option<LocalModelsSettings>> {
        Ok(self.world("load_settings").settings.clone())
    }
    async fn save_settings(&self, settings: &LocalModelsSettings) -> CpResult<()> {
        self.world("save_settings").settings = Some(settings.clone());
        Ok(())
    }
}

fn runs_as(section: &ModelSpecSection) -> ModelSpecSection {
    ModelSpecSection { requested_at: 0, ..section.clone() }
}

fn usable(w: &World, node: &str) -> bool {
    node == NODE && model_node_usable(w.node_settings.get(node), w.device_states.get(node).map(String::as_str))
}

/// One round of the scheduler (bind, FIFO activation with `plan_activations`, stop; only on the node `local-models`
/// runs on, only while it takes models) and the node (the stub engine follows the instance's target state).
fn schedule(w: &mut World) {
    if w.paused {
        return;
    }
    let current: Vec<SpecView> = w.specs.values().filter(|s| s.model.is_some()).cloned().collect();
    let specs = if w.lag { std::mem::replace(&mut w.seen_specs, current) } else { current };
    let ops = if w.lag {
        let reports = std::mem::take(&mut w.pending_reports);
        w.reports.extend(reports);
        std::mem::take(&mut w.pending_ops)
    } else {
        Vec::new()
    };
    w.instances.retain(|id, _| specs.iter().any(|s| s.app_instance_id() == *id));
    let nodes: Vec<NodePools> = w
        .statuses
        .iter()
        .filter(|(n, _)| usable(w, n))
        .map(|(n, s)| NodePools { node_id: n.clone(), enabled: true, pools: pool_caps(s) })
        .collect();
    for spec in &specs {
        let section = spec.model.as_ref().unwrap();
        let id = spec.app_instance_id();
        let rebind = match w.instances.get(&id) {
            None => true,
            Some(i) => {
                !i.started
                    && i.alloc.as_ref().is_none_or(|a| {
                        a.need_mb != section.need_mb || a.need_host_mb != section.need_host_mb || a.device != section.device
                    })
            }
        };
        if rebind {
            if let Some(choice) = choose_node(&nodes, section.need_mb, section.need_host_mb, &section.device) {
                let mut alloc = ModelInstanceAlloc::from_placement(&choice.placement, section.need_mb, section.need_host_mb, &section.device);
                alloc.spec = Some(runs_as(section));
                let port = w.stubs.get(&spec.app_id).map(|s| s.port);
                w.instances.insert(
                    id.clone(),
                    InstanceView { app_instance_id: id.clone(), node_id: choice.node_id, started: false, engine_port: port, alloc: Some(alloc) },
                );
            }
        }
    }
    let mut next_ops = Vec::new();
    let node_ids: Vec<String> = w.statuses.keys().filter(|n| usable(w, n)).cloned().collect();
    for node in node_ids {
        let pools = pool_caps(&w.statuses[&node]);
        let mut apps = Vec::new();
        let mut stops = Vec::new();
        for spec in &specs {
            let Some(inst) = w.instances.get(&spec.app_instance_id()).filter(|i| i.node_id == node) else { continue };
            if inst.started && !spec.running {
                stops.push(spec.clone());
            }
            apps.push(LedgerApp {
                app_id: inst.app_instance_id.clone(),
                reservations: inst
                    .alloc
                    .as_ref()
                    .map(|a| {
                        let m = spec.model.as_ref().unwrap();
                        if inst.started { a.held_reservations(m.need_mb, m.need_host_mb) } else { a.reservations.clone() }
                    })
                    .unwrap_or_default(),
                running: inst.started,
                wants_running: spec.running,
                requested_at: spec.model.as_ref().unwrap().requested_at,
            });
        }
        for spec in stops {
            w.instances.get_mut(&spec.app_instance_id()).unwrap().started = false;
            next_ops.push(EngineOp::Stop(spec.app_id.clone()));
        }
        for id in plan_activations(&pools, &apps) {
            let spec = specs.iter().find(|s| s.app_instance_id() == id).unwrap().clone();
            let section = spec.model.as_ref().unwrap();
            let inst = w.instances.get_mut(&id).unwrap();
            inst.started = true;
            if let Some(alloc) = inst.alloc.as_mut() {
                alloc.spec = Some(runs_as(section));
            }
            next_ops.push(EngineOp::Start { app_id: spec.app_id.clone(), engine: section.engine.clone(), key: section.api_key.clone() });
        }
    }
    let ops = if w.lag {
        w.pending_ops = next_ops;
        ops
    } else {
        next_ops
    };
    for op in ops {
        match op {
            EngineOp::Stop(app_id) => {
                if let Some(stub) = w.stubs.get(&app_id) {
                    stub.up.store(false, Ordering::SeqCst);
                }
            }
            EngineOp::Start { app_id, engine, key } => {
                // A failed deploy cannot start: the node keeps reporting it.
                let deploy_failed = w.reports.get(&app_id).is_some_and(|r| r.failure == Some(ModelFailure::Deploy));
                if let Some(stub) = w.stubs.get(&app_id) {
                    *stub.engine.lock().unwrap() = engine.clone();
                    *stub.key.lock().unwrap() = key;
                    stub.up.store(!stub.fail_load.load(Ordering::SeqCst), Ordering::SeqCst);
                }
                if !w.silent && !deploy_failed {
                    let now = w.clock.as_ref().map(|c| c.now()).unwrap_or(0);
                    let report = ModelNodeReport { state: ModelNodeState::Starting, engine, last_start_at: now, updated_at: now, ..Default::default() };
                    w.reports.insert(app_id, report);
                }
            }
        }
    }
}

struct FakeClock(AtomicU64);

impl Clock for FakeClock {
    fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct FakeAicc {
    registered: AtomicBool,
    add_failures_left: AtomicU32,
    adds: AtomicU32,
    refreshes: AtomicU32,
    /// The key the instance calls the entry with.
    key: Mutex<String>,
    key_updates: AtomicU32,
    /// Where refresh reads the served models from.
    cp: Mutex<Option<Arc<FakeCp>>>,
    /// Exact model names (`<served_name>@local`) of the last refresh.
    inventory: Mutex<Vec<String>>,
    price_revision: AtomicU64,
    prices: Mutex<BTreeMap<String, Value>>,
    price_updates: AtomicU32,
    policies: Mutex<BTreeMap<String, AiccPolicy>>,
}

#[async_trait]
impl AiccPort for FakeAicc {
    async fn has_instance(&self) -> Result<bool, String> {
        Ok(self.registered.load(Ordering::SeqCst))
    }
    async fn add_instance(&self, api_key: &str) -> Result<(), String> {
        self.adds.fetch_add(1, Ordering::SeqCst);
        assert_eq!(api_key, KEY);
        if self.add_failures_left.load(Ordering::SeqCst) > 0 {
            self.add_failures_left.fetch_sub(1, Ordering::SeqCst);
            return Err("unknown provider profile buckyos-local".into());
        }
        *self.key.lock().unwrap() = api_key.to_string();
        self.registered.store(true, Ordering::SeqCst);
        Ok(())
    }
    async fn update_key(&self, api_key: &str) -> Result<(), String> {
        if !self.registered.load(Ordering::SeqCst) {
            return Err("unknown instance".into());
        }
        self.key_updates.fetch_add(1, Ordering::SeqCst);
        *self.key.lock().unwrap() = api_key.to_string();
        Ok(())
    }
    async fn refresh(&self) -> Result<(), String> {
        if !self.registered.load(Ordering::SeqCst) {
            return Err("unknown instance".into());
        }
        if *self.key.lock().unwrap() != KEY {
            return Err("probe failed: HTTP 401".into());
        }
        if let Some(cp) = self.cp.lock().unwrap().clone() {
            *self.inventory.lock().unwrap() = cp
                .w
                .lock()
                .unwrap()
                .specs
                .values()
                .filter_map(|s| s.model.as_ref().map(|m| format!("{}@local", m.served_name)))
                .collect();
        }
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn prices(&self) -> Result<PriceGetResponse, String> {
        let prices = self.prices.lock().unwrap();
        Ok(PriceGetResponse {
            revision: self.price_revision.load(Ordering::SeqCst),
            entries: prices
                .iter()
                .map(|(k, v)| PriceEntry {
                    entry_key: k.clone(),
                    pricing: v.clone(),
                    note: None,
                    updated_by: String::new(),
                    updated_at_ms: 0,
                })
                .collect(),
            credit_rates: BTreeMap::new(),
            unpriced_models: self
                .inventory
                .lock()
                .unwrap()
                .iter()
                .filter(|m| !prices.contains_key(&format!("exact:{m}")))
                .cloned()
                .collect(),
        })
    }
    async fn update_prices(&self, request: PriceUpdateRequest) -> Result<(), String> {
        if request.expected_revision != self.price_revision.load(Ordering::SeqCst) {
            return Err("revision conflict".into());
        }
        let mut prices = self.prices.lock().unwrap();
        for key in &request.deletes {
            prices.remove(key);
        }
        for input in request.upserts {
            prices.insert(input.entry_key, input.pricing);
        }
        self.price_revision.fetch_add(1, Ordering::SeqCst);
        self.price_updates.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn user_policy(&self, user_id: &str) -> Result<Option<AiccPolicy>, String> {
        Ok(self.policies.lock().unwrap().get(user_id).cloned())
    }
    async fn put_policy(&self, request: PolicyUpsertRequest) -> Result<(), String> {
        let PolicySubject::User(user) = request.draft.subject.clone() else {
            return Err("not a user policy".into());
        };
        assert_eq!(request.draft.source, Some(PolicySource::Admin));
        let mut policies = self.policies.lock().unwrap();
        let version = policies.get(&user).map(|p| p.version);
        if request.expected_version != version {
            return Err("version conflict".into());
        }
        policies.insert(user.clone(), admin_policy(&user, request.draft.enabled, request.draft.body, version.unwrap_or(0) + 1));
        Ok(())
    }
}

fn admin_policy(user: &str, enabled: bool, body: PolicyBody, version: u64) -> AiccPolicy {
    serde_json::from_value(json!({
        "policy_id": format!("admin:user:{user}"),
        "source": "admin",
        "subject": format!("user:{user}"),
        "enabled": enabled,
        "body": body,
        "version": version,
        "created_by": "admin",
        "created_at_ms": 0,
        "updated_by": "admin",
        "updated_at_ms": 0,
    }))
    .unwrap()
}

// ----------------------------------------------------------------------------
// harness
// ----------------------------------------------------------------------------

struct Model {
    app_id: &'static str,
    owner: &'static str,
    catalog: &'static str,
    variant: &'static str,
    need_mb: u64,
    installed_at: u64,
    mode: &'static str,
    mmproj: bool,
}

fn model(app_id: &'static str, need_mb: u64) -> Model {
    Model { app_id, owner: "alice", catalog: app_id, variant: "q4_k_m", need_mb, installed_at: 1, mode: "chat", mmproj: false }
}

fn spec_key(owner: &str, app_id: &str) -> String {
    format!("users/{owner}/apps/{app_id}/spec")
}

struct Harness {
    cp: Arc<FakeCp>,
    clock: Arc<FakeClock>,
    aicc: Arc<FakeAicc>,
    svc: Arc<LocalModels>,
    loops: Vec<JoinHandle<()>>,
    scheduler: JoinHandle<()>,
}

fn test_config() -> ServiceConfig {
    ServiceConfig {
        node_id: NODE.to_string(),
        poll: Duration::from_millis(5),
        scan_every: Duration::from_millis(30),
        health_timeout: Duration::from_millis(500),
        aicc_retry_initial: Duration::from_millis(10),
        aicc_retry_max: Duration::from_millis(40),
    }
}

impl Harness {
    async fn new(mem_mb: u64, defaults: LocalModelsDefaults, per_model: &[(&str, ModelEntrySettings)]) -> Self {
        Self::with_aicc(mem_mb, defaults, per_model, FakeAicc::default()).await
    }

    async fn with_aicc(mem_mb: u64, defaults: LocalModelsDefaults, per_model: &[(&str, ModelEntrySettings)], aicc: FakeAicc) -> Self {
        let cp = Arc::new(FakeCp::default());
        {
            let mut w = cp.w.lock().unwrap();
            let mut engines = BTreeMap::new();
            engines.insert(ENGINE_LLAMA_CPP.to_string(), EngineNodeStatus::default());
            engines.insert(ENGINE_TEST.to_string(), EngineNodeStatus::default());
            w.statuses.insert(
                NODE.to_string(),
                ModelRuntimeStatus {
                    schema: buckyos_api::MODEL_RUNTIME_STATUS_SCHEMA.to_string(),
                    platform: "linux-x86_64".to_string(),
                    os_version: None,
                    devices: Vec::new(),
                    pools: vec![ModelPool {
                        name: "mem".into(),
                        kind: PoolKind::Mem,
                        total_mb: mem_mb,
                        reserved_mb: 0,
                        limit_mb: None,
                        capacity_mb: mem_mb,
                        device: None,
                    }],
                    engines,
                    detect_seq: 0,
                    enabled: true,
                },
            );
            w.settings = Some(LocalModelsSettings {
                schema: LOCAL_MODELS_SETTINGS_SCHEMA.to_string(),
                api_key: KEY.to_string(),
                defaults,
                models: per_model.iter().map(|(a, s)| (a.to_string(), s.clone())).collect(),
                aicc_grants: Default::default(),
            });
        }
        let clock = Arc::new(FakeClock(AtomicU64::new(T0)));
        cp.w.lock().unwrap().clock = Some(clock.clone());
        *aicc.cp.lock().unwrap() = Some(cp.clone());
        let aicc = Arc::new(aicc);
        let svc = LocalModels::new(cp.clone(), clock.clone(), Arc::new(NoCatalog), test_config()).await.unwrap();
        let loops = svc.spawn_loops(aicc.clone());
        let scheduler = {
            let cp = cp.clone();
            tokio::spawn(async move {
                loop {
                    schedule(&mut cp.w.lock().unwrap());
                    tokio::time::sleep(Duration::from_millis(3)).await;
                }
            })
        };
        Self { cp, clock, aicc, svc, loops, scheduler }
    }

    async fn install(&self, m: Model) {
        let stub = start_stub().await;
        let pkg = format!("pkg:{}:{}", m.app_id, m.variant);
        let meta = json!({
            "name": m.app_id, "version": "1.0.0", "size": 2_000_000_000u64,
            "content": format!("cydir:{}{}", m.app_id.len(), m.variant),
            "model": {
                "schema": "buckyos.model/1", "catalog": {"driver": "qwen", "id": m.catalog}, "variant": m.variant,
                "format": "gguf", "mode": m.mode,
                "files": if m.mmproj { json!([{"role": "model", "name": "model.gguf"}, {"role": "mmproj", "name": "mmproj.gguf"}]) } else { json!([{"role": "model", "name": "model.gguf"}]) },
                "mem_mb": {"base": m.need_mb}, "defaults": {"ctx_size": 16384, "parallel": 2},
                "license": {"name": "apache-2.0"}
            }
        });
        let mut w = self.cp.w.lock().unwrap();
        w.metas.insert(pkg.clone(), meta);
        w.stubs.entry(m.app_id.to_string()).or_insert(stub);
        let index = w.specs.len() as u16 + 1;
        let key = spec_key(m.owner, m.app_id);
        w.specs.insert(
            key.clone(),
            SpecView {
                key,
                revision: 1,
                app_id: m.app_id.to_string(),
                owner_user_id: m.owner.to_string(),
                app_did: format!("did:bns:{}", m.app_id),
                show_name: m.app_id.to_string(),
                version: "1.0.0".to_string(),
                pkg_objid: Some(pkg),
                app_index: index,
                installed_at: m.installed_at,
                running: false,
                model: None,
            },
        );
    }

    fn spec(&self, owner: &str, app_id: &str) -> SpecView {
        self.cp.w.lock().unwrap().specs[&spec_key(owner, app_id)].clone()
    }

    fn requests(&self, app_id: &str) -> usize {
        let key = spec_key("alice", app_id);
        self.cp.w.lock().unwrap().state_writes.iter().filter(|(k, r)| *k == key && *r).count()
    }

    fn stub(&self, app_id: &str) -> Arc<Stub> {
        self.cp.w.lock().unwrap().stubs[app_id].clone()
    }

    fn pause(&self, paused: bool) {
        self.cp.w.lock().unwrap().paused = paused;
    }

    fn lag(&self, lag: bool) {
        self.cp.w.lock().unwrap().lag = lag;
    }

    /// Nothing answers on the old port (the engine is gone) or the engine is back: moves the instance's port.
    async fn engine_port(&self, instance: &str, port: u16) {
        self.cp.w.lock().unwrap().instances.get_mut(instance).unwrap().engine_port = Some(port);
        self.svc.invalidate().await;
    }

    /// The node publishes a report (a round late when the node lags).
    fn report(&self, app_id: &str, report: ModelNodeReport) {
        let mut w = self.cp.w.lock().unwrap();
        if w.lag {
            w.pending_reports.insert(app_id.to_string(), report);
        } else {
            w.reports.insert(app_id.to_string(), report);
        }
    }

    fn advance(&self, secs: u64) {
        self.clock.0.fetch_add(secs, Ordering::SeqCst);
    }

    async fn entry_of(&self, app_id: &str) -> LmModelEntry {
        self.svc.model_list().await.unwrap().models.into_iter().find(|m| m.app_id == app_id && !m.shadowed).unwrap()
    }

    async fn filled(&self, owner: &str, app_id: &str) -> ModelSpecSection {
        until("run settings filled", || self.spec(owner, app_id).model.is_some()).await;
        self.spec(owner, app_id).model.unwrap()
    }

    async fn restart(&mut self) {
        for l in self.loops.drain(..) {
            l.abort();
        }
        self.svc = LocalModels::new(self.cp.clone(), self.clock.clone(), Arc::new(NoCatalog), test_config()).await.unwrap();
        self.loops = self.svc.spawn_loops(self.aicc.clone());
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        for l in &self.loops {
            l.abort();
        }
        self.scheduler.abort();
    }
}

async fn until(what: &str, check: impl Fn() -> bool) {
    for _ in 0..1000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("timed out waiting for: {what}");
}

fn body(value: Value) -> HttpBody {
    Full::new(Bytes::from(value.to_string())).map_err(|never| match never {}).boxed()
}

struct Reply {
    status: u16,
    retry_after: Option<u64>,
    json: Value,
}

async fn call(svc: &Arc<LocalModels>, method: &str, path: &str, key: &str, payload: Value) -> Reply {
    let req = http::Request::builder()
        .method(method)
        .uri(format!("{LOCAL_MODELS_INFER_PATH}{path}"))
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .body(body(payload))
        .unwrap();
    let resp = svc.serve_entry(req).await;
    let status = resp.status().as_u16();
    let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    Reply { status, retry_after, json: serde_json::from_slice(&bytes).unwrap_or(Value::Null) }
}

async fn chat(svc: &Arc<LocalModels>, model: &str) -> Reply {
    call(svc, "POST", "/chat/completions", KEY, json!({"model": model, "messages": [{"role": "user", "content": "secret words"}]})).await
}

fn code(r: &Reply) -> &str {
    r.json.pointer("/error/code").and_then(Value::as_str).unwrap_or("")
}

fn message(r: &Reply) -> &str {
    r.json.pointer("/error/message").and_then(Value::as_str).unwrap_or("")
}

fn defaults(idle: u64, deadline: u64, load: u64) -> LocalModelsDefaults {
    LocalModelsDefaults { idle_exit_secs: idle, start_deadline_secs: deadline, load_timeout_secs: load }
}

fn idle(secs: u64) -> ModelEntrySettings {
    ModelEntrySettings { idle_exit_secs: Some(secs), load_policy: LoadPolicy::OnDemand, engine: None }
}

/// Loads `app_id` with one request and waits until it is ready.
async fn warm(h: &Harness, app_id: &str) {
    let name = h.filled("alice", app_id).await.served_name;
    let r = chat(&h.svc, &name).await;
    assert_eq!(r.status, 200, "{}", r.json);
    assert!(h.svc.is_ready(app_id));
}

// ----------------------------------------------------------------------------
// §8 entry tests
// ----------------------------------------------------------------------------

#[tokio::test]
async fn cold_model_one_request_shared_by_all_waiters() {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    let name = h.filled("alice", "qwen").await.served_name;
    assert_eq!(name, "qwen");

    let bad = call(&h.svc, "POST", "/chat/completions", "wrong", json!({"model": "qwen"})).await;
    assert_eq!((bad.status, code(&bad)), (401, "invalid_api_key"));
    let missing = chat(&h.svc, "nope").await;
    assert_eq!((missing.status, code(&missing)), (404, "model_not_installed"));

    h.pause(true);
    let first = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "qwen").await }
    });
    until("request submitted", || h.spec("alice", "qwen").running).await;
    let more: Vec<_> = (0..5)
        .map(|_| {
            let svc = h.svc.clone();
            tokio::spawn(async move { chat(&svc, "qwen").await })
        })
        .collect();
    until("six waiters", || h.svc.waiters("qwen") == 6).await;
    assert_eq!(h.entry_of("qwen").await.state, LmModelState::Waiting);
    h.pause(false);
    for task in std::iter::once(first).chain(more) {
        let r = task.await.unwrap();
        assert_eq!(r.status, 200, "{}", r.json);
        assert_eq!(r.json["engine"], ENGINE_LLAMA_CPP);
        assert_eq!(r.json["path"], "/v1/chat/completions", "llama.cpp is reached under /v1");
    }
    assert_eq!(h.requests("qwen"), 1);
    assert_eq!(h.stub("qwen").hits.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn a_loaded_model_stays_past_its_idle_time_while_nobody_wants_its_memory() {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;

    h.advance(300);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(h.spec("alice", "qwen").running, "nobody waits: no reason to unload");
    h.advance(10_000);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(h.spec("alice", "qwen").running);
    let r = chat(&h.svc, "qwen").await;
    assert_eq!(r.status, 200, "{}", r.json);
    assert_eq!(h.requests("qwen"), 1, "served without loading again");
}

#[tokio::test]
async fn an_idle_model_yields_to_a_waiter_and_a_late_request_gets_a_new_request() {
    let h = Harness::new(10_000, defaults(300, 840, 600), &[]).await;
    h.install(model("a", 6000)).await;
    h.install(model("b", 6000)).await;
    warm(&h, "a").await;
    h.filled("alice", "b").await;

    h.pause(true);
    h.advance(300);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(h.spec("alice", "a").running, "past idle, but nobody waited yet");
    let b = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "b").await }
    });
    until("a releases for b", || !h.spec("alice", "a").running).await;
    assert_eq!(h.entry_of("a").await.state, LmModelState::Stopping);

    let late = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "a").await }
    });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!late.is_finished());
    assert_eq!(h.requests("a"), 1, "no request while the old instance is stopping");
    h.pause(false);
    let r = b.await.unwrap();
    assert_eq!(r.status, 200, "{}", r.json);

    // b now holds the pool and is not idle yet: a waits (Q7) until b's idle time, then b yields.
    until("a requested again", || h.requests("a") == 2).await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!late.is_finished() && h.spec("alice", "b").running, "b is not idle long enough");
    h.advance(300);
    let r = late.await.unwrap();
    assert_eq!(r.status, 200, "{}", r.json);
    assert!(!h.spec("alice", "b").running, "b released for a");
}

#[tokio::test]
async fn a_waiter_on_another_pool_does_not_unload_the_model() {
    let h = Harness::new(10_000, defaults(300, 840, 600), &[]).await;
    h.cp.w.lock().unwrap().statuses.get_mut(NODE).unwrap().pools.push(ModelPool {
        name: "gpu0".into(),
        kind: PoolKind::Gpu,
        total_mb: 8000,
        reserved_mb: 0,
        limit_mb: None,
        capacity_mb: 8000,
        device: Some("gpu0".into()),
    });
    h.install(model("cpu", 6000)).await;
    h.install(model("gpu", 6000)).await;
    h.install(model("waiter", 6000)).await;
    for (app, device) in [("cpu", "mem"), ("gpu", "gpu0"), ("waiter", "gpu0")] {
        h.filled("alice", app).await;
        let set = LmModelSetRequest { app_id: app.into(), device: Some(device.into()), ..Default::default() };
        assert!(h.svc.model_set(set).await.unwrap().ok);
    }
    warm(&h, "cpu").await;
    warm(&h, "gpu").await;

    h.advance(300);
    let w = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "waiter").await }
    });
    let r = w.await.unwrap();
    assert_eq!(r.status, 200, "{}", r.json);
    assert!(!h.spec("alice", "gpu").running, "the model on the wanted pool yielded");
    assert!(h.spec("alice", "cpu").running, "the model on another pool stays");
}

#[tokio::test]
async fn a_tts_model_serves_speech_only_and_models_report_what_they_lack() {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(Model { mode: "tts", ..model("tts", 4400) }).await;
    h.install(Model { mmproj: true, ..model("seeing", 4000) }).await;
    h.install(model("blind", 4000)).await;
    let tts = h.filled("alice", "tts").await;
    assert_eq!((tts.mode, tts.engine.as_str()), (buckyos_api::ModelMode::Tts, ENGINE_LLAMA_CPP));
    h.filled("alice", "seeing").await;
    h.filled("alice", "blind").await;

    let speech = call(&h.svc, "POST", "/audio/speech", KEY, json!({"model": "tts", "input": "hi", "speaker_ref_b64": "UklGRg=="})).await;
    assert_eq!(speech.status, 200, "{}", speech.json);
    assert_eq!(speech.json["path"], "/v1/audio/speech");
    let chat_on_tts = chat(&h.svc, "tts").await;
    assert_eq!((chat_on_tts.status, code(&chat_on_tts)), (404, "unsupported_endpoint"));
    let speech_on_chat = call(&h.svc, "POST", "/audio/speech", KEY, json!({"model": "blind", "input": "hi"})).await;
    assert_eq!((speech_on_chat.status, code(&speech_on_chat)), (404, "unsupported_endpoint"));

    let models = call(&h.svc, "GET", "/models", KEY, Value::Null).await;
    let features = |id: &str| {
        models.json["data"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap()["buckyos"]["unsupported_features"].clone()
    };
    assert_eq!(features("blind"), json!(["vision", "web_search"]));
    assert_eq!(features("seeing"), json!(["web_search"]));
    assert_eq!(features("tts"), json!(["web_search"]));
    for model in h.svc.model_list().await.unwrap().models {
        assert_eq!(json!(model.unsupported_features), features(&model.served_name));
    }
}

#[tokio::test]
async fn builtin_qwen_vision_preview_matches_the_served_slot_and_memory_estimate() {
    struct Catalog(Vec<crate::feed::ModelAppEntry>);
    impl crate::service::Catalog for Catalog {
        fn entries(&self) -> (u64, Vec<crate::feed::ModelAppEntry>) {
            (1, self.0.clone())
        }
    }

    let tree: Value = serde_json::from_str(include_str!("../../aicc/driver_metadata/logical-tree/default.logical-tree.json")).unwrap();
    let vision = tree["tasks"].as_array().unwrap().iter().find(|t| t["path"] == "llm.vision").unwrap();
    let required = vision["min_line"]["min_context_tokens"].as_u64().unwrap();
    assert_eq!(vision["min_line"]["vision"], true);
    assert_eq!(required, 32768);
    let manifest = serde_json::from_str(include_str!("../model_apps/apps/qwen3-5-4b-q4-k-m.model_app.json")).unwrap();
    let entry = crate::feed::parse_model_app(&manifest).unwrap();
    let pkg = entry.package_meta_id.to_string();
    let mut text_only = entry.clone();
    text_only.app_did = name_lib::DID::from_str("did:bns:qwen-text-only.buckyos").unwrap();
    text_only.model.files.retain(|f| f.role != buckyos_api::MODEL_FILE_ROLE_MMPROJ);
    let cp = Arc::new(FakeCp::default());
    let clock = Arc::new(FakeClock(AtomicU64::new(T0)));
    let svc = LocalModels::new(cp.clone(), clock, Arc::new(Catalog(vec![entry, text_only])), test_config()).await.unwrap();
    let admin = Caller { id: "alice".into(), admin: true };
    let catalog = dispatch(&svc, "catalog.list", Value::Null, &admin).await.unwrap();
    let item = &catalog["items"][0];
    assert_eq!(item["defaults"], json!({"ctx_size": 16384, "parallel": 1}));
    assert_eq!(item["options"][0]["unsupported_features"], json!(["web_search"]));
    assert_eq!(item["options"][0]["need_mb"], 4825);
    assert_eq!(catalog["items"][1]["options"][0]["unsupported_features"], json!(["vision", "web_search"]));
    let options = dispatch(&svc, "deploy.options", json!({"catalog": item["catalog"]}), &admin).await.unwrap();
    assert_eq!(options["options"][0], item["options"][0]);
    assert_eq!(options["options"][1], catalog["items"][1]["options"][0]);

    let app_id = item["app_id"].as_str().unwrap();
    let key = spec_key("alice", app_id);
    cp.w.lock().unwrap().specs.insert(key.clone(), SpecView {
        key,
        revision: 1,
        app_id: app_id.into(),
        owner_user_id: "alice".into(),
        app_did: item["app_did"].as_str().unwrap().into(),
        show_name: item["show_name"].as_str().unwrap().into(),
        version: item["version"].as_str().unwrap().into(),
        pkg_objid: Some(pkg),
        app_index: 1,
        installed_at: T0,
        running: false,
        model: None,
    });
    svc.scan().await;
    for (ctx, parallel, fits, need_mb) in [(16384, 1, false, 4825), (32768, 1, true, 5349), (32768, 2, false, 5349)] {
        if ctx != 16384 {
            let params = json!({"app_id": app_id, "ctx_size": ctx, "parallel": parallel});
            let set = dispatch(&svc, "model.set", params, &admin).await.unwrap();
            assert_eq!(set["ok"], true);
        }
        tokio::time::timeout(Duration::from_secs(1), svc.inventory_changed.notified()).await.unwrap();
        let list = dispatch(&svc, "model.list", Value::Null, &admin).await.unwrap();
        let model = &list["models"][0];
        assert_eq!(model["settings"]["ctx_size"], ctx);
        assert_eq!(model["settings"]["parallel"], parallel);
        assert_eq!(model["mem_mb"], json!({"base": 4300, "per_1k_ctx": 32}));
        assert_eq!(model["need_mb"], need_mb);
        assert_eq!(model["unsupported_features"], item["options"][0]["unsupported_features"]);
        let served = call(&svc, "GET", "/models", &svc.settings().api_key, Value::Null).await;
        let window = served.json["data"][0]["context_length"].as_u64().unwrap();
        assert_eq!(window, ctx / parallel);
        assert_eq!(window >= required, fits);
    }
}

#[tokio::test]
async fn the_engine_chosen_at_deploy_time_is_used_when_the_spec_is_filled() {
    let chosen = ModelEntrySettings { engine: Some(ENGINE_TEST.into()), ..Default::default() };
    let unusable = ModelEntrySettings { engine: Some("mlx".into()), ..Default::default() };
    let h = Harness::new(16_000, defaults(300, 840, 600), &[("picked", chosen), ("wrong", unusable)]).await;
    h.install(model("picked", 4000)).await;
    h.install(model("plain", 4000)).await;
    h.install(model("wrong", 4000)).await;
    assert_eq!(h.filled("alice", "picked").await.engine, ENGINE_TEST);
    assert_eq!(h.filled("alice", "plain").await.engine, ENGINE_LLAMA_CPP, "recommended: the test engine is never offered");
    assert_eq!(h.filled("alice", "wrong").await.engine, ENGINE_LLAMA_CPP, "mlx cannot read gguf: the choice is ignored");
}

#[tokio::test]
async fn busy_pool_beyond_the_budget_fails_fast_with_the_holder() {
    let h = Harness::new(10_000, defaults(300, 840, 600), &[("a", idle(900))]).await;
    h.install(model("a", 6000)).await;
    h.install(model("b", 6000)).await;
    warm(&h, "a").await;
    h.filled("alice", "b").await;

    let r = chat(&h.svc, "b").await;
    assert_eq!((r.status, code(&r)), (503, "resource_busy"), "{}", r.json);
    assert_eq!(r.retry_after, Some(900));
    assert!(message(&r).contains("held by a") && message(&r).contains("in 900 s"), "{}", message(&r));
    assert!(!message(&r).contains("secret"));
    assert_eq!(h.requests("b"), 0);
}

#[tokio::test]
async fn keep_loaded_holder_means_insufficient_memory() {
    let keep = ModelEntrySettings { idle_exit_secs: None, load_policy: LoadPolicy::KeepLoaded, engine: None };
    let h = Harness::new(10_000, defaults(300, 840, 600), &[("a", keep)]).await;
    h.install(model("a", 6000)).await;
    h.install(model("b", 6000)).await;
    h.install(model("huge", 20_000)).await;
    until("keep_loaded model ready", || h.svc.is_ready("a")).await;
    assert_eq!(h.requests("a"), 1);

    let r = chat(&h.svc, "b").await;
    assert_eq!((r.status, code(&r)), (503, "insufficient_memory"), "{}", r.json);
    assert!(message(&r).contains("a (stays loaded)"), "{}", message(&r));
    assert_eq!(h.requests("b"), 0);
    let r = chat(&h.svc, "huge").await;
    assert_eq!((r.status, code(&r)), (503, "insufficient_memory"), "{}", r.json);

    h.advance(10_000);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(h.spec("alice", "a").running, "keep_loaded never idles out");
}

#[tokio::test]
async fn waiter_loses_when_the_holder_keeps_being_used() {
    let h = Harness::new(10_000, defaults(300, 100, 600), &[("a", idle(60))]).await;
    h.install(model("a", 6000)).await;
    h.install(model("b", 6000)).await;
    warm(&h, "a").await;
    h.filled("alice", "b").await;

    let b = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "b").await }
    });
    until("b requested", || h.spec("alice", "b").running).await;
    assert_eq!(h.entry_of("b").await.state, LmModelState::Waiting);
    let waiting = h.entry_of("b").await.waiting.unwrap();
    assert_eq!(waiting.blockers[0].app_id, "a");
    assert_eq!(waiting.eta_at, Some(T0 + 60));

    h.advance(30);
    assert_eq!(chat(&h.svc, "a").await.status, 200);
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(!b.is_finished());
    h.advance(29);
    assert_eq!(chat(&h.svc, "a").await.status, 200);
    let r = b.await.unwrap();
    assert_eq!((r.status, code(&r)), (503, "resource_busy"), "{}", r.json);
    assert!(message(&r).contains("held by a"), "{}", message(&r));
    until("b's request withdrawn", || !h.spec("alice", "b").running).await;
    assert!(h.spec("alice", "a").running, "a's idle timer was reset by its use");
}

#[tokio::test]
async fn caller_gone_while_waiting_withdraws_the_request() {
    let h = Harness::new(10_000, defaults(300, 840, 600), &[]).await;
    h.install(model("a", 6000)).await;
    h.install(model("b", 6000)).await;
    warm(&h, "a").await;
    h.filled("alice", "b").await;

    let b = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "b").await }
    });
    until("b requested", || h.spec("alice", "b").running).await;
    b.abort();
    until("b's request withdrawn", || !h.spec("alice", "b").running).await;
    assert_eq!(h.svc.waiters("b"), 0);
    assert!(h.spec("alice", "a").running);
}

#[tokio::test]
async fn load_timeout_fails_the_start_and_backs_off() {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    h.filled("alice", "qwen").await;
    h.stub("qwen").fail_load.store(true, Ordering::SeqCst);

    let first = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "qwen").await }
    });
    until("activated", || h.cp.w.lock().unwrap().instances.values().any(|i| i.started)).await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(h.entry_of("qwen").await.state, LmModelState::Starting);
    h.advance(601);
    let r = first.await.unwrap();
    assert_eq!((r.status, code(&r)), (502, "engine_failed"), "{}", r.json);
    assert!(message(&r).contains("600 s"), "{}", message(&r));
    assert!(!h.spec("alice", "qwen").running);

    let r = chat(&h.svc, "qwen").await;
    assert_eq!((r.status, code(&r)), (502, "engine_failed"));
    assert_eq!(h.requests("qwen"), 1, "no new request during the backoff");
    // Stopping until the scheduler has stopped the instance and a fresh snapshot shows it.
    let mut state = h.entry_of("qwen").await.state;
    for _ in 0..400 {
        if state == LmModelState::Failed {
            break;
        }
        assert_eq!(state, LmModelState::Stopping);
        tokio::time::sleep(Duration::from_millis(5)).await;
        state = h.entry_of("qwen").await.state;
    }
    assert_eq!(state, LmModelState::Failed);

    h.stub("qwen").fail_load.store(false, Ordering::SeqCst);
    h.advance(31);
    let r = chat(&h.svc, "qwen").await;
    assert_eq!(r.status, 200, "{}", r.json);
    assert_eq!(h.requests("qwen"), 2);
}

#[tokio::test]
async fn engine_change_keeps_the_name_and_routes_to_the_new_engine() {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    let before = h.filled("alice", "qwen").await;
    warm(&h, "qwen").await;
    until("aicc saw the model", || h.aicc.refreshes.load(Ordering::SeqCst) >= 1).await;
    let refreshes = h.aicc.refreshes.load(Ordering::SeqCst);

    let set = LmModelSetRequest { app_id: "qwen".into(), engine: Some(ENGINE_TEST.into()), ..Default::default() };
    let result = h.svc.model_set(set).await.unwrap();
    assert!(result.ok);
    let after = h.spec("alice", "qwen").model.unwrap();
    assert_eq!(after.engine, ENGINE_TEST);
    assert_eq!((after.served_name.as_str(), after.content.as_str()), (before.served_name.as_str(), before.content.as_str()));
    assert!(!h.spec("alice", "qwen").running, "the loaded engine was unloaded");

    let r = chat(&h.svc, "qwen").await;
    assert_eq!(r.status, 200, "{}", r.json);
    assert_eq!(r.json["engine"], ENGINE_TEST);
    let echo = call(&h.svc, "POST", "/test/echo", KEY, json!({"model": "qwen"})).await;
    assert_eq!(echo.status, 200);
    let emb = call(&h.svc, "POST", "/embeddings", KEY, json!({"model": "qwen", "input": "x"})).await;
    assert_eq!((emb.status, code(&emb)), (404, "unsupported_endpoint"));

    let models = call(&h.svc, "GET", "/models", KEY, Value::Null).await;
    assert_eq!(models.json["data"][0]["id"], "qwen");
    assert_eq!(models.json["data"][0]["buckyos"]["engine"], ENGINE_TEST);
    until("aicc refreshed after the engine change", || h.aicc.refreshes.load(Ordering::SeqCst) > refreshes).await;

    let bad = LmModelSetRequest { app_id: "qwen".into(), engine: Some("vllm".into()), ..Default::default() };
    assert!(h.svc.model_set(bad).await.is_err());
    let short = LmModelSetRequest { app_id: "qwen".into(), idle_exit_secs: Some(30), ..Default::default() };
    assert!(h.svc.model_set(short).await.is_err());
}

#[tokio::test]
async fn restart_keeps_running_models_and_restarts_idle_timers() {
    let mut h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;

    h.advance(200);
    h.restart().await;
    until("ready after restart", || h.svc.is_ready("qwen")).await;
    h.advance(150);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(h.spec("alice", "qwen").running, "the idle timer restarted at boot");
    let r = chat(&h.svc, "qwen").await;
    assert_eq!(r.status, 200, "{}", r.json);
    assert_eq!(h.requests("qwen"), 1, "served without a new request");

    h.install(model("big", 13_000)).await;
    h.filled("alice", "big").await;
    let big = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "big").await }
    });
    until("big requested", || h.spec("alice", "big").running).await;
    h.advance(299);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(h.spec("alice", "qwen").running, "not idle long enough since its last use (Q7)");
    h.advance(1);
    until("qwen released for big", || !h.spec("alice", "qwen").running).await;
    assert_eq!(big.await.unwrap().status, 200);
}

#[tokio::test]
async fn new_model_app_is_filled_and_listed() {
    let aicc = FakeAicc { add_failures_left: AtomicU32::new(2), ..Default::default() };
    let h = Harness::with_aicc(16_000, defaults(300, 840, 600), &[], aicc).await;
    until("aicc registered after retries", || h.aicc.registered.load(Ordering::SeqCst)).await;
    assert_eq!(h.aicc.adds.load(Ordering::SeqCst), 3);
    let refreshes = h.aicc.refreshes.load(Ordering::SeqCst);

    h.install(model("qwen3.5-4b", 4000)).await;
    let section = h.filled("alice", "qwen3.5-4b").await;
    assert_eq!(section.served_name, "qwen3.5-4b");
    assert_eq!((section.engine.as_str(), section.device.as_str()), (ENGINE_LLAMA_CPP, "auto"));
    assert_eq!((section.need_mb, section.ctx_size, section.parallel), (4000, 16384, 2));
    assert!(!section.api_key.is_empty() && section.api_key != KEY);
    assert!(h.cp.w.lock().unwrap().node_settings.contains_key(NODE), "detection turned on for the node");

    let models = call(&h.svc, "GET", "/models", KEY, Value::Null).await;
    assert_eq!(models.status, 200);
    let item = &models.json["data"][0];
    assert_eq!(item["id"], "qwen3.5-4b");
    assert_eq!(item["context_length"], 8192);
    assert_eq!(item["buckyos"]["state"], "stopped");
    assert_eq!(item["buckyos"]["protocols"][0]["path"], "/chat/completions");
    until("aicc refreshed after the install", || h.aicc.refreshes.load(Ordering::SeqCst) > refreshes).await;

    h.cp.w.lock().unwrap().specs.clear();
    let refreshes = h.aicc.refreshes.load(Ordering::SeqCst);
    until("aicc refreshed after the removal", || h.aicc.refreshes.load(Ordering::SeqCst) > refreshes).await;
    let models = call(&h.svc, "GET", "/models", KEY, Value::Null).await;
    assert_eq!(models.json["data"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn two_variants_and_a_double_install() {
    let h = Harness::new(32_000, defaults(300, 840, 600), &[]).await;
    h.install(Model { app_id: "q4", owner: "alice", catalog: "qwen3.5-4b", variant: "q4_k_m", need_mb: 4000, installed_at: 1, mode: "chat", mmproj: false }).await;
    h.install(Model { app_id: "q8", owner: "alice", catalog: "qwen3.5-4b", variant: "q8_0", need_mb: 6000, installed_at: 2, mode: "chat", mmproj: false }).await;
    h.install(Model { app_id: "q4", owner: "bob", catalog: "qwen3.5-4b", variant: "q4_k_m", need_mb: 4000, installed_at: 5, mode: "chat", mmproj: false }).await;
    assert_eq!(h.filled("alice", "q4").await.served_name, "qwen3.5-4b");
    assert_eq!(h.filled("alice", "q8").await.served_name, "qwen3.5-4b-q8_0");
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(h.spec("bob", "q4").model.is_none(), "the second install of one App gets no run settings");

    let models = call(&h.svc, "GET", "/models", KEY, Value::Null).await;
    let ids: Vec<&str> = models.json["data"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["qwen3.5-4b", "qwen3.5-4b-q8_0"]);

    let r4 = chat(&h.svc, "qwen3.5-4b").await;
    let r8 = chat(&h.svc, "qwen3.5-4b-q8_0").await;
    assert_eq!((r4.status, r8.status), (200, 200));
    assert_eq!(r4.json["port"], h.stub("q4").port);
    assert_eq!(r8.json["port"], h.stub("q8").port);
    let instances: Vec<String> = h.cp.w.lock().unwrap().instances.keys().cloned().collect();
    assert_eq!(instances, ["q4@alice", "q8@alice"]);

    let list = h.svc.model_list().await.unwrap().models;
    let bob = list.iter().find(|m| m.owner_user_id == "bob").unwrap();
    assert!(bob.shadowed && bob.state == LmModelState::Stopped);
    assert_eq!(bob.served_name, "qwen3.5-4b");
}

// ----------------------------------------------------------------------------
// run settings and management
// ----------------------------------------------------------------------------

#[tokio::test]
async fn measured_memory_is_written_back() {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;
    h.cp.w.lock().unwrap().reports.insert(
        "qwen".into(),
        ModelNodeReport { state: ModelNodeState::Ready, measured_mb: Some(4700), updated_at: T0, ..Default::default() },
    );
    until("need_mb from the measurement", || h.spec("alice", "qwen").model.unwrap().need_mb == 4700).await;
    assert_eq!(h.entry_of("qwen").await.measured_mb, Some(4700));
}

#[tokio::test]
async fn an_idle_reading_does_not_lower_the_reservation() {
    // DV: Qwen3-TTS read 2416 MiB when ready and 4198 MiB once it had spoken (its codec makes buffers on first use).
    // A run that has not served a request yet may only raise `need_mb`; lowering waits until it has.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;
    h.advance(10);
    let report = |measured_mb: u64, measured_at: u64| ModelNodeReport {
        state: ModelNodeState::Ready,
        measured_mb: Some(measured_mb),
        last_start_at: T0 + 10,
        updated_at: measured_at,
        measured_at,
        ..Default::default()
    };
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(2500, T0 + 10));
    h.advance(1);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(h.spec("alice", "qwen").model.unwrap().need_mb, 4000, "this run has not served a request yet");
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(4700, T0 + 10));
    until("a larger reading counts at once", || h.spec("alice", "qwen").model.unwrap().need_mb == 4700).await;

    let name = h.filled("alice", "qwen").await.served_name;
    assert_eq!(chat(&h.svc, &name).await.status, 200);
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(4300, T0 + 12));
    until("lowered once the run has served", || h.spec("alice", "qwen").model.unwrap().need_mb == 4300).await;
}

#[tokio::test]
async fn a_reading_from_before_the_last_use_does_not_lower_the_reservation() {
    // K4: the node measures GPU builds at most once a minute, the scan reads every 10 s. A reading taken before the
    // last request (Qwen3-TTS: 2416 MiB before it spoke, 4198 after) must not lower the reservation.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;
    h.advance(10);
    assert_eq!(chat(&h.svc, "qwen").await.status, 200);
    let report = |measured_mb: u64, measured_at: u64| ModelNodeReport {
        state: ModelNodeState::Ready,
        measured_mb: Some(measured_mb),
        last_start_at: T0,
        updated_at: measured_at,
        measured_at,
        ..Default::default()
    };
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(2500, T0 + 5));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.spec("alice", "qwen").model.unwrap().need_mb, 4000, "measured before the last use");
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(4100, T0 + 11));
    until("a reading after the last use lowers it", || h.spec("alice", "qwen").model.unwrap().need_mb == 4100).await;
}

fn add_gpu(h: &Harness, capacity_mb: u64) {
    h.cp.w.lock().unwrap().statuses.get_mut(NODE).unwrap().pools.push(ModelPool {
        name: "gpu0".into(),
        kind: PoolKind::Gpu,
        total_mb: capacity_mb,
        reserved_mb: 0,
        limit_mb: None,
        capacity_mb,
        device: Some("gpu0".into()),
    });
}

#[tokio::test]
async fn a_gpu_run_writes_the_part_that_stays_in_system_memory() {
    // K5: of a run wholly on a GPU the node reads the resident memory and what the engine holds on the card; the
    // resident part is written as `need_host_mb` by the K4 rules: a larger one at once, a smaller one only from a
    // reading taken after the run last served.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    add_gpu(&h, 8000);
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;
    let tier = |h: &Harness| h.cp.w.lock().unwrap().instances.values().next().and_then(|i| i.alloc.as_ref()).map(|a| a.tier);
    assert_eq!(tier(&h), Some(PlacementTier::Gpu));
    h.advance(10);
    assert_eq!(chat(&h.svc, "qwen").await.status, 200);
    let report = |measured_mb: u64, gpu_mb: u64, measured_at: u64| ModelNodeReport {
        state: ModelNodeState::Ready,
        measured_mb: Some(measured_mb),
        measured_gpu_mb: Some(gpu_mb),
        last_start_at: T0,
        updated_at: measured_at,
        measured_at,
        ..Default::default()
    };
    let need = |h: &Harness| h.spec("alice", "qwen").model.map(|m| (m.need_mb, m.need_host_mb)).unwrap();
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(5000, 4200, T0 + 5));
    until("both parts raised at once", || need(&h) == (5000, 800)).await;
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(5000, 4500, T0 + 5));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(need(&h), (5000, 800), "measured before the last use");
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(5000, 4500, T0 + 11));
    until("a reading after the last use lowers it", || need(&h) == (5000, 500)).await;
}

#[tokio::test]
async fn a_run_not_wholly_on_a_gpu_writes_no_host_part() {
    // K5: a `partial` run holds layers in system memory, its resident part is not what a `gpu` run keeps there.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    add_gpu(&h, 3000);
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;
    let tier = h.cp.w.lock().unwrap().instances.values().next().and_then(|i| i.alloc.as_ref()).map(|a| a.tier);
    assert_eq!(tier, Some(PlacementTier::Partial));
    h.cp.w.lock().unwrap().reports.insert(
        "qwen".into(),
        ModelNodeReport { state: ModelNodeState::Ready, measured_mb: Some(4700), measured_gpu_mb: Some(3000), updated_at: T0, measured_at: T0, ..Default::default() },
    );
    until("need_mb from the measurement", || h.spec("alice", "qwen").model.unwrap().need_mb == 4700).await;
    assert_eq!(h.spec("alice", "qwen").model.unwrap().need_host_mb, 0);
}

#[tokio::test]
async fn measured_beyond_the_pool_is_insufficient_memory_not_a_wait() {
    // DV: 27B measured more than the pool after its first run; its stopped instance kept the old, smaller allocation.
    // The entry read that allocation, said "fits now" and waited while the scheduler could not start it.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;
    h.cp.w.lock().unwrap().reports.insert(
        "qwen".into(),
        ModelNodeReport { state: ModelNodeState::Ready, measured_mb: Some(20_000), updated_at: T0, ..Default::default() },
    );
    until("need_mb from the measurement", || h.spec("alice", "qwen").model.unwrap().need_mb == 20_000).await;
    h.svc.model_unload(buckyos_api::LmModelRef { app_id: "qwen".into() }).await.unwrap();
    until("instance stopped", || !h.cp.w.lock().unwrap().instances.values().any(|i| i.started)).await;
    assert_eq!(
        h.cp.w.lock().unwrap().instances.values().next().and_then(|i| i.alloc.as_ref()).map(|a| a.need_mb),
        Some(4000),
        "the stopped instance still holds the old allocation"
    );

    let r = tokio::time::timeout(Duration::from_secs(5), chat(&h.svc, "qwen")).await.expect("answered at once");
    assert_eq!((r.status, code(&r)), (503, "insufficient_memory"), "{}", r.json);
    assert!(message(&r).contains("20000 MiB"), "{}", message(&r));
    assert_eq!(h.requests("qwen"), 1, "no new request for a model that cannot fit");
}

#[tokio::test]
async fn management_methods_check_the_caller() {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    h.filled("alice", "qwen").await;
    let user = Caller { id: "bob".into(), admin: false };
    let admin = Caller { id: "alice".into(), admin: true };

    let list = dispatch(&h.svc, "model.list", Value::Null, &user).await.unwrap();
    assert_eq!(list["models"][0]["exact_model"], "qwen@local");
    assert!(dispatch(&h.svc, "model.set", json!({"app_id": "qwen", "idle_exit_secs": 600}), &user).await.is_err());
    assert!(dispatch(&h.svc, "hardware.get", json!({}), &user).await.is_err());

    let set = dispatch(&h.svc, "model.set", json!({"app_id": "qwen", "idle_exit_secs": 600, "ctx_size": 8192}), &admin).await.unwrap();
    assert_eq!(set["ok"], true);
    assert_eq!(set["model"]["settings"]["idle_exit_secs"], 600);
    assert_eq!(h.spec("alice", "qwen").model.unwrap().ctx_size, 8192);
    assert_eq!(h.cp.w.lock().unwrap().settings.as_ref().unwrap().models["qwen"].idle_exit_secs, Some(600));

    dispatch(&h.svc, "model.load", json!({"app_id": "qwen"}), &admin).await.unwrap();
    until("loaded by hand", || h.svc.is_ready("qwen")).await;
    dispatch(&h.svc, "model.unload", json!({"app_id": "qwen"}), &admin).await.unwrap();
    assert!(!h.spec("alice", "qwen").running);

    let hw = dispatch(&h.svc, "device.set", json!({"node_id": NODE, "pool": "mem", "limit_mb": 8000}), &admin).await.unwrap();
    assert_eq!(hw["settings"]["pool_limits_mb"]["mem"], 8000);
    let hw = dispatch(&h.svc, "engine.select", json!({"node_id": NODE, "engine": ENGINE_LLAMA_CPP, "backend": "cpu", "detect": true}), &admin)
        .await
        .unwrap();
    assert_eq!(hw["settings"]["backends"][ENGINE_LLAMA_CPP], "cpu");
    assert_eq!(hw["settings"]["detect_seq"], 1);
    assert_eq!(hw["settings"]["detect_engine"], ENGINE_LLAMA_CPP, "the node knows which engine to check again");
    let engines = dispatch(&h.svc, "engine.list", json!({}), &admin).await.unwrap();
    assert_eq!(engines["nodes"][0]["engines"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn upgrade_with_new_weights_updates_only_the_weight_fields() {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    let before = h.filled("alice", "qwen").await;
    warm(&h, "qwen").await;
    h.cp.w.lock().unwrap().reports.insert(
        "qwen".into(),
        ModelNodeReport { state: ModelNodeState::Ready, measured_mb: Some(4700), updated_at: T0, ..Default::default() },
    );
    until("measured", || h.spec("alice", "qwen").model.unwrap().need_mb == 4700).await;
    until("aicc saw the model", || h.aicc.refreshes.load(Ordering::SeqCst) >= 1).await;
    let refreshes = h.aicc.refreshes.load(Ordering::SeqCst);

    // What the installer leaves after an upgrade: the old `model` section, a new PackageMeta.
    {
        let mut w = h.cp.w.lock().unwrap();
        let mut meta = w.metas["pkg:qwen:q4_k_m"].clone();
        meta["content"] = json!("cydir:new-weights");
        meta["model"]["variant"] = json!("q5_k_m");
        meta["model"]["mem_mb"] = json!({"base": 5000});
        w.metas.insert("pkg:qwen:v2".into(), meta);
        w.reports.clear();
        let spec = w.specs.get_mut(&spec_key("alice", "qwen")).unwrap();
        spec.pkg_objid = Some("pkg:qwen:v2".into());
        spec.revision += 1;
    }
    until("new weights applied", || h.spec("alice", "qwen").model.unwrap().content == "cydir:new-weights").await;
    let after = h.spec("alice", "qwen").model.unwrap();
    assert_eq!((after.variant.as_str(), after.need_mb), ("q5_k_m", 5000));
    assert_eq!((after.served_name, after.api_key, after.engine), (before.served_name, before.api_key, before.engine));
    until("aicc refreshed after the upgrade", || h.aicc.refreshes.load(Ordering::SeqCst) > refreshes).await;
}

// ----------------------------------------------------------------------------
// review fixes (notepads/local-model-review-fix-todo.md)
// ----------------------------------------------------------------------------

fn keep_loaded() -> ModelEntrySettings {
    ModelEntrySettings { idle_exit_secs: None, load_policy: LoadPolicy::KeepLoaded, engine: None }
}

fn admin() -> Caller {
    Caller { id: "alice".into(), admin: true }
}

#[tokio::test]
async fn an_idle_holder_yields_to_a_keep_loaded_model_also_after_a_restart() {
    // K1: gpu0 holds 11.5 GB; A (6 GB, on demand) is loaded, B (8 GB) is set to keep_loaded.
    let mut h = Harness::new(11_500, defaults(300, 840, 600), &[]).await;
    h.install(model("a", 6000)).await;
    h.install(model("b", 8000)).await;
    warm(&h, "a").await;
    h.filled("alice", "b").await;
    let keep = LmModelSetRequest { app_id: "b".into(), load_policy: Some(LoadPolicy::KeepLoaded), ..Default::default() };
    assert!(h.svc.model_set(keep).await.unwrap().ok);
    until("b requested", || h.spec("alice", "b").running).await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(h.spec("alice", "a").running, "a is not idle yet");

    h.restart().await;
    until("a ready after the restart", || h.svc.is_ready("a")).await;
    h.advance(300);
    until("a released for b", || !h.spec("alice", "a").running).await;
    until("b loaded", || h.svc.is_ready("b")).await;
}

async fn an_idle_holder_yields_to_model_load(lag: bool) {
    let h = Harness::new(10_000, defaults(300, 840, 600), &[]).await;
    h.lag(lag);
    h.install(model("a", 6000)).await;
    h.install(model("b", 6000)).await;
    warm(&h, "a").await;
    h.filled("alice", "b").await;
    h.advance(300);

    dispatch(&h.svc, "model.load", json!({"app_id": "b"}), &admin()).await.unwrap();
    until("b loaded", || h.svc.is_ready("b")).await;
    assert!(!h.spec("alice", "a").running, "a yielded");
    assert_eq!(h.requests("a"), 1);
}

#[tokio::test]
async fn an_idle_holder_yields_to_model_load_() {
    an_idle_holder_yields_to_model_load(false).await;
}

#[tokio::test]
async fn an_idle_holder_yields_to_model_load_with_a_lagging_node() {
    an_idle_holder_yields_to_model_load(true).await;
}

async fn a_request_queued_behind_an_earlier_one_names_it(lag: bool) {
    // K1: C could load next to A, but B asked first and activations go in order: C waits for B, and says so.
    let h = Harness::new(11_500, defaults(300, 100, 600), &[("a", idle(900))]).await;
    h.lag(lag);
    h.install(model("a", 6000)).await;
    h.install(model("b", 8000)).await;
    h.install(model("c", 4000)).await;
    warm(&h, "a").await;
    h.filled("alice", "b").await;
    h.filled("alice", "c").await;
    dispatch(&h.svc, "model.load", json!({"app_id": "b"}), &admin()).await.unwrap();
    until("b requested", || h.spec("alice", "b").running).await;
    assert_eq!(h.entry_of("b").await.waiting.unwrap().blockers[0].app_id, "a");

    let r = tokio::time::timeout(Duration::from_secs(5), chat(&h.svc, "c")).await.expect("answered at once");
    assert_eq!((r.status, code(&r)), (503, "resource_busy"), "{}", r.json);
    assert!(message(&r).contains("b (until"), "{}", message(&r));
    assert_eq!(r.retry_after, Some(300), "b frees its memory one idle time after it loads");
    assert_eq!(h.requests("c"), 0);
}

#[tokio::test]
async fn a_request_queued_behind_an_earlier_one_names_it_() {
    a_request_queued_behind_an_earlier_one_names_it(false).await;
}

#[tokio::test]
async fn a_request_queued_behind_an_earlier_one_names_it_with_a_lagging_node() {
    a_request_queued_behind_an_earlier_one_names_it(true).await;
}

#[tokio::test]
async fn models_go_only_on_the_node_local_models_runs_on() {
    // K2: another node with a larger GPU is neither used nor given settings.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    {
        let mut w = h.cp.w.lock().unwrap();
        let mut other = w.statuses[NODE].clone();
        other.pools[0].total_mb = 64_000;
        other.pools[0].capacity_mb = 64_000;
        w.statuses.insert("gpu-server".into(), other);
    }
    h.install(model("big", 20_000)).await;
    h.install(model("small", 4000)).await;
    h.filled("alice", "big").await;
    warm(&h, "small").await;
    assert_eq!(h.cp.w.lock().unwrap().instances["small@alice"].node_id, NODE);

    let r = tokio::time::timeout(Duration::from_secs(5), chat(&h.svc, "big")).await.expect("answered at once");
    assert_eq!((r.status, code(&r)), (503, "insufficient_memory"), "{}", r.json);
    assert!(message(&r).contains(NODE), "{}", message(&r));

    let hw = dispatch(&h.svc, "hardware.get", json!({}), &admin()).await.unwrap();
    assert_eq!(hw["nodes"].as_array().unwrap().len(), 2, "every node is shown");
    assert_eq!(hw["model_node"], NODE, "the node models run on is named");
    let off = dispatch(&h.svc, "engine.select", json!({"node_id": "gpu-server", "engine": ENGINE_LLAMA_CPP, "detect": true}), &admin()).await;
    assert!(off.is_err());
    let off = dispatch(&h.svc, "device.set", json!({"node_id": "gpu-server", "enabled": false}), &admin()).await;
    assert!(off.is_err());
    tokio::time::sleep(Duration::from_millis(100)).await;
    let settings: Vec<String> = h.cp.w.lock().unwrap().node_settings.keys().cloned().collect();
    assert_eq!(settings, [NODE], "no settings written for another node");
}

#[tokio::test]
async fn a_node_turned_off_or_not_ready_fails_requests_at_once() {
    // K11: local-models and the scheduler decide alike which node takes models (`model_node_usable`).
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    h.filled("alice", "qwen").await;
    until("node settings", || h.cp.w.lock().unwrap().node_settings.contains_key(NODE)).await;

    dispatch(&h.svc, "device.set", json!({"node_id": NODE, "enabled": false}), &admin()).await.unwrap();
    let r = tokio::time::timeout(Duration::from_secs(5), chat(&h.svc, "qwen")).await.expect("answered at once");
    assert_eq!((r.status, code(&r)), (503, "insufficient_memory"), "{}", r.json);
    assert!(message(&r).contains("turned off"), "{}", message(&r));
    assert!(dispatch(&h.svc, "model.load", json!({"app_id": "qwen"}), &admin()).await.is_err());

    dispatch(&h.svc, "device.set", json!({"node_id": NODE, "enabled": true}), &admin()).await.unwrap();
    h.cp.w.lock().unwrap().device_states.insert(NODE.into(), "Offline".into());
    tokio::time::sleep(Duration::from_millis(20)).await;
    let r = tokio::time::timeout(Duration::from_secs(5), chat(&h.svc, "qwen")).await.expect("answered at once");
    assert_eq!((r.status, code(&r)), (503, "insufficient_memory"), "{}", r.json);
    assert_eq!(h.requests("qwen"), 0);

    h.cp.w.lock().unwrap().device_states.insert(NODE.into(), "Ready".into());
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(chat(&h.svc, "qwen").await.status, 200);
}

async fn a_failed_deploy_fails_the_request_at_once(lag: bool) {
    // K3: the deploy failed before the request; the node tries again only after its backoff.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.lag(lag);
    h.install(model("qwen", 4000)).await;
    h.filled("alice", "qwen").await;
    h.stub("qwen").fail_load.store(true, Ordering::SeqCst);
    h.report(
        "qwen",
        ModelNodeReport {
            state: ModelNodeState::Failed,
            failure: Some(ModelFailure::Deploy),
            reason: Some("engine build linux-x86_64-cpu: download failed: HTTP 404".into()),
            updated_at: T0 - 100,
            ..Default::default()
        },
    );

    let r = tokio::time::timeout(Duration::from_secs(5), chat(&h.svc, "qwen")).await.expect("answered without the load timeout");
    assert_eq!((r.status, code(&r)), (502, "engine_failed"), "{}", r.json);
    assert!(message(&r).contains("HTTP 404"), "{}", message(&r));
    until("request withdrawn", || !h.spec("alice", "qwen").running).await;
}

/// Owner 12-04 (TODO §7.1 item 7): a failure whose reason no longer holds is cleared. A deploy failure no longer holds
/// once the node reports the model deployed (local DV: ext-model-loader installed after the failure; the models stayed
/// `failed` with "ext-model-loader is not installed" until each was used again).
#[tokio::test]
async fn a_failed_deploy_is_cleared_once_the_node_deploys_the_model() {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    h.filled("alice", "qwen").await;
    let failed = |updated_at| ModelNodeReport {
        state: ModelNodeState::Failed,
        failure: Some(ModelFailure::Deploy),
        reason: Some("no build of llama.cpp works on this node: linux-x86_64-cpu: ext-model-loader is not installed on this node".into()),
        updated_at,
        ..Default::default()
    };
    h.report("qwen", failed(T0 - 100));
    let r = chat(&h.svc, "qwen").await;
    assert_eq!((r.status, code(&r)), (502, "engine_failed"), "{}", r.json);
    until("request withdrawn", || !h.spec("alice", "qwen").running).await;
    h.svc.invalidate().await;
    assert_eq!(h.entry_of("qwen").await.state, LmModelState::Failed);

    // The node tried again and failed again: still failed.
    h.report("qwen", failed(T0));
    h.svc.invalidate().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let entry = h.entry_of("qwen").await;
    assert_eq!(entry.state, LmModelState::Failed);
    assert!(entry.reason.unwrap().contains("not installed"));

    // Deployed now: the failure and its backoff are gone, a request starts the model at once.
    h.report("qwen", ModelNodeReport { state: ModelNodeState::Deployed, updated_at: T0 + 1, ..Default::default() });
    let mut entry = h.entry_of("qwen").await;
    for _ in 0..400 {
        if entry.state != LmModelState::Failed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
        h.svc.invalidate().await;
        entry = h.entry_of("qwen").await;
    }
    assert_eq!((entry.state, entry.reason), (LmModelState::Stopped, None));
    let r = chat(&h.svc, "qwen").await;
    assert_eq!(r.status, 200, "no backoff left: {}", r.json);
}

#[tokio::test]
async fn a_failed_deploy_fails_the_request_at_once_() {
    a_failed_deploy_fails_the_request_at_once(false).await;
}

#[tokio::test]
async fn a_failed_deploy_fails_the_request_at_once_with_a_lagging_node() {
    a_failed_deploy_fails_the_request_at_once(true).await;
}

async fn an_engine_that_exits_after_ready_is_restarted_and_the_request_waits(lag: bool) {
    // K6: the engine exits (node_daemon restarted); the node starts it again after its backoff.
    let h = Harness::new(16_000, defaults(300, 2000, 600), &[]).await;
    h.lag(lag);
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;
    let port = h.stub("qwen").port;
    let dead = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    h.engine_port("qwen@alice", dead).await;
    h.report(
        "qwen",
        ModelNodeReport {
            state: ModelNodeState::Failed,
            failure: Some(ModelFailure::Exited),
            reason: Some("the engine exited".into()),
            last_start_at: T0,
            updated_at: T0,
            ..Default::default()
        },
    );

    let pending = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "qwen").await }
    });
    until("the request noticed the engine is gone", || !h.svc.is_ready("qwen")).await;
    h.advance(500);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!pending.is_finished(), "the request waits for the restart");
    assert!(h.spec("alice", "qwen").running, "not failed: the node restarts the engine");

    h.report(
        "qwen",
        ModelNodeReport { state: ModelNodeState::Starting, last_start_at: T0 + 500, updated_at: T0 + 500, ..Default::default() },
    );
    tokio::time::sleep(Duration::from_millis(60)).await;
    h.advance(500);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!pending.is_finished() && h.spec("alice", "qwen").running, "loading counts from the restart");
    h.engine_port("qwen@alice", port).await;
    let r = pending.await.unwrap();
    assert_eq!(r.status, 200, "{}", r.json);
    assert_eq!(h.requests("qwen"), 1, "no new request");
}

#[tokio::test]
async fn an_engine_that_exits_after_ready_is_restarted_and_the_request_waits_() {
    an_engine_that_exits_after_ready_is_restarted_and_the_request_waits(false).await;
}

#[tokio::test]
async fn an_engine_that_exits_after_ready_is_restarted_and_the_request_waits_with_a_lagging_node() {
    an_engine_that_exits_after_ready_is_restarted_and_the_request_waits(true).await;
}

/// A keep_loaded model whose start failed: stopped, in its first backoff (30 s).
async fn failed_keep_loaded_model() -> Harness {
    let h = Harness::new(16_000, defaults(300, 840, 600), &[("qwen", keep_loaded())]).await;
    h.pause(true);
    h.install(model("qwen", 4000)).await;
    h.stub("qwen").fail_load.store(true, Ordering::SeqCst);
    h.pause(false);
    until("keep_loaded requested", || h.spec("alice", "qwen").running).await;
    until("activated", || h.cp.w.lock().unwrap().instances.values().any(|i| i.started)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    h.advance(601);
    until("the failed start stopped it", || !h.spec("alice", "qwen").running).await;
    until("instance stopped", || !h.cp.w.lock().unwrap().instances.values().any(|i| i.started)).await;
    h.svc.invalidate().await;
    assert_eq!(h.entry_of("qwen").await.state, LmModelState::Failed);
    h
}

#[tokio::test]
async fn a_keep_loaded_model_is_requested_again_after_its_backoff() {
    // K10: a failed start stops the model; keep_loaded asks for it again once the backoff is over.
    let h = failed_keep_loaded_model().await;
    h.stub("qwen").fail_load.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(h.requests("qwen"), 1, "not during the backoff");
    h.advance(31);
    until("loaded again", || h.svc.is_ready("qwen")).await;
    assert_eq!(h.requests("qwen"), 2);
}

#[tokio::test]
async fn a_failed_keep_loaded_model_that_was_unloaded_stays_unloaded() {
    let h = failed_keep_loaded_model().await;
    dispatch(&h.svc, "model.unload", json!({"app_id": "qwen"}), &admin()).await.unwrap();
    h.advance(31);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(h.requests("qwen"), 1);
}

#[tokio::test]
async fn model_list_shows_the_deploy_of_a_stopped_model() {
    // U1
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    h.filled("alice", "qwen").await;
    until("bound", || h.cp.w.lock().unwrap().instances.contains_key("qwen@alice")).await;
    let progress = ModelDeployProgress { build: "linux-x86_64-cpu".into(), size_bytes: 1000, downloaded_bytes: 250 };
    h.report(
        "qwen",
        ModelNodeReport { state: ModelNodeState::Deploying, deploying: Some(progress.clone()), updated_at: T0, ..Default::default() },
    );
    h.svc.invalidate().await;
    let entry = h.entry_of("qwen").await;
    assert_eq!(entry.state, LmModelState::Stopped);
    let deploy = entry.deploy.unwrap();
    assert_eq!((deploy.node_id.as_str(), deploy.state, deploy.progress), (NODE, LmDeployState::Deploying, Some(progress)));

    h.report(
        "qwen",
        ModelNodeReport {
            state: ModelNodeState::Failed,
            failure: Some(ModelFailure::Deploy),
            reason: Some("weights: cydir mismatch".into()),
            updated_at: T0,
            ..Default::default()
        },
    );
    h.svc.invalidate().await;
    let deploy = h.entry_of("qwen").await.deploy.unwrap();
    assert_eq!((deploy.state, deploy.reason.as_deref()), (LmDeployState::Failed, Some("weights: cydir mismatch")));

    h.report("qwen", ModelNodeReport { state: ModelNodeState::Stopped, updated_at: T0, ..Default::default() });
    h.svc.invalidate().await;
    assert_eq!(h.entry_of("qwen").await.deploy, None);
}

#[tokio::test]
async fn a_lost_aicc_instance_is_added_again() {
    // U8
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    until("registered and refreshed", || h.aicc.refreshes.load(Ordering::SeqCst) >= 1).await;
    h.aicc.registered.store(false, Ordering::SeqCst);
    h.install(model("qwen", 4000)).await;
    until("added again", || h.aicc.adds.load(Ordering::SeqCst) == 2).await;
    until("refreshed after the repair", || h.aicc.inventory.lock().unwrap().contains(&"qwen@local".to_string())).await;
}

#[tokio::test]
async fn an_aicc_instance_with_an_old_key_gets_the_entry_key() {
    // U8
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    until("registered and refreshed", || h.aicc.refreshes.load(Ordering::SeqCst) >= 1).await;
    *h.aicc.key.lock().unwrap() = "old-key".into();
    h.install(model("qwen", 4000)).await;
    until("key updated", || h.aicc.key_updates.load(Ordering::SeqCst) == 1).await;
    assert_eq!(*h.aicc.key.lock().unwrap(), KEY);
    until("refreshed after the repair", || h.aicc.inventory.lock().unwrap().contains(&"qwen@local".to_string())).await;
    assert_eq!(h.aicc.adds.load(Ordering::SeqCst), 1);
}

fn grants(h: &Harness) -> buckyos_api::LmAiccGrants {
    h.cp.w.lock().unwrap().settings.as_ref().unwrap().aicc_grants.clone()
}

fn local_visibility(h: &Harness, user: &str) -> Option<ProviderVisibility> {
    h.aicc.policies.lock().unwrap().get(user).and_then(|p| p.body.providers.get("local").and_then(|l| l.visible.clone()))
}

#[tokio::test]
async fn an_installed_model_is_free_and_visible_to_its_owner() {
    // U9(a): without a price a model is unusable, without a policy nobody sees `local`.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    until("0 price", || h.aicc.prices.lock().unwrap().contains_key("exact:qwen@local")).await;
    assert_eq!(h.aicc.prices.lock().unwrap()["exact:qwen@local"], json!({"input_token": 0, "output_token": 0}));
    until("visible to alice", || local_visibility(&h, "alice").is_some()).await;
    assert_eq!(local_visibility(&h, "alice"), Some(ProviderVisibility::AllModels));
    until("remembered", || grants(&h).visibility.contains("alice")).await;
    assert!(grants(&h).prices.contains("exact:qwen@local"));
    assert_eq!(h.aicc.policies.lock().unwrap()["alice"].source, PolicySource::Admin);
}

#[tokio::test]
async fn prices_and_policies_an_administrator_set_are_kept() {
    // U9(a)
    let aicc = FakeAicc::default();
    aicc.prices.lock().unwrap().insert("exact:qwen@local".into(), json!({"input_token": 0.5, "output_token": 1}));
    let mut hidden = PolicyBody::default();
    hidden.providers.insert("local".into(), buckyos_api::ProviderPolicy { visible: Some(ProviderVisibility::Hidden), ..Default::default() });
    aicc.policies.lock().unwrap().insert("alice".into(), admin_policy("alice", true, hidden, 3));
    let mut limited = PolicyBody::default();
    limited.price_coefficient = Some(2.0);
    aicc.policies.lock().unwrap().insert("bob".into(), admin_policy("bob", false, limited, 7));
    let h = Harness::with_aicc(16_000, defaults(300, 840, 600), &[], aicc).await;
    h.install(model("qwen", 4000)).await;
    h.install(Model { owner: "bob", ..model("other", 4000) }).await;

    until("bob sees local", || local_visibility(&h, "bob").is_some()).await;
    until("both owners handled", || grants(&h).visibility.len() == 2).await;
    let bob = h.aicc.policies.lock().unwrap()["bob"].clone();
    assert_eq!((bob.version, bob.enabled, bob.body.price_coefficient), (8, false, Some(2.0)), "the rest of bob's policy is kept");
    assert_eq!(local_visibility(&h, "alice"), Some(ProviderVisibility::Hidden), "alice's own decision is kept");
    assert_eq!(h.aicc.policies.lock().unwrap()["alice"].version, 3);
    assert_eq!(h.aicc.prices.lock().unwrap()["exact:qwen@local"], json!({"input_token": 0.5, "output_token": 1}));
    assert_eq!(h.aicc.prices.lock().unwrap()["exact:other@local"], json!({"input_token": 0, "output_token": 0}));
    assert_eq!(grants(&h).prices.into_iter().collect::<Vec<_>>(), ["exact:other@local"]);
}

#[tokio::test]
async fn uninstalling_removes_only_the_zero_price_local_models_wrote() {
    // U9(a)
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("a", 4000)).await;
    h.install(model("b", 4000)).await;
    until("both priced", || grants(&h).prices.len() == 2).await;
    {
        let mut prices = h.aicc.prices.lock().unwrap();
        prices.insert("exact:b@local".into(), json!({"input_token": 1, "output_token": 2}));
        prices.insert("exact:c@local".into(), json!({"input_token": 0, "output_token": 0}));
    }
    h.aicc.price_revision.fetch_add(1, Ordering::SeqCst);
    h.cp.w.lock().unwrap().specs.clear();
    until("forgotten", || grants(&h).prices.is_empty()).await;
    let prices: Vec<String> = h.aicc.prices.lock().unwrap().keys().cloned().collect();
    assert_eq!(prices, ["exact:b@local", "exact:c@local"], "a's 0 price went with it; b was changed, c was not ours");
}

#[tokio::test]
async fn model_list_cost_for_ten_users_with_five_models_each() {
    // U11: one `model.list` reads the control plane once (specs, instances, this node, one report per bound model);
    // a second within the poll period reuses that read.
    let mut h = Harness::new(256_000, defaults(300, 840, 600), &[]).await;
    let mut apps = Vec::new();
    for user in 0..10 {
        for app in 0..5 {
            let owner: &'static str = Box::leak(format!("user{user}").into_boxed_str());
            let app_id: &'static str = Box::leak(format!("m{user}x{app}").into_boxed_str());
            h.install(Model { owner, ..model(app_id, 1000) }).await;
            apps.push((owner, app_id));
        }
    }
    for (owner, app_id) in &apps {
        h.filled(owner, app_id).await;
    }
    until("all bound", || h.cp.w.lock().unwrap().instances.len() == 50).await;
    for l in h.loops.drain(..) {
        l.abort();
    }
    let config = ServiceConfig { poll: Duration::from_secs(1), ..test_config() };
    let svc = LocalModels::new(h.cp.clone(), h.clock.clone(), Arc::new(NoCatalog), config).await.unwrap();
    h.cp.w.lock().unwrap().calls.clear();
    assert_eq!(svc.model_list().await.unwrap().models.len(), 50);
    let calls = h.cp.w.lock().unwrap().calls.clone();
    let expected: BTreeMap<&str, u32> = BTreeMap::from([
        ("device_state", 1),
        ("instances", 1),
        ("model_report", 50),
        ("model_specs", 1),
        ("runtime_settings", 1),
        ("runtime_status", 1),
        ("stored_package_meta", 50),
    ]);
    assert_eq!(calls, expected);
    h.cp.w.lock().unwrap().calls.clear();
    svc.model_list().await.unwrap();
    let calls = h.cp.w.lock().unwrap().calls.clone();
    assert!(calls.is_empty(), "{calls:?}");
}

#[tokio::test]
async fn an_engine_is_probed_only_while_the_node_reports_it_running() {
    // K12: another App could answer 200 on the engine port; only the node's Starting / Ready report makes the probe count.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.cp.w.lock().unwrap().silent = true;
    h.install(model("qwen", 4000)).await;
    h.filled("alice", "qwen").await;
    let pending = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "qwen").await }
    });
    until("activated", || h.cp.w.lock().unwrap().instances.values().any(|i| i.started)).await;
    until("something answers on the port", || h.stub("qwen").up.load(Ordering::SeqCst)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!h.svc.is_ready("qwen") && !pending.is_finished(), "no report");

    h.report("qwen", ModelNodeReport { state: ModelNodeState::Stopped, updated_at: T0, ..Default::default() });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!h.svc.is_ready("qwen") && !pending.is_finished(), "the node reports it stopped");

    h.report("qwen", ModelNodeReport { state: ModelNodeState::Ready, last_start_at: T0 - 100, updated_at: T0, ..Default::default() });
    let r = pending.await.unwrap();
    assert_eq!(r.status, 200, "{}", r.json);
}

#[tokio::test]
async fn a_model_requested_again_before_its_stop_was_applied_is_ready_at_once() {
    // K12: released, and requested again after the scheduler stopped the instance but before the node acted on it: the
    // node sees Started again, so the engine never stopped and keeps its old `last_start_at`. It is still this model's
    // engine. The scheduler and the node are stepped by hand here; a lagging round is too short to hit by timing.
    let h = Harness::new(16_000, defaults(300, 840, 600), &[]).await;
    h.install(model("qwen", 4000)).await;
    warm(&h, "qwen").await;

    h.pause(true);
    dispatch(&h.svc, "model.unload", json!({"app_id": "qwen"}), &admin()).await.unwrap();
    h.cp.w.lock().unwrap().instances.get_mut("qwen@alice").unwrap().started = false;
    until("released", || !h.svc.is_ready("qwen")).await;
    h.advance(10);
    let pending = tokio::spawn({
        let svc = h.svc.clone();
        async move { chat(&svc, "qwen").await }
    });
    until("requested again", || h.spec("alice", "qwen").running).await;
    h.cp.w.lock().unwrap().instances.get_mut("qwen@alice").unwrap().started = true;
    h.pause(false);
    let r = tokio::time::timeout(Duration::from_secs(5), pending).await.expect("ready without a new start").unwrap();
    assert_eq!(r.status, 200, "{}", r.json);
    assert_eq!(h.cp.w.lock().unwrap().reports["qwen"].last_start_at, T0, "the engine was not started again");
    assert_eq!(h.requests("qwen"), 2);
}

#[tokio::test]
async fn a_running_model_that_grew_holds_its_current_need() {
    // K5: the scheduler books a running instance at `held_reservations(need_mb)`; the entry estimates the same way.
    let h = Harness::new(10_000, defaults(300, 100, 600), &[]).await;
    h.install(model("a", 4000)).await;
    h.install(model("b", 4000)).await;
    warm(&h, "a").await;
    h.filled("alice", "b").await;
    h.report("a", ModelNodeReport { state: ModelNodeState::Ready, measured_mb: Some(7000), updated_at: T0, ..Default::default() });
    until("a grew", || h.spec("alice", "a").model.unwrap().need_mb == 7000).await;
    assert_eq!(h.cp.w.lock().unwrap().instances["a@alice"].alloc.as_ref().unwrap().need_mb, 4000, "booked at bind time");

    let r = tokio::time::timeout(Duration::from_secs(5), chat(&h.svc, "b")).await.expect("answered at once");
    assert_eq!((r.status, code(&r)), (503, "resource_busy"), "{}", r.json);
    assert!(message(&r).contains("held by a"), "{}", message(&r));
    assert_eq!(h.requests("b"), 0);
}

#[tokio::test]
async fn settings_of_another_schema_are_refused_and_kept() {
    let cp = FakeCp::default();
    assert_eq!(crate::service::ensure_settings(&cp).await.unwrap().api_key.len(), 48, "first start writes a key");
    let old = LocalModelsSettings {
        schema: "buckyos.local_models.settings.v0".to_string(),
        api_key: KEY.to_string(),
        ..Default::default()
    };
    cp.w.lock().unwrap().settings = Some(old.clone());
    let error = crate::service::ensure_settings(&cp).await.unwrap_err().to_string();
    assert!(error.contains(buckyos_api::completed_install::PRE_RELEASE_DATA_HINT), "{error}");
    assert_eq!(cp.w.lock().unwrap().settings, Some(old));
}
