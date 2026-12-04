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
    choose_node, plan_activations, pool_caps, EngineNodeStatus, LedgerApp, LmModelEntry, LmModelSetRequest,
    LmModelState, LoadPolicy, LocalModelsDefaults, LocalModelsSettings, ModelEntrySettings, ModelInstanceAlloc,
    ModelNodeReport, ModelNodeState, ModelPool, ModelRuntimeSettings, ModelRuntimeStatus, ModelSpecSection,
    NodePools, PoolKind, ENGINE_LLAMA_CPP, ENGINE_TEST, LOCAL_MODELS_INFER_PATH, LOCAL_MODELS_SETTINGS_SCHEMA,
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

#[derive(Default)]
struct World {
    specs: BTreeMap<String, SpecView>,
    instances: BTreeMap<String, InstanceView>,
    statuses: BTreeMap<String, ModelRuntimeStatus>,
    node_settings: BTreeMap<String, ModelRuntimeSettings>,
    reports: BTreeMap<String, ModelNodeReport>,
    metas: BTreeMap<String, Value>,
    settings: Option<LocalModelsSettings>,
    stubs: BTreeMap<String, Arc<Stub>>,
    /// (spec key, running) for every write that changed the state.
    state_writes: Vec<(String, bool)>,
    paused: bool,
}

#[derive(Default)]
struct FakeCp {
    w: Mutex<World>,
}

#[async_trait]
impl ControlPlane for FakeCp {
    async fn model_specs(&self) -> CpResult<Vec<SpecView>> {
        Ok(self.w.lock().unwrap().specs.values().cloned().collect())
    }
    async fn spec(&self, key: &str) -> CpResult<Option<SpecView>> {
        Ok(self.w.lock().unwrap().specs.get(key).cloned())
    }
    async fn write_spec(&self, key: &str, revision: u64, running: Option<bool>, model: &ModelSpecSection) -> CpResult<()> {
        let mut w = self.w.lock().unwrap();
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
        Ok(self.w.lock().unwrap().instances.values().cloned().collect())
    }
    async fn model_nodes(&self) -> CpResult<Vec<String>> {
        Ok(self.w.lock().unwrap().statuses.keys().cloned().collect())
    }
    async fn runtime_status(&self, node_id: &str) -> CpResult<Option<ModelRuntimeStatus>> {
        Ok(self.w.lock().unwrap().statuses.get(node_id).cloned())
    }
    async fn runtime_settings(&self, node_id: &str) -> CpResult<Option<ModelRuntimeSettings>> {
        Ok(self.w.lock().unwrap().node_settings.get(node_id).cloned())
    }
    async fn put_runtime_settings(&self, node_id: &str, settings: &ModelRuntimeSettings, create_only: bool) -> CpResult<()> {
        let mut w = self.w.lock().unwrap();
        if create_only && w.node_settings.contains_key(node_id) {
            return Err(CpError::Other("exists".into()));
        }
        w.node_settings.insert(node_id.to_string(), settings.clone());
        Ok(())
    }
    async fn model_report(&self, _node_id: &str, app_id: &str) -> CpResult<Option<ModelNodeReport>> {
        Ok(self.w.lock().unwrap().reports.get(app_id).cloned())
    }
    async fn stored_package_meta(&self, pkg_objid: &str) -> CpResult<Option<Value>> {
        Ok(self.w.lock().unwrap().metas.get(pkg_objid).cloned())
    }
    async fn load_settings(&self) -> CpResult<Option<LocalModelsSettings>> {
        Ok(self.w.lock().unwrap().settings.clone())
    }
    async fn save_settings(&self, settings: &LocalModelsSettings) -> CpResult<()> {
        self.w.lock().unwrap().settings = Some(settings.clone());
        Ok(())
    }
}

fn runs_as(section: &ModelSpecSection) -> ModelSpecSection {
    ModelSpecSection { requested_at: 0, ..section.clone() }
}

