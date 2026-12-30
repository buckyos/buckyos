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

use crate::system_config_agent::{build_schedule_plan, create_scheduler_by_system_config};

const DOMAIN: &str = "home.example.com";
const SNAPSHOT_KEY: &str = "system/scheduler/snapshot";
const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/testdata/no_model_rounds.golden.json");
const ONE_MODEL_GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/testdata/one_model_rounds.golden.json");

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
    let mut input = HashMap::from([
        ("boot/config".to_string(), zone_config()),
        (
            buckyos_api::ZONE_GATEWAY_SETTINGS_KEY.to_string(),
            serde_json::to_string(&buckyos_api::ZoneGatewaySettings::default()).unwrap(),
        ),
    ]);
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

pub(crate) fn kernel_service(doc: AppDoc, name: &str, port: u16) -> KernelServiceSpec {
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

pub(crate) async fn round(input: &mut HashMap<String, String>) -> BTreeMap<String, Value> {
    let actions = build_schedule_plan(input, false).await.expect("schedule round");
    apply_tx(input, &actions);
    actions
        .keys()
        .map(|key| (key.clone(), normalized(key, input.get(key))))
        .collect()
}

/// The L5-4 Zone: ood1 and node2 (no containers), two kernel services and four Apps.
fn l5_4_zone() -> (HashMap<String, String>, [AppServiceSpec; 4]) {
    let mut input = zone_input(&[("ood1", "ood", true), ("node2", "server", false)]);
    // ood1 half used: services without a container land on node2 whatever the spec order.
    let mut ood1 = device_info("ood1", "ood", true);
    ood1.mem_usage = Some(32 * 1024 * 1024 * 1024);
    input.insert("devices/ood1/info".to_string(), serde_json::to_string(&ood1).unwrap());
    input.insert("services/scheduler/spec".to_string(), serde_json::to_string(&kernel_service(buckyos_api::generate_scheduler_service_doc(), "scheduler", 4100)).unwrap());
    input.insert("services/control-panel/spec".to_string(), serde_json::to_string(&kernel_service(buckyos_api::generate_control_panel_service_doc(), "control-panel", 4020)).unwrap());
    let apps = [
        docker_app("notes", 11, ServiceState::New),
        script_app("pad", 12, ServiceState::New),
        web_app("site", 13),
        docker_app("idle", 14, ServiceState::Stopped),
    ];
    for spec in &apps {
        put_spec(&mut input, spec);
    }
    (input, apps)
}

/// The L5-4 rounds: install, stop, start, a script App on a node without containers, a static
/// web App, kernel services and an uninstall. `after` sees the config after each round.
async fn l5_4_rounds(
    input: &mut HashMap<String, String>,
    [notes, pad, _, idle]: &[AppServiceSpec; 4],
    mut after: impl FnMut(&HashMap<String, String>),
) -> Vec<Value> {
    let mut rounds = Vec::new();
    let steps: [(&str, Option<(&AppServiceSpec, ServiceState)>); 10] = [
        ("install", None),
        ("settle", None),
        ("steady", None),
        ("stop notes", Some((notes, ServiceState::Stopped))),
        ("stop notes settle", None),
        ("start notes", Some((notes, ServiceState::Running))),
        ("start notes settle", None),
        ("start idle", Some((idle, ServiceState::Running))),
        ("uninstall pad", Some((pad, ServiceState::Deleted))),
        ("uninstall pad settle", None),
    ];
    for (label, change) in steps {
        if let Some((spec, state)) = change {
            set_spec_state(input, spec, state);
        }
        rounds.push(json!({"label": label, "written": round(input).await}));
        after(input);
    }
    rounds
}

/// Every round's writes equal the golden; `UPDATE_SCHEDULER_GOLDEN=1` rewrites it.
fn check_golden(path: &str, rounds: Vec<Value>) {
    let actual = Value::Array(rounds);
    if std::env::var("UPDATE_SCHEDULER_GOLDEN").is_ok() {
        std::fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_string_pretty(&actual).unwrap()).unwrap();
        return;
    }
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("golden file")).unwrap();
    let (Value::Array(expected), Value::Array(actual)) = (&golden, &actual) else { unreachable!() };
    assert_eq!(expected.len(), actual.len());
    for (expected, actual) in expected.iter().zip(actual) {
        assert_eq!(expected, actual, "round `{}` differs", expected["label"]);
    }
}

