use super::*;
use buckyos_api::generate_klog_service_doc;
use name_lib::{DeviceDocument, DeviceNodeType, OODDescriptionString, DID};

const DOMAIN: &str = "home.example.com";
const TEST_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

fn zone_document(oods: &[&str]) -> ZoneDocument {
    let owner_key =
        serde_json::from_value(json!({"kty": "OKP", "crv": "Ed25519", "x": TEST_KEY})).unwrap();
    let mut zone = ZoneDocument::new(DID::new("web", DOMAIN), DID::new("bns", "alice"), owner_key);
    zone.hostname = DOMAIN.to_string();
    zone.oods = oods
        .iter()
        .map(|name| OODDescriptionString::new(name.to_string(), DeviceNodeType::OOD, None, None))
        .collect();
    zone
}

fn device_info(name: &str, device_type: &str, rtcp_port: Option<u32>) -> DeviceInfo {
    let mut device = DeviceDocument::new(name, TEST_KEY.to_string());
    device.id = DID::new("web", &format!("{name}.{DOMAIN}"));
    device.device_type = device_type.to_string();
    device.rtcp_port = rtcp_port;
    DeviceInfo::from_device_doc(&device)
}

fn input_config(oods: &[&str], devices: &[DeviceInfo]) -> HashMap<String, String> {
    let zone = serde_json::to_string(&zone_document(oods)).unwrap();
    let mut input = HashMap::from([
        (
            "boot/config".to_string(),
            serde_json::to_string(&ZoneConfig::new(zone)).unwrap(),
        ),
        (
            buckyos_api::ZONE_GATEWAY_SETTINGS_KEY.to_string(),
            serde_json::to_string(&buckyos_api::ZoneGatewaySettings::default()).unwrap(),
        ),
    ]);
    for device in devices {
        input.insert(
            format!("devices/{}/info", device.device_doc.name),
            serde_json::to_string(device).unwrap(),
        );
    }
    input
}

fn klog_kernel_spec() -> KernelServiceSpec {
    KernelServiceSpec {
        service_doc: generate_klog_service_doc(),
        enable: true,
        app_index: 0,
        expected_instance_count: 1,
        state: ServiceState::default(),
        spec_config: Default::default(),
    }
}

fn klog_replica(node_id: &str, ports: &[(&str, u16)]) -> ReplicaInstance {
    ReplicaInstance {
        spec_id: KLOG_SERVICE_UNIQUE_ID.to_string(),
        node_id: node_id.to_string(),
        res_limits: HashMap::new(),
        replica_key: ReplicaKey {
            service: ReplicaServiceIdentity::System {
                service_id: buckyos_api::SystemServiceId::parse(KLOG_SERVICE_UNIQUE_ID).unwrap(),
            },
            node_id: node_id.to_string(),
        },
        last_update_time: buckyos_get_unix_timestamp(),
        state: InstanceState::Running,
        service_ports: ports
            .iter()
            .map(|(name, port)| (name.to_string(), *port))
            .collect(),
        model: None,
    }
}

fn klog_cluster(instances: Vec<ReplicaInstance>) -> ServiceInfo {
    ServiceInfo::RandomCluster(
        instances
            .into_iter()
            .map(|instance| (instance.replica_key.clone(), (100, instance)))
            .collect(),
    )
}

fn gateway_info(
    node_id: &str,
    scheduler_ctx: &NodeScheduler,
    devices: &[DeviceInfo],
    input: &HashMap<String, String>,
) -> Value {
    let device_list = devices
        .iter()
        .map(|device| (device.device_doc.name.clone(), device.clone()))
        .collect();
    let actions = update_node_gateway_infos(
        &HashSet::from([node_id.to_string()]),
        scheduler_ctx,
        &device_list,
        input,
    )
    .unwrap();
    match &actions[&format!("nodes/{node_id}/gateway_info")] {
        KVAction::Update(value) => serde_json::from_str(value).unwrap(),
        other => panic!("unexpected kv action: {other:?}"),
    }
}

#[test]
fn klog_is_placed_on_every_ood_and_only_there() {
    let devices = [
        device_info("ood1", "ood", None),
        device_info("ood2", "ood", None),
        device_info("ood3", "ood", None),
        device_info("node1", "server", None),
    ];
    let mut input = input_config(&["ood1", "ood2", "ood3"], &devices);
    input.insert(
        "services/klog-service/spec".to_string(),
        serde_json::to_string(&klog_kernel_spec()).unwrap(),
    );

    let (mut scheduler_ctx, _) = create_scheduler_by_system_config(&input).unwrap();
    let klog_spec = &scheduler_ctx.specs[KLOG_SERVICE_UNIQUE_ID];
    assert_eq!(klog_spec.best_instance_count, 3);
    assert_eq!(klog_spec.node_affinity.as_deref(), Some(KLOG_OOD_VOTER_AFFINITY_LABEL));
    for (node_id, node) in scheduler_ctx.nodes.iter() {
        assert!(node.labels.contains(&node_label(node_id)));
        assert_eq!(
            node.labels.contains(&KLOG_OOD_VOTER_AFFINITY_LABEL.to_string()),
            node_id != "node1",
            "{node_id}"
        );
    }

    scheduler_ctx.schedule(None).unwrap();
    let mut placed: Vec<&str> = scheduler_ctx
        .replica_instances
        .values()
        .filter(|instance| instance.spec_id == KLOG_SERVICE_UNIQUE_ID)
        .map(|instance| instance.node_id.as_str())
        .collect();
    placed.sort();
    assert_eq!(placed, ["ood1", "ood2", "ood3"]);
}

