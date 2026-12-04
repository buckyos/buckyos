// Scheduler rounds for `model` Apps (notepads/local-model-runtime-todo.md §4.7, §8) and the
// L5-4 regression: without model Apps the scheduler writes exactly what it wrote before.
use std::collections::{BTreeMap, HashMap};

use buckyos_api::{
    model_engine_port, AppDoc, AppId, AppInstanceId, AppRunMode, AppServiceInstanceConfig,
    AppServiceSpec, AppType, DeploymentIdentity, KernelServiceSpec, ModelFile, ModelPool,
    ModelRuntimeSettings, ModelRuntimeStatus, ModelSpecSection, NodeConfig, PlacementTier,
    PoolKind, ServiceEndpointConfig, ServiceExposeConfig, ServiceExposeRouteConfig,
    ServiceInstanceState, ServiceProtocol, ServiceSpecConfig, ServiceState, SubPkgDesc,
    ZoneConfig, MODEL_RUNTIME_STATUS_SCHEMA, MODEL_SUB_PKG_KEY, POOL_MEM,
};
use buckyos_kit::{set_json_by_path, KVAction};
use name_lib::{DeviceDocument, DeviceInfo, ZoneDocument, DID};
use ndn_lib::NamedObject;
use serde_json::{json, Value};

use crate::system_config_agent::build_schedule_plan;

const DOMAIN: &str = "home.example.com";
const SNAPSHOT_KEY: &str = "system/scheduler/snapshot";
const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/testdata/no_model_rounds.golden.json");

fn zone_config() -> String {
    let owner_key = serde_json::from_value(json!({
        "kty": "OKP", "crv": "Ed25519", "x": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    }))
    .unwrap();
    let mut zone = ZoneDocument::new(DID::new("web", DOMAIN), DID::new("bns", "alice"), owner_key);
    zone.hostname = DOMAIN.to_string();
    let zone = serde_json::to_string(&zone).unwrap();
    serde_json::to_string(&ZoneConfig::new(zone)).unwrap()
}