/// One round of the scheduler (bind, FIFO activation with `plan_activations`, stop) and the
/// node (the stub engine follows the instance's target state).
fn schedule(w: &mut World) {
    if w.paused {
        return;
    }
    let specs: Vec<SpecView> = w.specs.values().filter(|s| s.model.is_some()).cloned().collect();
    w.instances.retain(|id, _| specs.iter().any(|s| s.app_instance_id() == *id));
    let nodes: Vec<NodePools> = w
        .statuses
        .iter()
        .map(|(n, s)| NodePools { node_id: n.clone(), enabled: s.enabled, pools: pool_caps(s) })
        .collect();
    for spec in &specs {
        let section = spec.model.as_ref().unwrap();
        let id = spec.app_instance_id();
        let rebind = match w.instances.get(&id) {
            None => true,
            Some(i) => !i.started && i.alloc.as_ref().is_none_or(|a| a.need_mb != section.need_mb || a.device != section.device),
        };
        if rebind {
            if let Some(choice) = choose_node(&nodes, section.need_mb, &section.device) {
                let mut alloc = ModelInstanceAlloc::from_placement(&choice.placement, section.need_mb, &section.device);
                alloc.spec = Some(runs_as(section));
                let port = w.stubs.get(&spec.app_id).map(|s| s.port);
                w.instances.insert(
                    id.clone(),
                    InstanceView { app_instance_id: id.clone(), node_id: choice.node_id, started: false, engine_port: port, alloc: Some(alloc) },
                );
            }
        }
    }
    let node_ids: Vec<String> = w.statuses.keys().cloned().collect();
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
                reservations: inst.alloc.as_ref().map(|a| a.reservations.clone()).unwrap_or_default(),
                running: inst.started,
                wants_running: spec.running,
                requested_at: spec.model.as_ref().unwrap().requested_at,
            });
        }
        for spec in stops {
            w.instances.get_mut(&spec.app_instance_id()).unwrap().started = false;
            if let Some(stub) = w.stubs.get(&spec.app_id) {
                stub.up.store(false, Ordering::SeqCst);
            }
        }
        for id in plan_activations(&pools, &apps) {
            let spec = specs.iter().find(|s| s.app_instance_id() == id).unwrap().clone();
            let section = spec.model.as_ref().unwrap();
            let inst = w.instances.get_mut(&id).unwrap();
            inst.started = true;
            if let Some(alloc) = inst.alloc.as_mut() {
                alloc.spec = Some(runs_as(section));
            }
            if let Some(stub) = w.stubs.get(&spec.app_id) {
                *stub.engine.lock().unwrap() = section.engine.clone();
                *stub.key.lock().unwrap() = section.api_key.clone();
                stub.up.store(!stub.fail_load.load(Ordering::SeqCst), Ordering::SeqCst);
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
        self.registered.store(true, Ordering::SeqCst);
        Ok(())
    }
    async fn refresh(&self) -> Result<(), String> {
        if !self.registered.load(Ordering::SeqCst) {
            return Err("unknown instance".into());
        }
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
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
            });
        }
        let clock = Arc::new(FakeClock(AtomicU64::new(T0)));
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
    assert_eq!(h.entry_of("qwen").await.state, LmModelState::Failed);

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
    let report = |measured_mb: u64| ModelNodeReport {
        state: ModelNodeState::Ready,
        measured_mb: Some(measured_mb),
        last_start_at: T0 + 10,
        updated_at: T0 + 10,
        ..Default::default()
    };
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(2500));
    h.advance(1);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(h.spec("alice", "qwen").model.unwrap().need_mb, 4000, "this run has not served a request yet");
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(4700));
    until("a larger reading counts at once", || h.spec("alice", "qwen").model.unwrap().need_mb == 4700).await;

    let name = h.filled("alice", "qwen").await.served_name;
    assert_eq!(chat(&h.svc, &name).await.status, 200);
    h.cp.w.lock().unwrap().reports.insert("qwen".into(), report(4300));
    until("lowered once the run has served", || h.spec("alice", "qwen").model.unwrap().need_mb == 4300).await;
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