#[tokio::test]
async fn a_static_web_app_reaches_the_gateway_in_the_round_that_installs_it() {
    let mut input = zone_input(&[("ood1", "ood", true)]);
    round(&mut input).await;
    let mut app = web_app("site", 11);
    let server = "web.site.alice.bns.did";
    for generation in [1, 2] {
        app.deployment.spec_generation = generation;
        put_spec(&mut input, &app);
        round(&mut input).await;
        let doc = |key: &str| serde_json::from_str::<Value>(&input[&format!("nodes/ood1/{key}")]).unwrap();
        let entry = &doc("gateway_info")["app_info"]["site"];
        assert_eq!(entry["dir_pkg_id"], server);
        assert_eq!(entry["deployment"]["spec_generation"], generation);
        assert_eq!(doc("gateway_config")["servers"][server]["type"], "dir");
        assert!(round(&mut input).await.is_empty());
    }
    set_spec_state(&mut input, &app, ServiceState::Deleted);
    round(&mut input).await;
    assert_eq!(input["nodes/ood1/gateway_config"], "{}");
}

/// L5-4: a Zone without model Apps goes through the L5-4 rounds; every round's writes equal
/// the golden captured from the scheduler before the model pass.
#[tokio::test]
async fn without_model_apps_every_round_writes_what_it_wrote_before() {
    let (mut input, apps) = l5_4_zone();
    let rounds = l5_4_rounds(&mut input, &apps, |_| {}).await;
    check_golden(GOLDEN, rounds);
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
        need_host_mb: 0,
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
    place_local_models(&mut input, "ood1");
    put_model_runtime(&mut input, "ood1", pools, true);
    input
}

fn local_models_spec() -> KernelServiceSpec {
    let doc = AppDoc::builder(AppType::Service, buckyos_api::LOCAL_MODELS_UNIQUE_ID, "0.7.0", "did:bns:buckyos", &DID::new("bns", "buckyos"))
        .selector_type(buckyos_api::SelectorType::Single)
        .build()
        .unwrap();
    kernel_service(doc, buckyos_api::LOCAL_MODELS_UNIQUE_ID, buckyos_api::LOCAL_MODELS_SERVICE_PORT)
}

/// `local-models` placed on `node_id` in an earlier round: its spec, deployed, and its node config
/// entry.
fn place_local_models(input: &mut HashMap<String, String>, node_id: &str) {
    let mut spec = local_models_spec();
    spec.state = ServiceState::Running;
    input.insert("services/local-models/spec".to_string(), serde_json::to_string(&spec).unwrap());
    let key = format!("nodes/{node_id}/config");
    let mut config: Value = serde_json::from_str(&input[&key]).unwrap();
    config["kernel"][buckyos_api::LOCAL_MODELS_UNIQUE_ID] =
        serde_json::to_value(buckyos_api::KernelServiceInstanceConfig::new(spec, node_id.to_string())).unwrap();
    input.insert(key, config.to_string());
}