#[test]
fn gateway_info_carries_the_klog_cluster_route() {
    let devices = [
        device_info("ood1", "ood", None),
        device_info("ood2", "ood", Some(2981)),
    ];
    let mut input = input_config(&["ood1", "ood2"], &devices);
    input.insert(
        "services/klog-service/settings".to_string(),
        json!({"cluster_network": {"gateway_route_prefix": "cluster/klog-test/"}}).to_string(),
    );
    let mut scheduler_ctx = NodeScheduler::new_empty(1);
    scheduler_ctx.service_infos.insert(
        KLOG_SERVICE_UNIQUE_ID.to_string(),
        klog_cluster(vec![
            klog_replica(
                "ood1",
                &[("www", 4080), ("raft", 21001), ("inter", 21002), ("admin", 21003)],
            ),
            klog_replica(
                "ood2",
                &[("www", 4080), ("raft", 21011), ("inter", 21012), ("admin", 21013)],
            ),
        ]),
    );

    let info = gateway_info("ood1", &scheduler_ctx, &devices, &input);
    assert_eq!(
        info["cluster_route_map"][KLOG_SERVICE_UNIQUE_ID],
        json!({
            "route_prefix": "/cluster/klog-test",
            "ingress_port": DEFAULT_NODE_GATEWAY_HTTP_PORT,
            "nodes": {
                "ood1": {"ports": {"raft": 21001, "inter": 21002, "admin": 21003}},
                "ood2": {"ports": {"raft": 21011, "inter": 21012, "admin": 21013}},
            }
        })
    );
}

#[test]
fn klog_cluster_route_falls_back_to_the_ports_of_the_spec() {
    let devices = [device_info("ood1", "ood", None)];
    let input = input_config(&["ood1", "ood2"], &devices);
    let mut scheduler_ctx = NodeScheduler::new_empty(1);
    let mut klog_spec =
        create_service_spec_by_service_config(KLOG_SERVICE_UNIQUE_ID, &klog_kernel_spec());
    klog_spec.service_ports_config = HashMap::from([
        ("www".to_string(), 4080),
        ("raft".to_string(), 21001),
        ("inter".to_string(), 21002),
        ("admin".to_string(), 21003),
    ]);
    scheduler_ctx.add_service_spec(klog_spec);
    // The heartbeat reports the main port only; ood2 has not reported at all.
    scheduler_ctx.service_infos.insert(
        KLOG_SERVICE_UNIQUE_ID.to_string(),
        ServiceInfo::SingleInstance(klog_replica("ood1", &[("www", 4080)])),
    );

    let info = gateway_info("ood1", &scheduler_ctx, &devices, &input);
    let ports = json!({"ports": {"raft": 21001, "inter": 21002, "admin": 21003}});
    let nodes = &info["cluster_route_map"][KLOG_SERVICE_UNIQUE_ID]["nodes"];
    assert_eq!(nodes, &json!({"ood1": ports, "ood2": ports}));
}

#[test]
fn a_zone_without_klog_has_no_cluster_route() {
    let devices = [device_info("ood1", "ood", None)];
    let input = input_config(&["ood1"], &devices);
    let info = gateway_info("ood1", &NodeScheduler::new_empty(1), &devices, &input);
    assert!(info.get("cluster_route_map").is_none());
}

#[test]
fn node_route_map_covers_oods_without_device_info() {
    let zone = zone_document(&["ood1", "ood2", "ood3"]);
    let device_list = HashMap::from([
        ("ood1".to_string(), device_info("ood1", "ood", None)),
        ("ood2".to_string(), device_info("ood2", "ood", Some(2981))),
    ]);

    assert_eq!(
        build_node_route_map("ood1", &zone, DOMAIN, &device_list, false),
        HashMap::from([
            ("ood2".to_string(), format!("rtcp://ood2.{DOMAIN}:2981/")),
            ("ood3".to_string(), format!("rtcp://ood3.{DOMAIN}/")),
        ])
    );
    assert_eq!(
        build_node_route_map("ood1", &zone, DOMAIN, &device_list, true),
        HashMap::from([
            ("ood2".to_string(), format!("tcp:///ood2.{DOMAIN}")),
            ("ood3".to_string(), format!("tcp:///ood3.{DOMAIN}")),
        ])
    );
}

#[test]
fn published_service_info_is_repaired_once_device_info_exists() {
    let device_list = HashMap::from([
        ("ood1".to_string(), device_info("ood1", "ood", None)),
        ("ood2".to_string(), device_info("ood2", "ood", None)),
    ]);
    let mut scheduler_ctx = NodeScheduler::new_empty(1);
    scheduler_ctx.service_infos.insert(
        KLOG_SERVICE_UNIQUE_ID.to_string(),
        klog_cluster(vec![
            klog_replica("ood1", &[("www", 4080)]),
            klog_replica("ood2", &[("www", 4080)]),
        ]),
    );
    let key = "services/klog-service/info".to_string();
    let mut input = HashMap::from([(
        key.clone(),
        json!({"selector_type": "random", "node_list": {}}).to_string(),
    )]);

    let repair = |input: &HashMap<String, String>| {
        repair_stale_service_info_actions(&scheduler_ctx, &device_list, input, &HashMap::new())
            .unwrap()
    };
    let actions = repair(&input);
    let Some(KVAction::Update(value)) = actions.get(&key) else {
        panic!("stale service info should be repaired: {actions:?}");
    };
    let info: Value = serde_json::from_str(value).unwrap();
    assert_eq!(info["node_list"].as_object().unwrap().len(), 2);

    input.insert(key, value.clone());
    assert!(repair(&input).is_empty());
}