pub(crate) fn device_info(node_id: &str, device_type: &str, containers: bool) -> DeviceInfo {
    let mut doc = DeviceDocument::new(node_id, "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string());
    doc.id = DID::new("web", &format!("{node_id}.{DOMAIN}"));
    doc.device_type = device_type.to_string();
    doc.net_id = Some("lan".to_string());
    doc.support_container = containers;
    let mut info = DeviceInfo::from_device_doc(&doc);
    info.arch = "amd64".to_string();
    info.os = "linux".to_string();
    info.update_time = 1;
    info.cpu_mhz = Some(4000);
    info.total_mem = Some(64 * 1024 * 1024 * 1024);
    info.mem_usage = Some(0);
    info
}

pub(crate) fn empty_node_config(node_id: &str) -> String {
    json!({"node_id": node_id, "node_did": format!("did:web:{node_id}.{DOMAIN}"), "kernel": {},
           "frame_services": {}, "state": buckyos_api::NodeState::Running, "apps": {}})
    .to_string()
}

/// A Zone with the given nodes (`(id, device type, containers)`), no Apps.
pub(crate) fn zone_input(nodes: &[(&str, &str, bool)]) -> HashMap<String, String> {
    let mut input = HashMap::from([("boot/config".to_string(), zone_config())]);
    for (node_id, device_type, containers) in nodes {
        input.insert(
            format!("devices/{node_id}/info"),
            serde_json::to_string(&device_info(node_id, device_type, *containers)).unwrap(),
        );
        input.insert(format!("nodes/{node_id}/config"), empty_node_config(node_id));
        input.insert(format!("nodes/{node_id}/gateway_config"), "{}".to_string());
    }
    input
}

/// AppDocs carry their build time; a fixed one keeps object ids and outputs stable.
fn fixed_time(mut doc: AppDoc) -> AppDoc {
    doc.create_time = 1_700_000_000;
    doc.last_update_time = 0;
    doc.exp = 1_800_000_000;
    doc
}

pub(crate) fn user_app_spec(doc: AppDoc, app_index: u16, state: ServiceState) -> AppServiceSpec {
    let doc = fixed_time(doc);
    let app_instance_id =
        AppInstanceId::new(AppId::from_app_did(doc.app_did()).unwrap(), "alice").unwrap();
    let name = app_instance_id.app_id().as_str().split('.').next().unwrap().to_string();
    let mut spec_config = ServiceSpecConfig::default();
    for (service, endpoint) in &doc.service_config_tips.service_endpoints {
        spec_config.service_config.insert(
            service.clone(),
            ServiceEndpointConfig { protocol: endpoint.protocol.clone(), inner_port: endpoint.inner_port },
        );
    }
    AppServiceSpec {
        app_instance_id: app_instance_id.clone(),
        app_did: doc.app_did().clone(),
        deployment: DeploymentIdentity {
            app_instance_id,
            task_id: format!("install-{name}"),
            app_doc_object_id: doc.gen_obj_id().0,
            spec_generation: 1,
            pikg_digest: None,
        },
        app_doc: doc,
        app_name: name.clone(),
        app_host_name: name,
        app_index,
        owner_user_id: "alice".to_string(),
        permission: Vec::new(),
        selected_components: Vec::new(),
        packages: Vec::new(),
        enable: true,
        expected_instance_count: 1,
        state,
        spec_config,
        model: None,
    }
}

fn pkg(name: &str, seed: u8) -> SubPkgDesc {
    SubPkgDesc::new(name).package_meta_object_id(ndn_lib::ObjId::new_by_raw("pkg".into(), vec![seed; 32]))
}

fn owner() -> DID {
    DID::new("bns", "alice")
}

fn docker_app(name: &str, app_index: u16, state: ServiceState) -> AppServiceSpec {
    let doc = AppDoc::builder(AppType::AppService, name, "0.1.0", "alice", &owner())
        .amd64_docker_image(pkg(&format!("all.image.{name}.alice.bns.did#0.1.0"), app_index as u8).docker_image_name(format!("{name}:0.1.0")))
        .service_port("www", 8080)
        .build()
        .unwrap();
    let mut spec = user_app_spec(doc, app_index, state);
    spec.spec_config.expose_config.insert("www".to_string(), ServiceExposeConfig {
        route: ServiceExposeRouteConfig::Web { sub_hostname: vec![name.to_string()], expose_uri: None },
        ..ServiceExposeConfig::default()
    });
    spec
}

fn script_app(name: &str, app_index: u16, state: ServiceState) -> AppServiceSpec {
    let doc = AppDoc::builder(AppType::AppService, name, "0.1.0", "alice", &owner())
        .script_pkg(pkg(&format!("all.script.{name}.alice.bns.did#0.1.0"), app_index as u8))
        .service_port("www", 3000)
        .build()
        .unwrap();
    user_app_spec(doc, app_index, state)
}

fn web_app(name: &str, app_index: u16) -> AppServiceSpec {
    let doc = AppDoc::builder(AppType::Web, name, "0.1.0", "alice", &owner())
        .web_pkg(pkg(&format!("web.{name}.alice.bns.did#0.1.0"), app_index as u8))
        .build()
        .unwrap();
    let mut spec = user_app_spec(doc, app_index, ServiceState::Running);
    spec.spec_config.expose_config.insert("www".to_string(), ServiceExposeConfig {
        route: ServiceExposeRouteConfig::Web { sub_hostname: vec![name.to_string()], expose_uri: None },
        ..ServiceExposeConfig::default()
    });
    spec
}

fn kernel_service(doc: AppDoc, name: &str, port: u16) -> KernelServiceSpec {
    let mut spec_config = ServiceSpecConfig::default();
    spec_config.service_config.insert(
        "www".to_string(),
        ServiceEndpointConfig { protocol: ServiceProtocol::Http, inner_port: port },
    );
    spec_config.expose_config.insert("www".to_string(), ServiceExposeConfig {
        route: ServiceExposeRouteConfig::Web { sub_hostname: Vec::new(), expose_uri: Some(format!("/kapi/{name}")) },
        ..ServiceExposeConfig::default()
    });
    KernelServiceSpec {
        service_doc: fixed_time(doc),
        enable: true,
        app_index: 0,
        expected_instance_count: 1,
        state: ServiceState::New,
        spec_config,
    }
}

pub(crate) fn put_spec(input: &mut HashMap<String, String>, spec: &AppServiceSpec) {
    input.insert(
        buckyos_api::user_app_spec_key(&spec.owner_user_id, spec.app_id()),
        serde_json::to_string(spec).unwrap(),
    );
}

pub(crate) fn set_spec_state(input: &mut HashMap<String, String>, spec: &AppServiceSpec, state: ServiceState) {
    let mut spec = spec.clone();
    spec.state = state;
    put_spec(input, &spec);
}

/// What the system config holds after the scheduler's transaction.
pub(crate) fn apply_tx(input: &mut HashMap<String, String>, tx: &HashMap<String, KVAction>) {
    let mut keys: Vec<_> = tx.keys().collect();
    keys.sort();
    for key in keys {
        match &tx[key] {
            KVAction::Create(value) | KVAction::Update(value) => {
                input.insert(key.clone(), value.clone());
            }
            KVAction::SetByJsonPath(paths) => {
                let mut doc: Value = serde_json::from_str(input.get(key).unwrap_or_else(|| panic!("set on missing key {key}"))).unwrap();
                let mut paths: Vec<_> = paths.iter().collect();
                paths.sort_by(|a, b| a.0.cmp(b.0));
                for (path, value) in paths {
                    set_json_by_path(&mut doc, path, value.as_ref());
                }
                input.insert(key.clone(), doc.to_string());
            }
            KVAction::Remove => {
                input.remove(key);
            }
            KVAction::Append(_) => panic!("unexpected append to {key}"),
        }
    }
}

fn zero_times(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if key == "schedule_time" || key == "last_update_time" {
                    *child = json!(0);
                } else if key == "service_info_refresh_times" {
                    if let Value::Object(times) = child {
                        for time in times.values_mut() {
                            *time = json!(0);
                        }
                    }
                } else {
                    zero_times(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(zero_times),
        _ => {}
    }
}

fn normalized(key: &str, raw: Option<&String>) -> Value {
    let Some(raw) = raw else { return Value::Null };
    if key == "system/rbac/policy" {
        let mut lines: Vec<_> = raw.lines().collect();
        lines.sort();
        return json!(lines);
    }
    let mut value = serde_json::from_str(raw).unwrap_or_else(|_| json!(raw));
    zero_times(&mut value);
    value
}

/// One scheduler round as `schedule_loop` runs it: plan, apply, persist the snapshot.
/// Returns every key the round wrote with its resulting value.
pub(crate) async fn round(input: &mut HashMap<String, String>) -> BTreeMap<String, Value> {
    let plan = build_schedule_plan(input, false).await.expect("schedule round");
    apply_tx(input, &plan.tx_actions);
    let mut written: BTreeMap<String, Value> = plan
        .tx_actions
        .keys()
        .map(|key| (key.clone(), normalized(key, input.get(key))))
        .collect();
    if plan.need_persist_snapshot {
        input.insert(SNAPSHOT_KEY.to_string(), serde_json::to_string(&plan.schedule_snapshot).unwrap());
        written.insert(SNAPSHOT_KEY.to_string(), normalized(SNAPSHOT_KEY, input.get(SNAPSHOT_KEY)));
    }
    written
}

/// L5-4: a Zone without model Apps goes through install, stop, start, a script App on a
/// node without containers, a static web App, kernel services and an uninstall; every
/// round's writes equal the golden captured from the scheduler before the model pass.
/// `UPDATE_SCHEDULER_GOLDEN=1` rewrites the golden.
#[tokio::test]
async fn without_model_apps_every_round_writes_what_it_wrote_before() {
    let mut input = zone_input(&[("ood1", "ood", true), ("node2", "server", false)]);
    // ood1 half used: services without a container land on node2 whatever the spec order.
    let mut ood1 = device_info("ood1", "ood", true);
    ood1.mem_usage = Some(32 * 1024 * 1024 * 1024);
    input.insert("devices/ood1/info".to_string(), serde_json::to_string(&ood1).unwrap());
    input.insert("services/scheduler/spec".to_string(), serde_json::to_string(&kernel_service(buckyos_api::generate_scheduler_service_doc(), "scheduler", 4100)).unwrap());
    input.insert("services/control-panel/spec".to_string(), serde_json::to_string(&kernel_service(buckyos_api::generate_control_panel_service_doc(), "control-panel", 4020)).unwrap());
    let notes = docker_app("notes", 11, ServiceState::New);
    let pad = script_app("pad", 12, ServiceState::New);
    let site = web_app("site", 13);
    let idle = docker_app("idle", 14, ServiceState::Stopped);
    for spec in [&notes, &pad, &site, &idle] {
        put_spec(&mut input, spec);
    }

    let mut rounds = Vec::new();
    let steps: [(&str, Option<(&AppServiceSpec, ServiceState)>); 10] = [
        ("install", None),
        ("settle", None),
        ("steady", None),
        ("stop notes", Some((&notes, ServiceState::Stopped))),
        ("stop notes settle", None),
        ("start notes", Some((&notes, ServiceState::Running))),
        ("start notes settle", None),
        ("start idle", Some((&idle, ServiceState::Running))),
        ("uninstall pad", Some((&pad, ServiceState::Deleted))),
        ("uninstall pad settle", None),
    ];
    for (label, change) in steps {
        if let Some((spec, state)) = change {
            set_spec_state(&mut input, spec, state);
        }
        rounds.push(json!({"label": label, "written": round(&mut input).await}));
    }
    let actual = Value::Array(rounds);

    if std::env::var("UPDATE_SCHEDULER_GOLDEN").is_ok() {
        std::fs::create_dir_all(std::path::Path::new(GOLDEN).parent().unwrap()).unwrap();
        std::fs::write(GOLDEN, serde_json::to_string_pretty(&actual).unwrap()).unwrap();
        return;
    }
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(GOLDEN).expect("golden file")).unwrap();
    let (Value::Array(expected), Value::Array(actual)) = (&golden, &actual) else { unreachable!() };
    assert_eq!(expected.len(), actual.len());
    for (expected, actual) in expected.iter().zip(actual) {
        assert_eq!(expected, actual, "round `{}` differs", expected["label"]);
    }
}


// ---------------------------------------------------------------------------
// model Apps
// ---------------------------------------------------------------------------

fn model_app(name: &str, app_index: u16, need_mb: u64, device: &str) -> AppServiceSpec {
    let doc = AppDoc::builder(AppType::Model, name, "1.0.0", "alice", &owner())
        .other_pkg(MODEL_SUB_PKG_KEY, pkg(&format!("model.{name}.alice.bns.did#1.0.0"), app_index as u8))
        .build()
        .unwrap();
    let mut spec = user_app_spec(doc, app_index, ServiceState::Stopped);
    spec.enable = false;
    spec.model = Some(ModelSpecSection {
        content: format!("cydir:{name}"),
        format: "gguf".to_string(),
        mode: Default::default(),
        files: vec![ModelFile { role: "model".to_string(), name: format!("{name}.gguf") }],
        catalog: Default::default(),
        variant: "q4_k_m".to_string(),
        engine: "llama.cpp".to_string(),
        device: device.to_string(),
        served_name: name.to_string(),
        need_mb,
        ctx_size: 4096,
        parallel: 1,
        api_key: format!("key-{name}"),
        requested_at: 0,
    });
    spec
}

/// `(pool name, capacity MiB)`; `mem` is system memory, any other name a GPU.
fn put_model_runtime(input: &mut HashMap<String, String>, node_id: &str, pools: &[(&str, u64)], enabled: bool) {
    let pools = pools
        .iter()
        .map(|(name, capacity_mb)| {
            let gpu = *name != POOL_MEM;
            ModelPool {
                name: name.to_string(),
                kind: if gpu { PoolKind::Gpu } else { PoolKind::Mem },
                total_mb: *capacity_mb,
                reserved_mb: 0,
                limit_mb: None,
                capacity_mb: *capacity_mb,
                device: gpu.then(|| name.to_string()),
            }
        })
        .collect();
    let status = ModelRuntimeStatus {
        schema: MODEL_RUNTIME_STATUS_SCHEMA.to_string(),
        platform: "linux-x86_64".to_string(),
        os_version: None,
        devices: Vec::new(),
        pools,
        engines: BTreeMap::new(),
        detect_seq: 0,
        enabled,
    };
    let settings = ModelRuntimeSettings { enabled, ..Default::default() };
    input.insert(buckyos_api::model_runtime_status_key(node_id), serde_json::to_string(&status).unwrap());
    input.insert(buckyos_api::model_runtime_settings_key(node_id), serde_json::to_string(&settings).unwrap());
}

/// What local-models does to ask for a model: spec `running`, `requested_at` now.
fn request(input: &mut HashMap<String, String>, spec: &mut AppServiceSpec, at: u64) {
    spec.state = ServiceState::Running;
    spec.model.as_mut().unwrap().requested_at = at;
    put_spec(input, spec);
}

fn release(input: &mut HashMap<String, String>, spec: &mut AppServiceSpec) {
    spec.state = ServiceState::Stopped;
    put_spec(input, spec);
}

fn edit_model(input: &mut HashMap<String, String>, spec: &mut AppServiceSpec, edit: impl FnOnce(&mut ModelSpecSection)) {
    edit(spec.model.as_mut().unwrap());
    put_spec(input, spec);
}

/// The model App's node config entry: `(node, entry)`. Every node config must still parse and
/// validate as the scheduler and node_daemon read it.
fn entry(input: &HashMap<String, String>, spec: &AppServiceSpec) -> Option<(String, AppServiceInstanceConfig)> {
    let mut found = None;
    for (key, raw) in input {
        let parts: Vec<_> = key.split('/').collect();
        if !matches!(parts.as_slice(), ["nodes", _, "config"]) {
            continue;
        }
        let node: NodeConfig = serde_json::from_str(raw).unwrap_or_else(|e| panic!("{key}: {e}"));
        for config in node.apps.values() {
            config.node_execution_spec.validate_against(&config.deployment).unwrap();
        }
        if let Some(config) = node.apps.get(&spec.app_instance_id) {
            assert!(found.is_none(), "{} has entries on two nodes", spec.app_instance_id);
            found = Some((parts[1].to_string(), config.clone()));
        }
    }
    found
}

fn target(input: &HashMap<String, String>, spec: &AppServiceSpec) -> Option<ServiceInstanceState> {
    entry(input, spec).map(|(_, config)| config.target_state)
}

fn started(input: &HashMap<String, String>, spec: &AppServiceSpec) -> bool {
    target(input, spec) == Some(ServiceInstanceState::Started)
}

/// `(node, tier, [(pool, MiB)])` of the model App's allocation.
fn placement(input: &HashMap<String, String>, spec: &AppServiceSpec) -> Option<(String, PlacementTier, Vec<(String, u64)>)> {
    let (node, config) = entry(input, spec)?;
    let alloc = config.model.expect("a model instance carries its allocation");
    Some((node, alloc.tier, alloc.reservations.into_iter().map(|r| (r.pool, r.mb)).collect()))
}

fn res(pools: &[(&str, u64)]) -> Vec<(String, u64)> {
    pools.iter().map(|(pool, mb)| (pool.to_string(), *mb)).collect()
}

fn one_node_zone(pools: &[(&str, u64)]) -> HashMap<String, String> {
    let mut input = zone_input(&[("ood1", "ood", true)]);
    put_model_runtime(&mut input, "ood1", pools, true);
    input
}

/// A spec born `stopped` gets a stopped instance with its allocation, the engine port and the
/// node's copy of the `model` section; a request starts it, a release stops it, and an
/// unchanged spec writes nothing.
#[tokio::test]
async fn a_model_app_is_bound_stopped_then_started_on_request() {
    let mut input = one_node_zone(&[("mem", 16000), ("gpu0", 8000)]);
    let mut a = model_app("qa", 21, 4000, "auto");
    put_spec(&mut input, &a);
    let spec_key = buckyos_api::user_app_spec_key("alice", a.app_id());

    let written = round(&mut input).await;
    assert!(!written.contains_key(&spec_key), "the scheduler does not write a model App spec");
    let (node, config) = entry(&input, &a).expect("bound while stopped");
    assert_eq!(node, "ood1");
    assert_eq!(config.target_state, ServiceInstanceState::Stopped);
    assert_eq!(config.run_mode, AppRunMode::Native);
    assert_eq!(config.service_ports_config, HashMap::from([("engine".to_string(), model_engine_port(21))]));
    assert!(config.removal.is_none());
    let alloc = config.model.clone().unwrap();
    assert_eq!((alloc.tier, alloc.need_mb, alloc.device.as_str()), (PlacementTier::Gpu, 4000, "auto"));
    assert_eq!(placement(&input, &a).unwrap().2, res(&[("gpu0", 4000)]));
    assert_eq!(alloc.spec.as_ref(), a.model.as_ref());
    assert!(!round(&mut input).await.contains_key("nodes/ood1/config"), "stable");

    request(&mut input, &mut a, 100);
    round(&mut input).await;
    assert!(started(&input, &a));
    let (_, config) = entry(&input, &a).unwrap();
    assert_eq!(config.model.as_ref().unwrap().spec.as_ref().unwrap().requested_at, 0);
    assert!(!round(&mut input).await.contains_key("nodes/ood1/config"), "stable");
    if std::env::var("PRINT_MODEL_ENTRY").is_ok() {
        println!("{}", serde_json::to_string_pretty(&config).unwrap());
    }

    release(&mut input, &mut a);
    round(&mut input).await;
    assert_eq!(target(&input, &a), Some(ServiceInstanceState::Stopped));
    assert!(!round(&mut input).await.contains_key("nodes/ood1/config"), "stable");
}

/// One pool that holds one big model: A runs, B and then C ask. B waits and A keeps
/// running; C is small enough to fit but does not pass B. Once A is released, B (and C,
/// which then fits beside it) start in that round.
#[tokio::test]
async fn one_pool_is_first_come_first_served_without_preemption() {
    let mut input = one_node_zone(&[("mem", 2000), ("gpu0", 8000)]);
    let mut a = model_app("first", 21, 6000, "auto");
    let mut b = model_app("zz-big", 22, 6000, "auto");
    let mut c = model_app("aa-small", 23, 2000, "auto");
    for spec in [&a, &b, &c] {
        put_spec(&mut input, spec);
    }
    round(&mut input).await;
    for spec in [&a, &b, &c] {
        assert_eq!(placement(&input, spec).unwrap().1, PlacementTier::Gpu);
    }

    request(&mut input, &mut a, 100);
    round(&mut input).await;
    assert!(started(&input, &a));

    request(&mut input, &mut b, 200);
    request(&mut input, &mut c, 300);
    for _ in 0..2 {
        round(&mut input).await;
        assert!(started(&input, &a), "no preemption");
        assert!(!started(&input, &b), "B waits for A");
        assert!(!started(&input, &c), "C does not pass B");
    }

    release(&mut input, &mut a);
    round(&mut input).await;
    assert!(!started(&input, &a));
    assert!(started(&input, &b));
    assert!(started(&input, &c));
}

/// The earlier request wins the pool even when its App sorts later; the later one starts
/// when the earlier is released.
#[tokio::test]
async fn waiting_requests_start_in_request_order() {
    let mut input = one_node_zone(&[("mem", 2000), ("gpu0", 8000)]);
    let mut b = model_app("zz-early", 22, 6000, "auto");
    let mut c = model_app("aa-late", 23, 6000, "auto");
    put_spec(&mut input, &b);
    put_spec(&mut input, &c);
    round(&mut input).await;
    request(&mut input, &mut b, 200);
    request(&mut input, &mut c, 300);
    round(&mut input).await;
    assert!(started(&input, &b));
    assert!(!started(&input, &c));
    release(&mut input, &mut b);
    round(&mut input).await;
    assert!(started(&input, &c));
}

/// Models on unrelated pools do not affect each other.
#[tokio::test]
async fn models_on_unrelated_pools_start_together() {
    let mut input = one_node_zone(&[("mem", 4000), ("gpu0", 6000), ("gpu1", 6000)]);
    let mut a = model_app("on-gpu0", 21, 5000, "gpu0");
    let mut b = model_app("on-gpu1", 22, 5000, "gpu1");
    put_spec(&mut input, &a);
    put_spec(&mut input, &b);
    round(&mut input).await;
    assert_eq!(placement(&input, &a).unwrap().2, res(&[("gpu0", 5000)]));
    assert_eq!(placement(&input, &b).unwrap().2, res(&[("gpu1", 5000)]));
    request(&mut input, &mut a, 100);
    round(&mut input).await;
    request(&mut input, &mut b, 200);
    round(&mut input).await;
    assert!(started(&input, &a) && started(&input, &b));
}

/// `auto`: all on the GPU, else partly on the CPU (the GPU pool filled, the rest in memory),
/// else CPU only; what fits nowhere is not bound. A node without a dedicated GPU pool
/// (Apple Silicon, integrated GPUs) books system memory only.
#[tokio::test]
async fn auto_placement_books_gpu_partial_or_cpu() {
    let mut input = one_node_zone(&[("mem", 16000), ("gpu0", 8000)]);
    let gpu = model_app("fits-gpu", 21, 6000, "auto");
    let partial = model_app("partial", 22, 12000, "auto");
    let too_big = model_app("too-big", 23, 30000, "auto");
    for spec in [&gpu, &partial, &too_big] {
        put_spec(&mut input, spec);
    }
    round(&mut input).await;
    assert_eq!(placement(&input, &gpu).unwrap().1, PlacementTier::Gpu);
    assert_eq!(placement(&input, &gpu).unwrap().2, res(&[("gpu0", 6000)]));
    assert_eq!(placement(&input, &partial).unwrap().1, PlacementTier::Partial);
    assert_eq!(placement(&input, &partial).unwrap().2, res(&[("gpu0", 8000), ("mem", 4000)]));
    assert!(entry(&input, &too_big).is_none());

    let mut input = one_node_zone(&[("mem", 16000)]);
    let cpu = model_app("on-cpu", 21, 6000, "auto");
    put_spec(&mut input, &cpu);
    round(&mut input).await;
    assert_eq!(placement(&input, &cpu).unwrap().1, PlacementTier::Cpu);
    assert_eq!(placement(&input, &cpu).unwrap().2, res(&[("mem", 6000)]));
}

/// A new `need_mb` that breaks a suspended instance's allocation rebinds it; while it runs
/// it is not touched (only its copy of the spec follows), and it is rebound once stopped.
#[tokio::test]
async fn need_mb_change_rebinds_only_a_suspended_instance() {
    let mut input = one_node_zone(&[("mem", 16000), ("gpu0", 8000)]);
    let mut a = model_app("grows", 21, 4000, "auto");
    put_spec(&mut input, &a);
    round(&mut input).await;
    assert_eq!(placement(&input, &a).unwrap().2, res(&[("gpu0", 4000)]));

    edit_model(&mut input, &mut a, |m| m.need_mb = 10000);
    round(&mut input).await;
    assert_eq!(placement(&input, &a).unwrap().1, PlacementTier::Partial);
    assert_eq!(placement(&input, &a).unwrap().2, res(&[("gpu0", 8000), ("mem", 2000)]));

    request(&mut input, &mut a, 100);
    round(&mut input).await;
    assert!(started(&input, &a));
    edit_model(&mut input, &mut a, |m| m.need_mb = 4000);
    round(&mut input).await;
    assert!(started(&input, &a));
    let (_, config) = entry(&input, &a).unwrap();
    let alloc = config.model.unwrap();
    assert_eq!((alloc.tier, alloc.need_mb), (PlacementTier::Partial, 10000), "a running instance keeps its allocation");
    assert_eq!(alloc.spec.unwrap().need_mb, 4000);

    release(&mut input, &mut a);
    round(&mut input).await;
    assert!(!started(&input, &a));
    assert_eq!(placement(&input, &a).unwrap().2, res(&[("gpu0", 4000)]));
}

/// Two nodes: the one that fits; when both fit, the full GPU fit; a node whose admin turned
/// local models off is never chosen.
#[tokio::test]
async fn nodes_are_chosen_by_capacity_and_gpu_fit() {
    let mut input = zone_input(&[("ood1", "ood", true), ("node2", "server", true)]);
    put_model_runtime(&mut input, "ood1", &[("mem", 8000)], true);
    put_model_runtime(&mut input, "node2", &[("mem", 8000), ("gpu0", 8000)], true);
    let both_fit = model_app("both-fit", 21, 6000, "auto");
    let one_fits = model_app("one-fits", 22, 12000, "auto");
    put_spec(&mut input, &both_fit);
    put_spec(&mut input, &one_fits);
    round(&mut input).await;
    assert_eq!(placement(&input, &both_fit).unwrap().0, "node2");
    assert_eq!(placement(&input, &both_fit).unwrap().1, PlacementTier::Gpu);
    assert_eq!(placement(&input, &one_fits).unwrap().0, "node2");

    put_model_runtime(&mut input, "node2", &[("mem", 8000), ("gpu0", 8000)], false);
    let cpu_fit = model_app("cpu-fit", 23, 6000, "auto");
    let gpu_only = model_app("gpu-only", 24, 12000, "auto");
    put_spec(&mut input, &cpu_fit);
    put_spec(&mut input, &gpu_only);
    round(&mut input).await;
    assert_eq!(placement(&input, &cpu_fit).unwrap().0, "ood1");
    assert!(entry(&input, &gpu_only).is_none(), "the disabled node is not chosen");
    // Suspended instances on the disabled node: moved where they fit, else left unstartable.
    assert_eq!(placement(&input, &both_fit).unwrap().0, "ood1");
    assert_eq!(placement(&input, &both_fit).unwrap().2, res(&[("mem", 6000)]));
    assert_eq!(placement(&input, &one_fits).unwrap().0, "node2");
    let mut one_fits = one_fits;
    request(&mut input, &mut one_fits, 100);
    round(&mut input).await;
    assert!(!started(&input, &one_fits));
}

/// A model App that fits nowhere (or a Zone with no model runtime) gets no instance and
/// does not hold up the others; it is retried every round and bound once a pool fits.
#[tokio::test]
async fn an_unplaceable_model_app_does_not_hold_up_other_apps() {
    let mut input = zone_input(&[("ood1", "ood", true)]);
    let huge = model_app("huge", 21, 100_000, "auto");
    let notes = docker_app("notes", 11, ServiceState::New);
    put_spec(&mut input, &huge);
    put_spec(&mut input, &notes);
    round(&mut input).await;
    assert!(entry(&input, &notes).is_some(), "no model runtime yet: other Apps go on");
    assert!(entry(&input, &huge).is_none());

    put_model_runtime(&mut input, "ood1", &[("mem", 4000)], true);
    let notes2 = docker_app("notes2", 12, ServiceState::New);
    put_spec(&mut input, &notes2);
    round(&mut input).await;
    assert!(entry(&input, &notes2).is_some(), "an unplaceable model App does not void the round");
    assert!(entry(&input, &huge).is_none());
    round(&mut input).await;
    assert!(entry(&input, &huge).is_none());

    put_model_runtime(&mut input, "ood1", &[("mem", 200_000)], true);
    round(&mut input).await;
    assert_eq!(placement(&input, &huge).unwrap().2, res(&[("mem", 100_000)]));
}

/// The node's copy of the `model` section follows the spec (a new context size rewrites the
/// entry) but a new `requested_at` alone does not.
#[tokio::test]
async fn the_spec_copy_follows_the_spec_but_not_requested_at() {
    let mut input = one_node_zone(&[("mem", 16000), ("gpu0", 8000)]);
    let mut a = model_app("copy", 21, 4000, "auto");
    put_spec(&mut input, &a);
    round(&mut input).await;

    edit_model(&mut input, &mut a, |m| m.requested_at = 500);
    assert!(!round(&mut input).await.contains_key("nodes/ood1/config"));

    edit_model(&mut input, &mut a, |m| m.ctx_size = 8192);
    assert!(round(&mut input).await.contains_key("nodes/ood1/config"));
    let (_, config) = entry(&input, &a).unwrap();
    assert_eq!(config.target_state, ServiceInstanceState::Stopped);
    assert_eq!(config.model.unwrap().spec.unwrap().ctx_size, 8192);
}

/// Before local-models fills the `model` section nothing places or starts the App, not even
/// when someone sets it running; the generic path never starts a model App.
#[tokio::test]
async fn a_model_app_without_its_model_section_is_not_placed() {
    let mut input = one_node_zone(&[("mem", 16000)]);
    let mut a = model_app("unfilled", 21, 4000, "auto");
    a.model = None;
    a.state = ServiceState::Running;
    put_spec(&mut input, &a);
    round(&mut input).await;
    round(&mut input).await;
    assert!(entry(&input, &a).is_none());
}

/// Uninstall goes the generic way: the entry is stopped and kept; the model pass leaves it.
#[tokio::test]
async fn an_uninstalled_model_app_is_stopped_and_left_alone() {
    let mut input = one_node_zone(&[("mem", 16000)]);
    let mut a = model_app("gone", 21, 4000, "auto");
    put_spec(&mut input, &a);
    round(&mut input).await;
    request(&mut input, &mut a, 100);
    round(&mut input).await;
    assert!(started(&input, &a));
    a.state = ServiceState::Deleted;
    put_spec(&mut input, &a);
    round(&mut input).await;
    assert_eq!(target(&input, &a), Some(ServiceInstanceState::Stopped));
    assert!(!round(&mut input).await.contains_key("nodes/ood1/config"));
}