/// The nodes whose config places the kernel service `id`.
fn kernel_nodes(input: &HashMap<String, String>, id: &str) -> Vec<String> {
    let mut nodes: Vec<String> = input
        .iter()
        .filter(|(key, _)| key.starts_with("nodes/") && key.ends_with("/config"))
        .filter(|(_, raw)| serde_json::from_str::<NodeConfig>(raw).unwrap().kernel.contains_key(id))
        .map(|(key, _)| key.split('/').nth(1).unwrap().to_string())
        .collect();
    nodes.sort();
    nodes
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

/// A running instance whose `need_mb` grew holds the larger of its allocation and its need, the
/// growth on its last pool (the GPU for `gpu`, memory for `partial`): another model is not
/// started on the strength of the old number.
#[tokio::test]
async fn a_running_instance_that_grew_is_booked_at_its_need() {
    let mut input = one_node_zone(&[("mem", 2000), ("gpu0", 10000)]);
    let mut a = model_app("grows", 21, 4000, "auto");
    let mut b = model_app("waits", 22, 4000, "auto");
    put_spec(&mut input, &a);
    put_spec(&mut input, &b);
    round(&mut input).await;
    request(&mut input, &mut a, 100);
    round(&mut input).await;
    edit_model(&mut input, &mut a, |m| m.need_mb = 7000);
    round(&mut input).await;
    assert_eq!(placement(&input, &a).unwrap().2, res(&[("gpu0", 4000)]), "a running instance keeps its allocation");
    request(&mut input, &mut b, 200);
    round(&mut input).await;
    assert!(started(&input, &a));
    assert!(!started(&input, &b), "A holds 7000 of 10000");
    release(&mut input, &mut a);
    round(&mut input).await;
    assert!(started(&input, &b));

    let mut input = one_node_zone(&[("mem", 6000), ("gpu0", 8000)]);
    let mut a = model_app("partial-grows", 21, 10000, "auto");
    let mut b = model_app("cpu-waits", 22, 3000, "mem");
    put_spec(&mut input, &a);
    put_spec(&mut input, &b);
    round(&mut input).await;
    assert_eq!(placement(&input, &a).unwrap().2, res(&[("gpu0", 8000), ("mem", 2000)]));
    request(&mut input, &mut a, 100);
    round(&mut input).await;
    edit_model(&mut input, &mut a, |m| m.need_mb = 12000);
    request(&mut input, &mut b, 200);
    round(&mut input).await;
    assert!(started(&input, &a));
    assert!(!started(&input, &b), "A holds 4000 of 6000 in memory");
}

/// `need_mb` is the reading: resident memory plus GPU memory; of a `gpu` run local-models also
/// writes the resident part as `need_host_mb`. A GPU model read at 800 MiB resident and 11100 MiB
/// on a 11776 MiB GPU stays on the GPU, booked 11100 there and 800 in memory: a 500 MiB model fits
/// beside it on the GPU, and its 800 MiB count against a CPU model. Booking the sum on the GPU
/// rebound it `partial` with the whole GPU.
#[tokio::test]
async fn a_gpu_model_read_a_little_over_the_gpu_stays_on_the_gpu() {
    let mut input = one_node_zone(&[("mem", 16000), ("gpu0", 11776)]);
    let mut a = model_app("big", 21, 9000, "auto");
    let mut b = model_app("small", 22, 500, "auto");
    let mut c = model_app("cpu", 23, 15500, "mem");
    put_spec(&mut input, &a);
    put_spec(&mut input, &b);
    put_spec(&mut input, &c);
    round(&mut input).await;
    assert_eq!(placement(&input, &a).unwrap().1, PlacementTier::Gpu);
    edit_model(&mut input, &mut a, |m| {
        m.need_mb = 800 + 11100;
        m.need_host_mb = 800;
    });
    round(&mut input).await;
    let (_, tier, reservations) = placement(&input, &a).unwrap();
    assert_eq!((tier, reservations), (PlacementTier::Gpu, res(&[("gpu0", 11100), ("mem", 800)])));
    request(&mut input, &mut a, 100);
    request(&mut input, &mut b, 200);
    request(&mut input, &mut c, 300);
    round(&mut input).await;
    assert!(started(&input, &a) && started(&input, &b));
    assert!(!started(&input, &c), "A holds 800 of 16000 in memory");
}

/// K2: a kernel service's node config entry is its instance before it reports. Of two OODs it
/// goes on the idler; then the other frees up and an App is installed before the first report: it
/// is not placed again. Its node no longer Ready does not move it either. A report counts only
/// where the service is placed.
#[tokio::test]
async fn a_kernel_service_is_placed_once_before_it_reports() {
    let mut input = zone_input(&[("ood1", "ood", true), ("node2", "ood", true)]);
    let load = |input: &mut HashMap<String, String>, node: &str, used_gib: u64, state: &str| {
        let mut info = device_info(node, "ood", true);
        info.mem_usage = Some(used_gib * 1024 * 1024 * 1024);
        info.state = Some(state.to_string());
        input.insert(format!("devices/{node}/info"), serde_json::to_string(&info).unwrap());
    };
    load(&mut input, "ood1", 32, "Ready");
    input.insert("services/local-models/spec".to_string(), serde_json::to_string(&local_models_spec()).unwrap());
    round(&mut input).await;
    assert_eq!(kernel_nodes(&input, buckyos_api::LOCAL_MODELS_UNIQUE_ID), ["node2"]);

    load(&mut input, "ood1", 0, "Ready");
    load(&mut input, "node2", 40, "Ready");
    put_spec(&mut input, &docker_app("notes", 11, ServiceState::New));
    round(&mut input).await;
    assert_eq!(kernel_nodes(&input, buckyos_api::LOCAL_MODELS_UNIQUE_ID), ["node2"]);

    load(&mut input, "node2", 40, "Unavailable");
    put_spec(&mut input, &docker_app("pad", 12, ServiceState::New));
    round(&mut input).await;
    assert_eq!(kernel_nodes(&input, buckyos_api::LOCAL_MODELS_UNIQUE_ID), ["node2"]);

    report_kernel_instances(&mut input);
    let report = input["services/local-models/instances/node2"].clone();
    input.insert("services/local-models/instances/ood1".to_string(), report);
    let (scheduler, _) = create_scheduler_by_system_config(&input).unwrap();
    let instances: Vec<_> = scheduler
        .replica_instances
        .values()
        .filter(|i| i.spec_id == buckyos_api::LOCAL_MODELS_UNIQUE_ID)
        .map(|i| (i.node_id.as_str(), i.last_update_time > 0))
        .collect();
    assert_eq!(instances, [("node2", true)]);
}

/// K2: model Apps go only on the node `local-models` runs on. The GPU is on the other node: a
/// model is placed on local-models' node, one that fits only beside the GPU is not bound; and a
/// node whose admin turned local models off takes none.
#[tokio::test]
async fn model_apps_go_only_on_the_local_models_node() {
    let mut input = zone_input(&[("ood1", "ood", true), ("node2", "server", true)]);
    place_local_models(&mut input, "ood1");
    put_model_runtime(&mut input, "ood1", &[("mem", 8000)], true);
    put_model_runtime(&mut input, "node2", &[("mem", 8000), ("gpu0", 8000)], true);
    let fits = model_app("fits", 21, 6000, "auto");
    let too_big = model_app("too-big", 22, 12000, "auto");
    put_spec(&mut input, &fits);
    put_spec(&mut input, &too_big);
    round(&mut input).await;
    round(&mut input).await;
    assert_eq!(placement(&input, &fits).unwrap(), ("ood1".to_string(), PlacementTier::Cpu, res(&[("mem", 6000)])));
    assert!(entry(&input, &too_big).is_none(), "node2 has room, but local-models is not there");

    put_model_runtime(&mut input, "ood1", &[("mem", 8000)], false);
    let later = model_app("later", 23, 1000, "auto");
    put_spec(&mut input, &later);
    round(&mut input).await;
    assert!(entry(&input, &later).is_none(), "local models are off on ood1");
}

/// A Zone that got `local-models` on two nodes (before entries counted as instances) is
/// pre-release data: the model pass leaves model Apps as they are.
#[tokio::test]
async fn with_local_models_on_two_nodes_model_apps_stay_put() {
    let mut input = zone_input(&[("ood1", "ood", true), ("node2", "server", true)]);
    place_local_models(&mut input, "ood1");
    put_model_runtime(&mut input, "ood1", &[("mem", 8000)], true);
    put_model_runtime(&mut input, "node2", &[("mem", 8000), ("gpu0", 8000)], true);
    let mut a = model_app("moves", 21, 6000, "auto");
    put_spec(&mut input, &a);
    round(&mut input).await;
    request(&mut input, &mut a, 100);
    round(&mut input).await;
    assert_eq!(placement(&input, &a).unwrap().0, "ood1");
    assert!(started(&input, &a));

    place_local_models(&mut input, "node2");
    round(&mut input).await;
    assert_eq!(kernel_nodes(&input, buckyos_api::LOCAL_MODELS_UNIQUE_ID), ["node2", "ood1"]);
    assert_eq!(placement(&input, &a).unwrap(), ("ood1".to_string(), PlacementTier::Cpu, res(&[("mem", 6000)])));
    assert!(started(&input, &a));
}

/// The local-models node takes model Apps when `model_node_usable` says so: local models on
/// there and the device Ready. While its device is not Ready nothing is bound or started there.
#[tokio::test]
async fn a_node_whose_device_is_not_ready_takes_no_model_app() {
    let mut input = one_node_zone(&[("mem", 8000)]);
    let mut a = model_app("waits", 21, 6000, "auto");
    put_spec(&mut input, &a);
    round(&mut input).await;
    assert_eq!(placement(&input, &a).unwrap().0, "ood1");

    let mut ood1 = device_info("ood1", "ood", true);
    ood1.state = Some("Unavailable".to_string());
    input.insert("devices/ood1/info".to_string(), serde_json::to_string(&ood1).unwrap());
    let b = model_app("new", 22, 1000, "auto");
    put_spec(&mut input, &b);
    request(&mut input, &mut a, 100);
    round(&mut input).await;
    assert!(entry(&input, &b).is_none());
    assert!(!started(&input, &a));
}

/// A model App that fits nowhere (or a Zone with no model runtime) gets no instance and
/// does not hold up the others; it is retried every round and bound once a pool fits.
#[tokio::test]
async fn an_unplaceable_model_app_does_not_hold_up_other_apps() {
    let mut input = zone_input(&[("ood1", "ood", true)]);
    place_local_models(&mut input, "ood1");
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

/// The config as the generic Apps and kernel services see it: without the model App's keys,
/// its node config entry and policy lines, the model runtime keys and the scheduler snapshot.
fn generic_view(input: &HashMap<String, String>, model: &AppServiceSpec) -> BTreeMap<String, Value> {
    let app_id = model.app_id().to_string();
    input
        .iter()
        .filter(|(key, _)| !key.contains(&app_id) && !key.contains("/model_runtime/") && key.as_str() != SNAPSHOT_KEY)
        .map(|(key, raw)| {
            let mut value = normalized(key, Some(raw));
            if let Some(apps) = value.get_mut("apps").and_then(Value::as_object_mut) {
                apps.remove(&model.app_instance_id.to_string());
            }
            if let Value::Array(lines) = &mut value {
                lines.retain(|line| !line.as_str().is_some_and(|line| line.contains(&app_id)));
            }
            (key.clone(), value)
        })
        .collect()
}

/// What node_daemon reports for the kernel services the scheduler placed.
fn report_kernel_instances(input: &mut HashMap<String, String>) {
    for node in ["ood1", "node2"] {
        let config: NodeConfig = serde_json::from_str(&input[&format!("nodes/{node}/config")]).unwrap();
        for (service, kernel) in &config.kernel {
            let report = json!({
                "node_id": node, "node_did": format!("did:web:{node}.{DOMAIN}"), "state": ServiceInstanceState::Started,
                "service_ports": {"www": kernel.service_sepc.spec_config.service_config["www"].inner_port},
                "last_update_time": buckyos_kit::buckyos_get_unix_timestamp(), "start_time": 1, "pid": 1,
                "instance_epoch": "test", "node_session_id": "test", "observed_at": 1, "expires_at": u64::MAX,
                "health": buckyos_api::DeploymentHealth::Healthy,
            });
            input.insert(format!("services/{service}/instances/{node}"), report.to_string());
        }
    }
}

fn set_kernel_enabled(input: &mut HashMap<String, String>, id: &str, enable: bool) {
    let key = format!("services/{id}/spec");
    let mut spec: KernelServiceSpec = serde_json::from_str(&input[&key]).unwrap();
    spec.enable = enable;
    input.insert(key, serde_json::to_string(&spec).unwrap());
}

#[tokio::test]
async fn disabled_services_lose_routes_and_stop_in_place_despite_live_reports() {
    use buckyos_api as api;
    let mut input = zone_input(&[("ood1", "ood", true), ("node2", "server", true)]);
    let protected = [
        "scheduler",
        "verify-hub",
        "task-manager",
        "kmsg",
        "workflow",
        "nfs-server",
        "control-panel",
    ];
    input.insert(
        "services/local-models/spec".into(),
        serde_json::to_string(&local_models_spec()).unwrap(),
    );
    for (id, doc, port) in [
        ("scheduler", api::generate_scheduler_service_doc(), 3400),
        ("verify-hub", api::generate_verify_hub_service_doc(), 3300),
        (
            "control-panel",
            api::generate_control_panel_service_doc(),
            api::CONTROL_PANEL_SERVICE_PORT,
        ),
        (
            "aicc",
            api::generate_aicc_service_doc(),
            api::AICC_SERVICE_SERVICE_PORT,
        ),
        (
            "task-manager",
            api::generate_task_manager_service_doc(),
            api::TASK_MANAGER_SERVICE_PORT,
        ),
        (
            "nfs-server",
            api::generate_nfs_server_doc(),
            api::NFS_SERVER_SERVICE_PORT,
        ),
        (
            "msg-center",
            api::generate_msg_center_service_doc(),
            api::MSG_CENTER_SERVICE_PORT,
        ),
        (
            "aiworkspace",
            api::generate_aiworkspace_doc(),
            api::AIWORKSPACE_SERVICE_PORT,
        ),
        (
            "homestation",
            api::generate_homestation_doc(),
            api::HOMESTATION_SERVICE_PORT,
        ),
        (
            "workflow",
            api::generate_workflow_service_doc(),
            api::WORKFLOW_SERVICE_PORT,
        ),
        (
            "repo-service",
            api::generate_repo_service_doc(),
            api::REPO_SERVICE_SERVICE_PORT,
        ),
        (
            "kmsg",
            api::msg_queue::generate_kmsg_service_doc(),
            api::msg_queue::KMSG_SERVICE_MAIN_PORT,
        ),
    ] {
        let mut spec = kernel_service(doc, id, port);
        spec.enable = !protected.contains(&id);
        if id == "msg-center" {
            spec.expected_instance_count = 2;
        }
        input.insert(
            format!("services/{id}/spec"),
            serde_json::to_string(&spec).unwrap(),
        );
    }
    let initial = round(&mut input).await;
    report_kernel_instances(&mut input);
    let services = [
        "msg-center",
        "aiworkspace",
        "homestation",
        "repo-service",
        "local-models",
    ];
    let check = |input: &HashMap<String, String>, enabled: bool| {
        let read = |key: &str| serde_json::from_str::<Value>(&input[key]).unwrap();
        for id in protected {
            assert_eq!(read(&format!("services/{id}/spec"))["enable"], false);
            let nodes = kernel_nodes(input, id);
            assert_eq!(nodes.len(), 1);
            let instance = &read(&format!("nodes/{}/config", nodes[0]))["kernel"][id];
            assert_eq!(instance["service_sepc"]["enable"], true);
            assert_eq!(instance["target_state"], "started");
            assert!(input["system/rbac/policy"].contains(&format!("g, system:{id}, kernel")));
        }
        for id in services {
            let placements = kernel_nodes(input, id);
            assert_eq!(placements.len(), if id == "msg-center" { 2 } else { 1 });
            for node in &placements {
                let key = format!("nodes/{node}/config");
                let instance = &read(&key)["kernel"][id];
                assert_eq!(instance["service_sepc"]["enable"], enabled);
                assert_eq!(
                    instance["target_state"],
                    if enabled { "started" } else { "stopped" }
                );
                assert_eq!(instance["node_id"], initial[&key]["kernel"][id]["node_id"]);
            }
            let info = read(&format!("services/{id}/info"));
            assert_eq!(
                info["node_list"].as_object().unwrap().len(),
                if enabled { placements.len() } else { 0 }
            );
            let group = format!("g, system:{id}, kernel");
            assert_eq!(
                input["system/rbac/policy"]
                    .lines()
                    .any(|line| line == group),
                enabled
            );
        }
        for node in ["ood1", "node2"] {
            let gateway = read(&format!("nodes/{node}/gateway_info"));
            for id in protected.into_iter().chain(["aicc"]) {
                assert!(gateway["service_info"][id].is_object(), "{id}");
            }
            for host in ["sys", "share", "s3"] {
                assert!(gateway["app_info"][host].is_object(), "{host}");
            }
            for id in services {
                assert_eq!(gateway["service_info"][id].is_object(), enabled, "{id}");
            }
            for host in ["messagehub", "aiws", "homestation"] {
                assert_eq!(gateway["app_info"][host].is_object(), enabled, "{host}");
            }
        }
    };
    check(&input, true);
    for id in services {
        set_kernel_enabled(&mut input, id, false);
    }
    round(&mut input).await;
    check(&input, false);
    input.remove(SNAPSHOT_KEY);
    report_kernel_instances(&mut input);
    round(&mut input).await;
    check(&input, false);
    assert!(round(&mut input).await.is_empty());
    let key = "nodes/ood1/config";
    let mut stale: Value = serde_json::from_str(&input[key]).unwrap();
    stale["kernel"]["msg-center"]["target_state"] = json!("started");
    stale["kernel"]["msg-center"]["service_sepc"]["enable"] = json!(true);
    input.insert(key.into(), stale.to_string());
    round(&mut input).await;
    check(&input, false);
    for id in services {
        set_kernel_enabled(&mut input, id, true);
    }
    round(&mut input).await;
    report_kernel_instances(&mut input);
    round(&mut input).await;
    check(&input, true);

    set_kernel_enabled(&mut input, "aicc", false);
    let stopped = round(&mut input).await;
    assert_eq!(stopped["services/aicc/info"]["node_list"], json!({}));
    let node = &kernel_nodes(&input, "aicc")[0];
    assert_eq!(
        stopped[&format!("nodes/{node}/config")]["kernel"]["aicc"]["target_state"],
        "stopped"
    );
}

#[tokio::test]
async fn protected_services_recover_old_disabled_instances_but_respect_stopped_specs() {
    let mut input = zone_input(&[("ood1", "ood", true)]);
    let mut spec = kernel_service(
        buckyos_api::generate_workflow_service_doc(),
        "workflow",
        buckyos_api::WORKFLOW_SERVICE_PORT,
    );
    spec.enable = false;
    spec.state = ServiceState::Running;
    let key = "services/workflow/spec";
    input.insert(key.into(), serde_json::to_string(&spec).unwrap());
    let node_key = "nodes/ood1/config";
    let mut node: NodeConfig = serde_json::from_str(&input[node_key]).unwrap();
    node.kernel.insert(
        "workflow".into(),
        buckyos_api::KernelServiceInstanceConfig {
            target_state: ServiceInstanceState::Stopped,
            node_id: "ood1".into(),
            service_sepc: spec.clone(),
        },
    );
    input.insert(node_key.into(), serde_json::to_string(&node).unwrap());
    round(&mut input).await;
    let node: NodeConfig = serde_json::from_str(&input[node_key]).unwrap();
    assert!(node.kernel["workflow"].service_sepc.enable);
    assert_eq!(
        node.kernel["workflow"].target_state,
        ServiceInstanceState::Started
    );
    assert!(!round(&mut input).await.contains_key(node_key));

    spec.state = ServiceState::Stopped;
    input.insert(key.into(), serde_json::to_string(&spec).unwrap());
    round(&mut input).await;
    let node: NodeConfig = serde_json::from_str(&input[node_key]).unwrap();
    assert_eq!(
        node.kernel["workflow"].target_state,
        ServiceInstanceState::Stopped
    );
    assert!(!round(&mut input).await.contains_key(node_key));
}

#[tokio::test]
async fn a_disabled_service_waits_for_enable_and_respects_other_stop_requests() {
    let mut input = zone_input(&[("ood1", "ood", true)]);
    let mut spec = local_models_spec();
    spec.enable = false;
    let key = "services/local-models/spec";
    input.insert(key.into(), serde_json::to_string(&spec).unwrap());
    round(&mut input).await;
    assert!(kernel_nodes(&input, "local-models").is_empty());
    set_kernel_enabled(&mut input, "local-models", true);
    round(&mut input).await;
    assert_eq!(kernel_nodes(&input, "local-models"), ["ood1"]);

    spec.state = ServiceState::Stopped;
    input.insert(key.into(), serde_json::to_string(&spec).unwrap());
    round(&mut input).await;
    set_kernel_enabled(&mut input, "local-models", true);
    round(&mut input).await;
    let node: NodeConfig = serde_json::from_str(&input["nodes/ood1/config"]).unwrap();
    assert_eq!(
        node.kernel["local-models"].target_state,
        ServiceInstanceState::Stopped
    );
}

#[tokio::test]
async fn disabling_local_models_suspends_engines_and_blocks_new_placements() {
    let mut input = one_node_zone(&[("mem", 16000)]);
    let mut model = model_app("qa", 21, 4000, "auto");
    request(&mut input, &mut model, 100);
    round(&mut input).await;
    assert!(started(&input, &model));
    let later = model_app("later", 22, 4000, "auto");
    put_spec(&mut input, &later);
    set_kernel_enabled(&mut input, "local-models", false);
    round(&mut input).await;
    assert_eq!(target(&input, &model), Some(ServiceInstanceState::Stopped));
    assert!(entry(&input, &later).is_none());
    set_kernel_enabled(&mut input, "local-models", true);
    round(&mut input).await;
    assert!(started(&input, &model));
    assert_eq!(target(&input, &later), Some(ServiceInstanceState::Stopped));
}

#[tokio::test]
async fn heartbeat_expiry_and_recovery_update_all_gateways_without_placement_changes() {
    let mut input = zone_input(&[("ood1", "ood", true), ("node2", "server", true)]);
    for (service, doc, port) in [
        ("control-panel", buckyos_api::generate_control_panel_service_doc(), 4020),
        ("verify-hub", buckyos_api::generate_verify_hub_service_doc(), 3300),
        ("msg-center", buckyos_api::generate_msg_center_service_doc(), 4050),
    ] {
        let spec = kernel_service(doc, service, port);
        input.insert(format!("services/{service}/spec"), serde_json::to_string(&spec).unwrap());
    }
    let initial = round(&mut input).await;
    report_kernel_instances(&mut input);
    let services = ["verify-hub", "msg-center"];
    let gateways = ["nodes/ood1/gateway_info", "nodes/node2/gateway_info"];
    let report_at = |input: &mut HashMap<String, String>, time: u64| {
        let mut snapshot: Value = serde_json::from_str(&input[SNAPSHOT_KEY]).unwrap();
        for service in services {
            let nodes = kernel_nodes(input, service);
            assert_eq!(nodes.len(), 1);
            let key = format!("services/{service}/instances/{}", nodes[0]);
            let mut report: Value = serde_json::from_str(&input[&key]).unwrap();
            report["last_update_time"] = json!(time);
            input.insert(key, report.to_string());
            snapshot["service_info_refresh_times"][service] = json!(1);
        }
        input.insert(SNAPSHOT_KEY.into(), snapshot.to_string());
    };

    let now = buckyos_kit::buckyos_get_unix_timestamp();
    report_at(&mut input, now - 100);
    let expired = round(&mut input).await;
    report_at(&mut input, now - 5);
    let recovered = round(&mut input).await;
    for writes in [&expired, &recovered] {
        assert!(!writes
            .keys()
            .any(|key| key.ends_with("/config") || key.ends_with("/gateway_config")));
    }
    for service in services {
        let key = format!("services/{service}/info");
        assert_eq!(expired[&key]["node_list"], json!({}));
        assert_eq!(recovered[&key], initial[&key]);
        for gateway in gateways {
            assert!(initial[gateway]["service_info"][service].is_object());
            assert!(expired[gateway]["service_info"].get(service).is_none());
        }
    }
    for gateway in gateways {
        assert_eq!(recovered[gateway], initial[gateway]);
        assert!(expired[gateway]["app_info"].get("messagehub").is_none());
        assert_eq!(recovered[gateway]["app_info"]["messagehub"]["service_id"], "msg-center");
    }

    report_at(&mut input, now);
    let refreshed = round(&mut input).await;
    assert!(refreshed.contains_key("services/verify-hub/info"));
    assert!(!refreshed.keys().any(|key| key.starts_with("nodes/")));

    input.insert(gateways[0].into(), expired[gateways[0]].to_string());
    let repaired = round(&mut input).await;
    assert_eq!(repaired[gateways[0]], initial[gateways[0]]);
    assert!(!repaired.contains_key(gateways[1]));
    assert!(!repaired.contains_key("services/verify-hub/info"));
}

/// §5 of notepads/local-model-review-fix-todo.md: the L5-4 rounds in a Zone with local-models on
/// ood1 and one model App (bound there, stopped) leave every generic App, kernel service, gateway
/// config and policy as they are without it. Then local-models asks, the reading grows, it releases and moves
/// `requested_at` (rounds as in a running Zone, the kernel services reporting): no generic
/// reconcile writes anything, the policy is not rewritten, and the model's node config and that
/// node's gateway config are written at most once per round that changes the model's entry,
/// on its node only. Every round's writes equal the golden.
#[tokio::test]
async fn one_model_app_leaves_generic_rounds_alone_and_its_requests_write_little() {
    let (mut input, apps) = l5_4_zone();
    place_local_models(&mut input, "ood1");
    let qa = model_app("qa", 21, 4000, "auto");
    let mut plain = input.clone();
    let mut plain_views = Vec::new();
    l5_4_rounds(&mut plain, &apps, |input| plain_views.push(generic_view(input, &qa))).await;

    put_model_runtime(&mut input, "ood1", &[("mem", 16000), ("gpu0", 8000)], true);
    put_spec(&mut input, &qa);
    let mut views = Vec::new();
    let mut rounds = l5_4_rounds(&mut input, &apps, |input| views.push(generic_view(input, &qa))).await;
    for (plain, with_model) in plain_views.iter().zip(&views) {
        assert_eq!(plain, with_model);
    }
    assert_eq!(placement(&input, &qa).unwrap().0, "ood1");

    report_kernel_instances(&mut input);
    rounds.push(json!({"label": "kernel services report", "written": round(&mut input).await}));
    let generic = generic_view(&input, &qa);
    let mut qa = qa;
    let mut entry_changes = 0;
    for cycle in 0..2u64 {
        for step in ["request", "settle", "grow", "release", "settle", "requested_at"] {
            match step {
                "request" => request(&mut input, &mut qa, 1000 + cycle),
                "grow" => edit_model(&mut input, &mut qa, |m| m.need_mb = 4500 + cycle),
                "release" => release(&mut input, &mut qa),
                "requested_at" => edit_model(&mut input, &mut qa, |m| m.requested_at = 2000 + cycle),
                _ => {}
            }
            let entry_before = entry(&input, &qa);
            let written = round(&mut input).await;
            let entry_changed = entry(&input, &qa) != entry_before;
            entry_changes += usize::from(entry_changed);
            for key in written.keys() {
                assert!(
                    [SNAPSHOT_KEY, "nodes/ood1/config", "nodes/ood1/gateway_config", "nodes/ood1/gateway_info"].contains(&key.as_str()),
                    "{step}: {key} written"
                );
            }
            let node_writes = written.keys().filter(|key| key.starts_with("nodes/")).count();
            assert_eq!(node_writes, if entry_changed { 3 } else { 0 }, "{step}");
            assert_eq!(generic_view(&input, &qa), generic, "{step}");
            rounds.push(json!({"label": format!("{step} {cycle}"), "written": written}));
        }
    }
    assert_eq!(entry_changes, 6, "request, grow and release write the entry");
    check_golden(ONE_MODEL_GOLDEN, rounds);
}
