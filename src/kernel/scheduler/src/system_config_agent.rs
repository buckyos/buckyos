use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::time::Duration;
use tokio::time::{sleep, sleep_until, Instant};

use anyhow::{Context, Result};
use buckyos_api::{
    rbac_literal, AgentPermissionMode, AgentSpec, AppType, MailboxAddress, MailboxKind,
    SelectorType,
};
use log::*;
use package_lib::PackageId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::app::*;
use crate::scheduler::*;
use crate::service::*;
use crate::system_config_builder::{
    derive_sn_ai_provider_endpoints, reconcile_managed_sn_ai_provider,
};
use crate::zone_route_builder::{
    build_forward_plan, build_forward_plan_with_dev_tcp_direct, cross_zone_relay_url,
    format_tcp_direct_node_url, NodeGatewayRouteCandidate,
};
use buckyos_api::{
    app_availability_policy_key, get_buckyos_api_runtime, zone_document_hostname, AppAvailabilityPolicy, AppId, AppInstanceId, AppRegistry,
    AppServiceSpec, AvailabilityEffect, DomainHosting, DomainHostingMode, KLogBuckyosSettings, KernelServiceSpec, NodeConfig,
    ProductProfile, PRODUCT_PROFILE_KEY, SchedulerRefreshRbacResponse, ServiceInstanceReportInfo, ServiceState, SystemConfigClient,
    UserSettings, UserState, UserType as ApiUserType, ZoneConfig, ZoneGatewaySettings,
    validate_user_group_id, USER_GROUPS_CONFIG_PREFIX, USER_GROUP_REF_PREFIX, APP_REGISTRY_KEY, CONTROL_PANEL_SERVICE_PORT, DOMAIN_HOSTING_KEY, NFS_SERVER_SERVICE_NAME,
    KLOG_CLUSTER_ADMIN_PORT, KLOG_CLUSTER_ADMIN_SERVICE_NAME, KLOG_CLUSTER_INTER_PORT,
    KLOG_CLUSTER_INTER_SERVICE_NAME, KLOG_CLUSTER_RAFT_PORT, KLOG_CLUSTER_RAFT_SERVICE_NAME,
    KLOG_SERVICE_UNIQUE_ID,
};
use buckyos_kit::*;
use name_lib::{get_x_from_jwk, DeviceInfo, ZoneDocument};

const SYSTEM_CONFIG_SERVICE_PORT: u16 = 3200;
const DEFAULT_NODE_GATEWAY_HTTP_PORT: u16 = 3180;
const FIXED_SERVICE_WEIGHT: u32 = 100;
const DEFAULT_KLOG_CLUSTER_ROUTE_PREFIX: &str = "/.cluster/klog";
const KLOG_OOD_VOTER_AFFINITY_LABEL: &str = "klog-ood-voter";
// VM/dev integration tests only, the same switch as node-daemon's boot stage. Unset, the
// scheduler generates the RTCP DID routes used in production.
const ENV_DEV_BOOT_LAN_ROUTE_KIND: &str = "BUCKYOS_DEV_BOOT_LAN_ROUTE_KIND";
const DEV_BOOT_LAN_ROUTE_TCP_DIRECT: &str = "tcp_direct";
const DEFAULT_REQUIRED_CPU_MHZ: u32 = 50;
const DEFAULT_REQUIRED_MEMORY: u64 = 32 * 1024 * 1024;
/// `<host>.<zone>` origins nfs-server serves by itself; each is a reserved host name.
pub(crate) const NFS_SERVER_HOSTS: [&str; 2] = ["share", "s3"];

/// Account records with an unknown `type` join no group: they are skipped
/// with a warning instead of falling back to an ordinary user.
fn parse_user_settings_record(key: &str, value: &str) -> Result<Option<UserSettings>> {
    let raw: Value = serde_json::from_str(value)?;
    let raw_type = raw.get("type").and_then(Value::as_str).unwrap_or_default();
    if ApiUserType::parse(raw_type).is_none() {
        warn!("skip account record {key}: unknown user type `{raw_type}`");
        return Ok(None);
    }
    let settings: UserSettings = serde_json::from_value(raw).map_err(|e| {
        error!("UserSettings serde_json::from_str failed: {:?}", e);
        e
    })?;
    Ok(Some(settings))
}

fn extract_klog_settings(input_config: &HashMap<String, String>) -> KLogBuckyosSettings {
    let Some(raw_settings) = input_config.get("services/klog-service/settings") else {
        return KLogBuckyosSettings::default();
    };
    serde_json::from_str(raw_settings).unwrap_or_else(|err| {
        warn!("parse services/klog-service/settings failed while deriving klog placement: {err}");
        KLogBuckyosSettings::default()
    })
}

fn extract_klog_ood_voter_names(input_config: &HashMap<String, String>) -> HashSet<String> {
    if !extract_klog_settings(input_config).deployment.mode.is_ood_voters()
        || !input_config.contains_key("boot/config")
    {
        return HashSet::new();
    }
    match get_zone_config(input_config) {
        Ok(zone_config) => zone_config
            .oods
            .iter()
            .filter(|ood| ood.node_type.is_ood())
            .map(|ood| ood.name.clone())
            .collect(),
        Err(err) => {
            warn!("read zone document failed while deriving klog OOD voters: {err}");
            HashSet::new()
        }
    }
}

fn craete_node_item_by_device_info(
    device_name: &str,
    device_info: &DeviceInfo,
    is_klog_ood_voter: bool,
) -> NodeItem {
    let node_state =
        crate::scheduler::NodeState::from(device_info.state.clone().unwrap_or("Ready".to_string()));
    let net_id = device_info.net_id.clone().unwrap_or("".to_string());
    // `node:<id>` pins a spec to this node (`ServiceSpec.node_affinity`).
    let mut labels = vec![node_label(device_name)];
    if is_klog_ood_voter {
        labels.push(KLOG_OOD_VOTER_AFFINITY_LABEL.to_string());
    }
    NodeItem {
        id: device_name.to_string(),
        node_type: NodeType::from(device_info.device_doc.device_type.clone()),
        labels,
        network_zone: net_id,
        state: node_state,
        support_container: device_info.support_container,
        available_cpu_mhz: device_info.cpu_mhz.unwrap_or(2000) as u32,
        total_cpu_mhz: device_info.cpu_mhz.unwrap_or(2000) as u32,
        total_memory: device_info.total_mem.unwrap_or(1024 * 1024 * 1024 * 2) as u64,
        available_memory: device_info.total_mem.unwrap_or(1024 * 1024 * 1024 * 2) as u64
            - device_info.mem_usage.unwrap_or(0) as u64,
        total_gpu_memory: device_info.gpu_total_mem.unwrap_or(0) as u64,
        available_gpu_memory: device_info.gpu_total_mem.unwrap_or(0) as u64
            - device_info.gpu_used_mem.unwrap_or(0) as u64,
        gpu_tflops: device_info.gpu_tflops.unwrap_or(0.0) as f32,
        resources: HashMap::new(),
        op_tasks: vec![],
        model_runtime: None,
    }
}

/// The label every node carries with its own id.
fn node_label(node_id: &str) -> String {
    format!("node:{node_id}")
}

fn create_service_spec_by_app_config(
    full_app_id: &str,
    owner_user_id: &str,
    app_config: &AppServiceSpec,
    input_config: &HashMap<String, String>,
) -> ServiceSpec {
    let spec_state = ServiceSpecState::from(app_config.state.clone());
    let is_agent = app_config.app_doc.get_app_type() == AppType::Agent;
    let is_model = app_config.app_doc.get_app_type() == AppType::Model;
    // The zone owner's Agent on its host-native runtime: its Agent Service
    // runs natively on that node, without a container.
    let native_node = is_agent
        .then(|| buckyos_api::native_agent_node(input_config, owner_user_id, &app_config.app_id()))
        .flatten();

    // An App with a script package runs in a container or natively,
    // whichever its node offers (`app_run_mode`); any other App needs one.
    let need_container = if is_agent {
        native_node.is_none()
    } else if is_model {
        false
    } else {
        app_config.app_doc.pkg_list.script.is_none()
    };

    let service_ports_config = app_config.spec_config.to_service_ports_config();
    ServiceSpec {
        id: full_app_id.to_string(),
        app_index: app_config.app_index,
        app_id: app_config.app_id().to_string(),
        owner_id: owner_user_id.to_string(),
        spec_type: ServiceSpecType::App,
        state: spec_state,
        need_container,
        best_instance_count: app_config.expected_instance_count,
        required_cpu_mhz: DEFAULT_REQUIRED_CPU_MHZ,
        required_memory: DEFAULT_REQUIRED_MEMORY,
        required_gpu_tflops: 0.0,
        required_gpu_mem: 0,
        node_affinity: native_node.as_deref().map(node_label),
        network_affinity: None,
        service_ports_config: service_ports_config,
        model: is_model.then(|| ModelAppSpec {
            demand: app_config.model.as_ref().map(|model| ModelDemand {
                need_mb: model.need_mb,
                need_host_mb: model.need_host_mb,
                device: model.device.clone(),
                requested_at: model.requested_at,
            }),
        }),
    }
}

fn create_service_spec_by_service_config(
    service_name: &str,
    service_config: &KernelServiceSpec,
) -> ServiceSpec {
    let spec_state = ServiceSpecState::from(service_config.state.clone());
    let service_ports_config = service_config.spec_config.to_service_ports_config();
    ServiceSpec {
        id: service_name.to_string(),
        app_id: service_name.to_string(),
        app_index: 0,
        owner_id: "root".to_string(),
        spec_type: ServiceSpecType::Kernel,
        state: spec_state,
        need_container: false,
        best_instance_count: service_config.expected_instance_count,
        required_cpu_mhz: DEFAULT_REQUIRED_CPU_MHZ,
        required_memory: DEFAULT_REQUIRED_MEMORY,
        required_gpu_tflops: 0.0,
        required_gpu_mem: 0,
        node_affinity: None,
        network_affinity: None,
        service_ports_config: service_ports_config,
        model: None,
    }
}

/// `nodes/<node>/model_runtime/{status,settings}` and the device's state → the node's model
/// runtime. A node with no status, or with a document that does not parse, takes no model App.
fn node_model_runtime(
    status: Option<&String>,
    settings: Option<&String>,
    device_state: Option<&str>,
    node_id: &str,
) -> Option<NodeModelRuntime> {
    let status: buckyos_api::ModelRuntimeStatus = match serde_json::from_str(status?) {
        Ok(status) => status,
        Err(error) => {
            warn!("skip model runtime of {node_id}: bad status: {error}");
            return None;
        }
    };
    let settings = match settings.map(|raw| buckyos_api::ModelRuntimeSettings::parse(node_id, raw)) {
        None => None,
        Some(Ok(settings)) => Some(settings),
        Some(Err(error)) => {
            warn!("skip model runtime of {node_id}: bad settings: {error}");
            return None;
        }
    };
    Some(NodeModelRuntime {
        enabled: buckyos_api::model_node_usable(settings.as_ref(), device_state),
        pools: status.pools,
    })
}

/// Whether a model App instance's node config entry is what its spec asks for now.
fn model_entry_in_sync(
    node_id: &str,
    entry: &buckyos_api::AppServiceInstanceConfig,
    device_list: &HashMap<String, DeviceInfo>,
    input_config: &HashMap<String, String>,
) -> bool {
    let spec_id = entry.node_execution_spec.app_instance_id.to_string();
    let (Ok(spec), Some(alloc), Some(device)) = (
        get_app_spec_by_spec_id(&spec_id, input_config),
        entry.model.as_ref(),
        device_list.get(node_id),
    ) else {
        return true;
    };
    if spec.model.is_none() {
        return true;
    }
    let running = entry.target_state == buckyos_api::ServiceInstanceState::Started;
    crate::app::model_instance_config(node_id, &spec, device, alloc, running)
        .map(|desired| &desired == entry)
        .unwrap_or(true)
}

/// The scheduler's view of the system config. A kernel service's instances are the `kernel.<id>`
/// entries of the node configs, whatever their node's state; a report
/// (`services/<id>/instances/<node>`) gives its entry the liveness and is dropped without one.
pub fn create_scheduler_by_system_config(
    input_config: &HashMap<String, String>,
) -> Result<(NodeScheduler, HashMap<String, DeviceInfo>)> {
    let mut scheduler_ctx = NodeScheduler::new_empty(1);
    let mut device_list: HashMap<String, DeviceInfo> = HashMap::new();
    let klog_ood_voter_names = extract_klog_ood_voter_names(input_config);
    let mut reported_instances = Vec::new();
    let mut model_entries = Vec::new();
    for (key, value) in input_config.iter() {
        //add node
        if key.starts_with("devices/") && key.ends_with("/info") {
            let device_name = key.split('/').nth(1).unwrap();
            let device_info: DeviceInfo = serde_json::from_str(value).map_err(|e| {
                error!("serde_json::from_str failed: {:?}", e);
                e
            })?;
            let node_item = craete_node_item_by_device_info(
                device_name,
                &device_info,
                klog_ood_voter_names.contains(device_name),
            );
            device_list.insert(device_name.to_string(), device_info);
            scheduler_ctx.add_node(node_item);
        }

        //add app service_spec
        if key.starts_with("users/") {
            if key.ends_with("/spec") {
                let parts: Vec<&str> = key.split('/').collect();
                if parts.len() == 5 && parts[2] == "apps" && parts[4] == "spec" {
                    let user_id = parts[1];
                    let app_id = parts[3];
                    let app_config: AppServiceSpec =
                        serde_json::from_str(value.as_str()).map_err(|e| {
                            error!(
                                "AppConfig serde_json::from_str failed: {:?} {}",
                                e,
                                value.as_str()
                            );
                            e
                        })?;
                    if app_config.owner_user_id != user_id
                        || app_config.app_id().as_str() != app_id
                        || app_config.app_instance_id.owner_user_id() != user_id
                    {
                        return Err(anyhow::anyhow!("invalid user app spec at {key}"));
                    }
                    let app_instance_id = app_config.app_instance_id();
                    if app_config.app_doc.selector_type != SelectorType::Static {
                        let service_spec = create_service_spec_by_app_config(
                            &app_instance_id.to_string(),
                            user_id,
                            &app_config,
                            input_config,
                        );
                        scheduler_ctx.add_service_spec(service_spec);
                    }
                }
            } else if key.ends_with("/settings") {
                let parts: Vec<&str> = key.split('/').collect();
                if parts.len() == 3 {
                    let user_id = parts[1];
                    let Some(user_settings) = parse_user_settings_record(key, value)? else {
                        continue;
                    };
                    if !matches!(user_settings.state, UserState::Active) {
                        continue;
                    }
                    let user_item = UserItem {
                        userid: user_id.to_string(),
                        res_pool_id: None,
                        user_type: user_settings.user_type,
                        groups: user_settings.groups.clone(),
                    };
                    scheduler_ctx.add_user(user_item);
                    if user_id == "root" {
                        scheduler_ctx.default_user_id = user_settings.user_id.clone();
                    }
                }
            }
        }

        //add service service_spec
        if key.starts_with("services/") && key.ends_with("/spec") {
            let service_name = key.split('/').nth(1).unwrap();
            let service_config: KernelServiceSpec =
                serde_json::from_str(value.as_str()).map_err(|e| {
                    error!("KernelServiceConfig serde_json::from_str failed: {:?}", e);
                    e
                })?;
            let mut service_spec =
                create_service_spec_by_service_config(service_name, &service_config);
            if service_name == KLOG_SERVICE_UNIQUE_ID && !klog_ood_voter_names.is_empty() {
                service_spec.best_instance_count = klog_ood_voter_names.len() as u32;
                service_spec.node_affinity = Some(KLOG_OOD_VOTER_AFFINITY_LABEL.to_string());
            }
            scheduler_ctx.add_service_spec(service_spec);
        }

        if key.starts_with("nodes/") && key.ends_with("/config") {
            let key_parts = key.split('/').collect::<Vec<&str>>();
            let node_id = key_parts[1];
            let node_config: NodeConfig = serde_json::from_str(value.as_str()).map_err(|e| {
                error!("NodeConfig serde_json::from_str failed: {:?}", e);
                e
            })?;
            for (app_instance_id, app_config) in node_config.apps.iter() {
                let is_model = app_config.node_execution_spec.app_type == AppType::Model;
                // Read every round (5 s): the full entry goes to debug only.
                if is_model {
                    // The entry carries the engine key.
                    debug!(
                        "add model app instance:{} @ {} target={:?}",
                        app_instance_id, node_id, app_config.target_state
                    );
                } else {
                    debug!(
                        "add app instance:{} @ {},{}",
                        app_instance_id,
                        node_id,
                        app_config.to_string()
                    );
                }

                //let node_install_config = app_config.node_install_config.as_ref().unwrap();

                //let service_port = node_install_config.service_ports.get("www").unwrap_or(&80);
                //info!("app_id: {}, service_port: {}", app_config.app_spec.app_id(), service_port);
                let instance = ReplicaInstance {
                    spec_id: app_config.node_execution_spec.app_instance_id.to_string(),
                    node_id: node_id.to_string(),
                    res_limits: HashMap::new(),
                    replica_key: ReplicaKey {
                        service: ReplicaServiceIdentity::App {
                            app_instance_id: app_instance_id.clone(),
                        },
                        node_id: node_id.to_string(),
                    },
                    last_update_time: 0,
                    state: InstanceState::from(app_config.target_state.clone()),
                    service_ports: app_config.service_ports_config.clone(),
                    model: is_model.then(|| ModelReplica {
                        alloc: app_config.model.clone().map(|mut alloc| {
                            alloc.spec = None;
                            alloc
                        }),
                        in_sync: true,
                    }),
                };
                if is_model {
                    model_entries.push((instance.replica_key.clone(), app_config.clone()));
                }
                scheduler_ctx.add_replica_instance(instance);
            }
            for (service_id, kernel_config) in node_config.kernel.iter() {
                scheduler_ctx.add_replica_instance(ReplicaInstance {
                    spec_id: service_id.clone(),
                    node_id: node_id.to_string(),
                    res_limits: HashMap::new(),
                    replica_key: ReplicaKey {
                        service: ReplicaServiceIdentity::System {
                            service_id: buckyos_api::SystemServiceId::parse(service_id)
                                .map_err(anyhow::Error::msg)?,
                        },
                        node_id: node_id.to_string(),
                    },
                    last_update_time: 0,
                    state: InstanceState::from(kernel_config.target_state.clone()),
                    service_ports: kernel_config
                        .service_sepc
                        .spec_config
                        .to_service_ports_config(),
                    model: None,
                });
            }
        }
        //add instance
        // services/$server_name/instances/$node_id
        let key_parts = key.split('/').collect::<Vec<&str>>();
        if key_parts.len() > 3 && key_parts[0] == "services" && key_parts[2] == "instances" {
            debug!("add serviceinstance:{}", key);
            let service_name = key_parts[1];
            let instance_node_id = key_parts[3];
            let instance_info: ServiceInstanceReportInfo = serde_json::from_str(value.as_str())
                .map_err(|e| {
                    error!("ServiceInstanceInfo serde_json::from_str failed: {:?}", e);
                    e
                })?;

            let service = match service_name.parse::<buckyos_api::AppInstanceId>() {
                Ok(app_instance_id) => ReplicaServiceIdentity::App { app_instance_id },
                Err(_) => ReplicaServiceIdentity::System {
                    service_id: buckyos_api::SystemServiceId::parse(service_name.to_string())
                        .map_err(anyhow::Error::msg)?,
                },
            };
            let instance = ReplicaInstance {
                spec_id: service_name.to_string(),
                node_id: instance_node_id.to_string(),
                res_limits: HashMap::new(),
                replica_key: ReplicaKey {
                    service,
                    node_id: instance_node_id.to_string(),
                },
                last_update_time: instance_info.last_update_time,
                state: InstanceState::from(instance_info.state.clone()),
                service_ports: instance_info.service_ports.clone(),
                model: None,
            };
            reported_instances.push(instance);
        }
    }

    for node in scheduler_ctx.nodes.values_mut() {
        node.model_runtime = node_model_runtime(
            input_config.get(&buckyos_api::model_runtime_status_key(&node.id)),
            input_config.get(&buckyos_api::model_runtime_settings_key(&node.id)),
            device_list.get(&node.id).and_then(|device| device.state.as_deref()),
            &node.id,
        );
    }
    for (replica_key, entry) in model_entries {
        let in_sync = model_entry_in_sync(&replica_key.node_id, &entry, &device_list, input_config);
        if let Some(model) = scheduler_ctx
            .replica_instances
            .get_mut(&replica_key)
            .and_then(|instance| instance.model.as_mut())
        {
            model.in_sync = in_sync;
        }
    }

    for instance in reported_instances {
        if instance.replica_key.app_instance_id().is_some() {
            if let Some(target) = scheduler_ctx.replica_instances.get_mut(&instance.replica_key) {
                if instance.state == InstanceState::Running {
                    target.last_update_time = instance.last_update_time;
                }
            }
        } else if scheduler_ctx.replica_instances.contains_key(&instance.replica_key) {
            scheduler_ctx.add_replica_instance(instance);
        } else {
            info!("skip report of {}: not placed there", instance.replica_key);
        }
    }

    debug!(
        "scheduler config snapshot loaded: keys={} nodes={} users={} specs={} reported_instances={}",
        input_config.len(),
        scheduler_ctx.nodes.len(),
        scheduler_ctx.users.len(),
        scheduler_ctx.specs.len(),
        scheduler_ctx.replica_instances.len()
    );

    Ok((scheduler_ctx, device_list))
}

pub(crate) fn schedule_action_to_tx_actions(
    action: &SchedulerAction,
    scheduler_ctx: &NodeScheduler,
    device_list: &HashMap<String, DeviceInfo>,
    input_config: &HashMap<String, String>,
    need_update_gateway_node_list: &mut HashSet<String>,
) -> Result<HashMap<String, KVAction>> {
    let mut result = HashMap::new();
    let zone_config = input_config.get("boot/config");
    if zone_config.is_none() {
        return Err(anyhow::anyhow!("zone_config not found"));
    }
    let zone_config = zone_config.unwrap();
    let zone_config: ZoneConfig = serde_json::from_str(zone_config.as_str())?;
    zone_config.zone_document()?;
    match action {
        SchedulerAction::ChangeNodeStatus(node_id, node_status) => {
            let key = format!("nodes/{}/config", node_id);
            let mut set_paths = HashMap::new();
            set_paths.insert("state".to_string(), Some(json!(node_status.to_string())));
            //TODO:需要将insert替换成合并
            info!("will change node status: {} -> {}", node_id, node_status);
            result.insert(key, KVAction::SetByJsonPath(set_paths));
        }
        SchedulerAction::ChangeServiceStatus(spec_id, spec_status) => {
            let service_spec = scheduler_ctx.get_service_spec(spec_id.as_str());
            if service_spec.is_none() {
                return Err(anyhow::anyhow!("service_spec not found"));
            }
            let service_spec = service_spec.unwrap();
            match service_spec.spec_type {
                ServiceSpecType::App => {
                    let set_state_action =
                        set_app_service_state(spec_id.as_str(), spec_status, input_config)?;
                    info!(
                        "will change app service status: {} -> {}",
                        spec_id, spec_status
                    );
                    result.extend(set_state_action);
                }
                ServiceSpecType::Service | ServiceSpecType::Kernel => {
                    let set_state_action = set_service_state(spec_id.as_str(), spec_status)?;
                    info!("will change service status: {} -> {}", spec_id, spec_status);
                    result.extend(set_state_action);
                }
            }
        }
        SchedulerAction::InstanceReplica(new_instance) => {
            //最复杂的流程,需要根据pod的类型,来执行实例化操作
            let service_spec = scheduler_ctx.get_service_spec(new_instance.spec_id.as_str());
            if service_spec.is_none() {
                return Err(anyhow::anyhow!("service_spec not found"));
            }
            let service_spec = service_spec.unwrap();
            need_update_gateway_node_list.insert(new_instance.node_id.clone());
            match service_spec.spec_type {
                ServiceSpecType::App => {
                    let instance_action =
                        instance_app_service(new_instance, &device_list, &input_config)?;
                    info!("will instance app pod: {}", new_instance.spec_id);
                    result.extend(instance_action);
                }
                ServiceSpecType::Service | ServiceSpecType::Kernel => {
                    let service_config = input_config
                        .get(format!("services/{}/spec", service_spec.id.as_str()).as_str());
                    if service_config.is_none() {
                        return Err(anyhow::anyhow!(
                            "service_config {} not found",
                            service_spec.id.as_str()
                        ));
                    }
                    let service_config = service_config.unwrap();
                    let service_config: KernelServiceSpec =
                        serde_json::from_str(service_config.as_str())?;
                    let instance_action =
                        instance_service(new_instance, &service_config)?;
                    info!("will instance service pod: {}", new_instance.spec_id);
                    result.extend(instance_action);
                }
            }
        }
        SchedulerAction::RemoveInstance(spec_id, replica_key) => {
            let service_spec = scheduler_ctx.get_service_spec(spec_id.as_str());
            if service_spec.is_none() {
                return Err(anyhow::anyhow!("service_spec not found"));
            }
            let service_spec = service_spec.unwrap();
            need_update_gateway_node_list.insert(replica_key.node_id.clone());
            let instance = scheduler_ctx
                .get_replica_instance(replica_key)
                .cloned()
                .unwrap_or_else(|| {
                    warn!(
                        "remove instance {} missing from scheduler snapshot, using action payload",
                        replica_key
                    );
                    ReplicaInstance {
                        spec_id: spec_id.clone(),
                        replica_key: replica_key.clone(),
                        node_id: replica_key.node_id.clone(),
                        res_limits: HashMap::new(),
                        last_update_time: 0,
                        state: InstanceState::Deleted,
                        service_ports: HashMap::new(),
                        model: None,
                    }
                });
            match service_spec.spec_type {
                ServiceSpecType::App => {
                    info!("will uninstance app service: {}", instance.spec_id);
                    let removal = match instance.replica_key.app_instance_id() {
                        Some(id) => crate::app::app_removal_request(id, input_config)?,
                        None => None,
                    };
                    let uninstance_action = uninstance_app_service(&instance, removal.as_ref())?;
                    result.extend(uninstance_action);
                }
                ServiceSpecType::Service | ServiceSpecType::Kernel => {
                    info!("will uninstance service: {}", instance.spec_id);
                    let uninstance_action = uninstance_service(&instance)?;
                    result.extend(uninstance_action);
                }
            }
        }
        SchedulerAction::UpdateInstance(replica_key, instance) => {
            //相对比较复杂的操作:需要根据service_spec的类型,来执行更新实例化操作
            let spec_id = replica_key.spec_id();
            let service_spec_opt = scheduler_ctx.get_service_spec(spec_id.as_str());
            if service_spec_opt.is_none() {
                return Err(anyhow::anyhow!("service_spec not found"));
            }
            let service_spec = service_spec_opt.unwrap();
            match service_spec.spec_type {
                ServiceSpecType::App => {
                    let update_action = update_app_service_instance(instance)?;
                    info!("will update app service instance: {}", instance.spec_id);
                    result.extend(update_action);
                }
                ServiceSpecType::Service | ServiceSpecType::Kernel => {
                    let update_action = update_service_instance(instance)?;
                    info!("will update service instance: {}", instance.spec_id);
                    result.extend(update_action);
                }
            }
        }
        SchedulerAction::DropInstance(replica_key) => {
            need_update_gateway_node_list.insert(replica_key.node_id.clone());
            info!("will drop app instance: {}", replica_key);
            result.extend(drop_app_instance(replica_key)?);
        }
        SchedulerAction::UpdateServiceInfo(spec_id, service_info) => {
            if should_skip_app_service_info_deletion(spec_id.as_str(), service_info, input_config)?
            {
                info!(
                    "skip deleting service info for non-SDK container app-service: {}",
                    spec_id
                );
                return Ok(result);
            }
            let update_action =
                update_service_info(spec_id.as_str(), service_info, device_list)?;
            debug!("will update service info: {}", spec_id);
            result.extend(update_action);
        }
    }
    Ok(result)
}

pub fn get_spec_id_from_service_info_id(service_info_id: &str) -> (String, String) {
    let Some((spec_id, service_name)) = service_info_id.rsplit_once(':') else {
        return (service_info_id.to_string(), "www".to_string());
    };
    if service_name.contains('@') {
        return (service_info_id.to_string(), "www".to_string());
    }
    (spec_id.to_string(), service_name.to_string())
}

pub fn get_appid_and_userid_from_spec_id(spec_id: &str) -> Result<(String, String)> {
    let parts = spec_id.split("@").collect::<Vec<&str>>();
    if parts.len() < 2 {
        return Err(anyhow::anyhow!("invalid spec_id: {}", spec_id));
    }
    Ok((parts[0].to_string(), parts[1].to_string()))
}

pub fn get_app_spec_by_spec_id(
    spec_id: &str,
    input_system_config: &HashMap<String, String>,
) -> Result<AppServiceSpec> {
    let (app_id, user_id) = get_appid_and_userid_from_spec_id(spec_id)?;
    let keys = vec![format!("users/{user_id}/apps/{app_id}/spec")];
    for key in keys {
        if let Some(app_spec) = input_system_config.get(&key) {
            let app_spec: AppServiceSpec = serde_json::from_str(app_spec.as_str())?;
            if app_spec.owner_user_id != user_id || app_spec.app_id().as_str() != app_id {
                return Err(anyhow::anyhow!("invalid app spec at {key}"));
            }
            return Ok(app_spec);
        }
    }
    warn!(
        "app_spec not found at users/{}/apps/{}/spec",
        user_id, app_id
    );
    Err(anyhow::anyhow!("app_spec not found"))
}

fn reconcile_app_instance_specs(
    input_system_config: &HashMap<String, String>,
) -> Result<(HashMap<String, KVAction>, HashSet<String>)> {
    let mut actions = HashMap::new();
    let mut updated_nodes = HashSet::new();

    for (key, value) in input_system_config {
        if !key.starts_with("nodes/") || !key.ends_with("/config") {
            continue;
        }

        let Some(node_id) = key.split('/').nth(1) else {
            continue;
        };
        let node_config: NodeConfig = serde_json::from_str(value)?;
        let mut set_paths = HashMap::new();

        for (instance_id, instance_config) in &node_config.apps {
            let spec_id = instance_config
                .node_execution_spec
                .app_instance_id
                .to_string();
            let desired_spec = match get_app_spec_by_spec_id(&spec_id, input_system_config) {
                Ok(spec) => spec,
                Err(err) => {
                    warn!(
                        "skip app instance spec reconciliation for {} on {}: {}",
                        instance_id, node_id, err
                    );
                    continue;
                }
            };
            // The model pass owns a model App's entry, rewriting it whole when stale.
            if desired_spec.app_doc.get_app_type() == AppType::Model {
                continue;
            }

            let desired_execution_spec = desired_spec
                .to_node_execution_spec()
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            // An Agent's run mode follows its owner's runtime choice
            // (native on the node of its host-native default runtime); an
            // App keeps the one its node gave it when placed.
            let desired_run_mode = if desired_spec.app_doc.get_app_type() == AppType::Agent {
                crate::app::agent_run_mode(node_id, &desired_spec, input_system_config)
            } else {
                instance_config.run_mode
            };
            if instance_config.run_mode != desired_run_mode {
                set_paths.insert(
                    format!("/apps/{instance_id}/run_mode"),
                    Some(serde_json::to_value(desired_run_mode)?),
                );
                info!(
                    "will switch app instance run mode: instance={} node={} {:?}->{:?}",
                    instance_id, node_id, instance_config.run_mode, desired_run_mode
                );
            }
            if instance_config.node_execution_spec == desired_execution_spec
                && instance_config.deployment == desired_spec.deployment
            {
                continue;
            }
            set_paths.insert(
                format!("/apps/{instance_id}/node_execution_spec"),
                Some(serde_json::to_value(&desired_execution_spec)?),
            );
            set_paths.insert(
                format!("/apps/{instance_id}/deployment"),
                Some(serde_json::to_value(&desired_spec.deployment)?),
            );

            info!(
                "will refresh app instance spec in place: instance={} node={} generation={}->{}",
                instance_id,
                node_id,
                instance_config.deployment.spec_generation,
                desired_spec.deployment.spec_generation
            );
        }

        if !set_paths.is_empty() {
            actions.insert(key.clone(), KVAction::SetByJsonPath(set_paths));
            updated_nodes.insert(node_id.to_string());
        }
    }

    Ok((actions, updated_nodes))
}

fn should_skip_app_service_info_deletion(
    spec_id: &str,
    service_info: &ServiceInfo,
    input_system_config: &HashMap<String, String>,
) -> Result<bool> {
    if !spec_id.contains('@') {
        return Ok(false);
    }

    let app_spec = get_app_spec_by_spec_id(spec_id, input_system_config)?;
    let is_service_info_empty = match service_info {
        ServiceInfo::SingleInstance(_) => false,
        ServiceInfo::RandomCluster(cluster) => cluster.is_empty(),
    };

    Ok(is_non_sdk_container_app_service(&app_spec) && is_service_info_empty)
}

pub fn get_boot_config(input_system_config: &HashMap<String, String>) -> Result<ZoneConfig> {
    let key = "boot/config";
    let zone_config = input_system_config.get(key);
    if zone_config.is_none() {
        return Err(anyhow::anyhow!("zone_config not found"));
    }
    let zone_config = zone_config.unwrap();
    let zone_config: ZoneConfig = serde_json::from_str(zone_config.as_str()).map_err(|e| {
        error!("ZoneConfig::from_str failed: {:?}", e);
        e
    })?;
    Ok(zone_config)
}

pub fn get_zone_config(input_system_config: &HashMap<String, String>) -> Result<ZoneDocument> {
    Ok(get_boot_config(input_system_config)?.zone_document()?)
}

pub fn get_zone_gateway_settings(
    input_system_config: &HashMap<String, String>,
) -> Result<ZoneGatewaySettings> {
    let key = buckyos_api::ZONE_GATEWAY_SETTINGS_KEY;
    let raw = input_system_config.get(key).ok_or_else(|| {
        anyhow::anyhow!(buckyos_api::completed_install::pre_release_data(
            key,
            "no settings",
            "the settings the scheduler writes at boot"
        ))
    })?;
    ZoneGatewaySettings::parse(raw).map_err(anyhow::Error::msg)
}

pub fn get_web_app_list(
    input_system_config: &HashMap<String, String>,
) -> Result<Vec<AppServiceSpec>> {
    let mut web_app_list: Vec<AppServiceSpec> = Vec::new();
    for (key, value) in input_system_config.iter() {
        if key.starts_with("users/") && key.ends_with("/spec") {
            let parts: Vec<&str> = key.split('/').collect();
            if parts.len() >= 4 && parts[2] == "apps" {
                let user_id = parts[1];
                let app_id = parts[3];
                let app_config: AppServiceSpec =
                    serde_json::from_str(value.as_str()).map_err(|e| {
                        error!(
                            "AppConfig serde_json::from_str failed: {:?} {}",
                            e,
                            value.as_str()
                        );
                        e
                    })?;
                if app_config.owner_user_id != user_id || app_config.app_id().as_str() != app_id {
                    return Err(anyhow::anyhow!("invalid user app spec at {key}"));
                }
                let app_instance_id = app_config.app_instance_id();
                let is_web_app = app_config.app_doc.selector_type == SelectorType::Static;
                let is_gateway_visible = app_config.enable
                    && !matches!(
                        app_config.state,
                        ServiceState::Deleted | ServiceState::Stopped | ServiceState::Stopping
                    );
                if is_web_app && is_gateway_visible {
                    debug!("found web app: {}", app_instance_id);
                    web_app_list.push(app_config);
                }
            }
        }
    }
    Ok(web_app_list)
}

fn build_web_app_servers(
    input_system_config: &HashMap<String, String>,
) -> Result<HashMap<String, Value>> {
    let mut web_app_servers = HashMap::new();

    for web_app in get_web_app_list(input_system_config)? {
        if !web_app.spec_config.expose_config.contains_key("www") {
            continue;
        }

        let Some(web_pkg) = web_app.app_doc.pkg_list.web.as_ref() else {
            continue;
        };

        let web_pkg_id = PackageId::get_pkg_id_unique_name(web_pkg.pkg_id.as_str());
        web_app_servers.insert(
            web_pkg_id.clone(),
            json!({
                "type": "dir",
                "root_path": format!("../bin/{}/", web_pkg_id),
            }),
        );
    }

    Ok(web_app_servers)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum NodeGatewayAccessMode {
    Public,
    Private,
}

impl Default for NodeGatewayAccessMode {
    fn default() -> Self {
        Self::Private
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct NodeGatewayNodeInfo {
    this_node_id: String,
    this_zone_host: String,
    cross_zone_relay: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct NodeGatewaySelectorTarget {
    port: u16,
    weight: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct NodeGatewayServiceInfoEntry {
    selector: HashMap<String, NodeGatewaySelectorTarget>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct NodeGatewayAppInfoEntry {
    app_id: AppId,
    app_instance_id: AppInstanceId,
    app_owner_user_id: String,
    sdk_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deployment: Option<buckyos_api::DeploymentIdentity>,
    access_mode: NodeGatewayAccessMode,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    resource_share_callback: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dir_pkg_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dir_pkg_objid: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    block_services: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct NodeGatewayAppServiceInfoEntry {
    service_id: String,
    selector: HashMap<String, NodeGatewaySelectorTarget>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
enum NodeGatewayAppEntry {
    App(NodeGatewayAppInfoEntry),
    Service(NodeGatewayAppServiceInfoEntry),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct NodeGatewayClusterRouteNodeEntry {
    ports: HashMap<String, u16>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct NodeGatewayClusterRouteEntry {
    route_prefix: String,
    ingress_port: u16,
    nodes: HashMap<String, NodeGatewayClusterRouteNodeEntry>,
}

/// The parts of `nodes/<id>/gateway_info` that are the same on every node.
#[derive(Default, Serialize, Deserialize, PartialEq, Eq)]
struct GatewayEndpoints {
    app_info: HashMap<String, NodeGatewayAppEntry>,
    service_info: HashMap<String, NodeGatewayServiceInfoEntry>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    cluster_route_map: HashMap<String, NodeGatewayClusterRouteEntry>,
}

#[derive(Serialize)]
struct NodeGatewayInfo<'a> {
    node_info: NodeGatewayNodeInfo,
    #[serde(flatten)]
    endpoints: &'a GatewayEndpoints,
    node_route_map: HashMap<String, String>,
    #[serde(default)]
    routes: HashMap<String, Vec<NodeGatewayRouteCandidate>>,
    trust_key: HashMap<String, String>,
}

fn get_device_list(
    input_system_config: &HashMap<String, String>,
) -> Result<HashMap<String, DeviceInfo>> {
    let mut device_list = HashMap::new();
    for (key, value) in input_system_config.iter() {
        if key.starts_with("devices/") && key.ends_with("/info") {
            let node_id = key.split('/').nth(1).unwrap_or_default();
            let device_info: DeviceInfo = serde_json::from_str(value).map_err(|e| {
                error!("DeviceInfo serde_json::from_str failed: {:?}", e);
                e
            })?;
            device_list.insert(node_id.to_string(), device_info);
        }
    }
    Ok(device_list)
}

fn select_gateway_port(service_ports: &HashMap<String, u16>, service_name: &str) -> Option<u16> {
    if let Some(port) = service_ports.get(service_name) {
        return Some(*port);
    }

    for fallback_name in ["www", "http", "https", "main"] {
        if let Some(port) = service_ports.get(fallback_name) {
            return Some(*port);
        }
    }

    if service_ports.len() == 1 {
        return service_ports.values().next().copied();
    }

    let mut ports = service_ports.iter().collect::<Vec<_>>();
    ports.sort_by(|left, right| left.0.cmp(right.0));
    ports.first().map(|(_, port)| **port)
}

fn build_service_selector(
    service_info: &ServiceInfo,
    service_name: &str,
) -> Option<HashMap<String, NodeGatewaySelectorTarget>> {
    let mut selector = HashMap::new();

    match service_info {
        ServiceInfo::SingleInstance(instance) => {
            if let Some(port) = select_gateway_port(&instance.service_ports, service_name) {
                selector.insert(
                    instance.node_id.clone(),
                    NodeGatewaySelectorTarget {
                        port,
                        weight: FIXED_SERVICE_WEIGHT,
                    },
                );
            }
        }
        ServiceInfo::RandomCluster(cluster) => {
            for (_, (weight, instance)) in cluster.iter() {
                if let Some(port) = select_gateway_port(&instance.service_ports, service_name) {
                    selector.insert(
                        instance.node_id.clone(),
                        NodeGatewaySelectorTarget {
                            port,
                            weight: *weight,
                        },
                    );
                }
            }
        }
    }

    if selector.is_empty() {
        None
    } else {
        Some(selector)
    }
}

fn parse_sdk_version(app_spec: &AppServiceSpec) -> u32 {
    app_spec
        .app_doc
        .sdk_version
        .as_deref()
        .and_then(|version| {
            version
                .split(['.', '-'])
                .next()
                .and_then(|major| major.parse::<u32>().ok())
        })
        .unwrap_or(0)
}

fn is_non_sdk_container_app_service(app_spec: &AppServiceSpec) -> bool {
    app_spec.app_doc.selector_type != SelectorType::Static
        && !matches!(app_spec.app_doc.get_app_type(), AppType::Agent | AppType::Model)
        && app_spec.app_doc.sdk_version.is_none()
}

fn build_app_host_entry(
    app_spec: &AppServiceSpec,
    service_info: &ServiceInfo,
    service_name: &str,
    guest_allowed: bool,
) -> Option<NodeGatewayAppInfoEntry> {
    let pick_instance = match service_info {
        ServiceInfo::SingleInstance(instance) => Some(instance),
        ServiceInfo::RandomCluster(cluster) => cluster
            .values()
            .map(|(_, instance)| instance)
            .filter(|instance| select_gateway_port(&instance.service_ports, service_name).is_some())
            .min_by(|left, right| left.replica_key.node_id.cmp(&right.replica_key.node_id)),
    }?;

    let port = select_gateway_port(&pick_instance.service_ports, service_name)?;
    let access_mode = if guest_allowed {
        NodeGatewayAccessMode::Public
    } else {
        NodeGatewayAccessMode::Private
    };
    Some(NodeGatewayAppInfoEntry {
        app_id: app_spec.app_id().clone(),
        app_instance_id: app_spec.app_instance_id().clone(),
        app_owner_user_id: app_spec.owner_user_id.clone(),
        resource_share_callback: app_spec.app_doc.permissions.iter().any(|p| p.scope_path == buckyos_api::SHARE_DIRECTED_PERMISSION),
        sdk_version: parse_sdk_version(app_spec),
        deployment: Some(app_spec.deployment.clone()),
        access_mode,
        node_id: Some(pick_instance.node_id.clone()),
        port: Some(port),
        dir_pkg_id: None,
        dir_pkg_objid: None,
        block_services: vec![],
    })
}

fn load_persisted_service_info(
    spec_id: &str,
    input_system_config: &HashMap<String, String>,
) -> Option<buckyos_api::ServiceInfo> {
    let key = format!("services/{}/info", spec_id);
    input_system_config
        .get(&key)
        .and_then(|raw| serde_json::from_str(raw).ok())
}

fn build_app_host_entry_from_persisted_service_info(
    app_spec: &AppServiceSpec,
    service_info: &buckyos_api::ServiceInfo,
    service_name: &str,
    guest_allowed: bool,
) -> Option<NodeGatewayAppInfoEntry> {
    let (node_id, node_info) = service_info
        .node_list
        .iter()
        .filter(|(_, node)| node.state == buckyos_api::ServiceInstanceState::Started)
        .filter(|(_, node)| select_gateway_port(&node.service_port, service_name).is_some())
        .min_by(|left, right| left.0.cmp(right.0))?;

    let port = select_gateway_port(&node_info.service_port, service_name)?;
    let access_mode = if guest_allowed {
        NodeGatewayAccessMode::Public
    } else {
        NodeGatewayAccessMode::Private
    };
    Some(NodeGatewayAppInfoEntry {
        app_id: app_spec.app_id().clone(),
        app_instance_id: app_spec.app_instance_id().clone(),
        app_owner_user_id: app_spec.owner_user_id.clone(),
        resource_share_callback: app_spec.app_doc.permissions.iter().any(|p| p.scope_path == buckyos_api::SHARE_DIRECTED_PERMISSION),
        sdk_version: parse_sdk_version(app_spec),
        deployment: Some(app_spec.deployment.clone()),
        access_mode,
        node_id: Some(node_id.clone()),
        port: Some(port),
        dir_pkg_id: None,
        dir_pkg_objid: None,
        block_services: vec![],
    })
}

fn build_static_web_app_host_entry(
    app_spec: &AppServiceSpec,
    guest_allowed: bool,
) -> Option<NodeGatewayAppInfoEntry> {
    if let Err(reason) = buckyos_api::check_app_sdk(
        app_spec.app_doc.sdk_version.as_deref(), buckyos_api::MINIMUM_APP_SDK,
    ) {
        warn!("cannot publish static web App {}: {reason}", app_spec.app_instance_id());
        return None;
    }
    let web_pkg = app_spec.app_doc.pkg_list.web.as_ref()?;
    let dir_pkg_id = PackageId::get_pkg_id_unique_name(web_pkg.pkg_id.as_str());
    let dir_pkg_objid = web_pkg.pkg_objid.as_ref().map(|objid| objid.to_string());

    Some(NodeGatewayAppInfoEntry {
        app_id: app_spec.app_id().clone(),
        app_instance_id: app_spec.app_instance_id().clone(),
        app_owner_user_id: app_spec.owner_user_id.clone(),
        resource_share_callback: false,
        sdk_version: parse_sdk_version(app_spec),
        deployment: Some(app_spec.deployment.clone()),
        access_mode: if guest_allowed {
            NodeGatewayAccessMode::Public
        } else {
            NodeGatewayAccessMode::Private
        },
        node_id: None,
        port: None,
        dir_pkg_id: Some(dir_pkg_id),
        dir_pkg_objid,
        block_services: vec![],
    })
}

fn app_guest_allowed(
    app_instance_id: &AppInstanceId,
    input_system_config: &HashMap<String, String>,
) -> bool {
    input_system_config
        .get(&app_availability_policy_key(app_instance_id))
        .and_then(|raw| serde_json::from_str::<AppAvailabilityPolicy>(raw).ok())
        .filter(|policy| policy.app_instance_id == *app_instance_id)
        .is_some_and(|policy| {
            policy
                .group_rules
                .iter()
                .any(|rule| rule.group_id == "guest" && rule.effect == AvailabilityEffect::Allow)
        })
}

fn build_node_route_map(
    this_node_id: &str,
    zone_config: &ZoneDocument,
    zone_host: &str,
    device_list: &HashMap<String, DeviceInfo>,
    prefer_tcp_direct: bool,
) -> HashMap<String, String> {
    let mut node_route_map = HashMap::new();

    for (node_id, device_info) in device_list.iter() {
        if node_id == this_node_id {
            continue;
        }

        let route = match device_info.device_doc.rtcp_port {
            _ if prefer_tcp_direct => format_tcp_direct_node_url(node_id, zone_host),
            Some(port) if port != 2980 => format!("rtcp://{}.{}:{}/", node_id, zone_host, port),
            _ => format!("rtcp://{}.{}/", node_id, zone_host),
        };
        node_route_map.insert(node_id.clone(), route);
    }

    // An OOD is routable before it has reported its device info.
    for ood in zone_config.oods.iter() {
        if ood.name == this_node_id || !ood.node_type.is_ood() {
            continue;
        }
        node_route_map.entry(ood.name.clone()).or_insert_with(|| {
            if prefer_tcp_direct {
                format_tcp_direct_node_url(ood.name.as_str(), zone_host)
            } else {
                format!("rtcp://{}.{}/", ood.name, zone_host)
            }
        });
    }

    node_route_map
}

fn dev_boot_lan_tcp_direct_enabled() -> bool {
    std::env::var(ENV_DEV_BOOT_LAN_ROUTE_KIND)
        .map(|value| value.eq_ignore_ascii_case(DEV_BOOT_LAN_ROUTE_TCP_DIRECT))
        .unwrap_or(false)
}

fn normalize_klog_cluster_route_prefix(prefix: &str) -> String {
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return DEFAULT_KLOG_CLUSTER_ROUTE_PREFIX.to_string();
    }

    let with_leading_slash = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{}", trimmed)
    };
    let normalized = with_leading_slash.trim_end_matches('/').to_string();
    if normalized.is_empty() {
        "/".to_string()
    } else {
        normalized
    }
}

fn extract_klog_cluster_route_prefix(input_system_config: &HashMap<String, String>) -> String {
    let Some(raw_settings) = input_system_config.get("services/klog-service/settings") else {
        return DEFAULT_KLOG_CLUSTER_ROUTE_PREFIX.to_string();
    };

    let Ok(settings) = serde_json::from_str::<Value>(raw_settings) else {
        warn!(
            "parse services/klog-service/settings failed while building klog cluster gateway route prefix"
        );
        return DEFAULT_KLOG_CLUSTER_ROUTE_PREFIX.to_string();
    };

    settings
        .get("cluster_network")
        .and_then(|v| v.get("gateway_route_prefix"))
        .and_then(Value::as_str)
        .map(normalize_klog_cluster_route_prefix)
        .unwrap_or_else(|| DEFAULT_KLOG_CLUSTER_ROUTE_PREFIX.to_string())
}

fn collect_klog_ports_from_instance(
    node_ports: &mut HashMap<String, HashMap<String, u16>>,
    instance: &ReplicaInstance,
    only_plane: Option<&str>,
    fallback_ports: Option<&HashMap<String, u16>>,
) {
    let planes = [
        KLOG_CLUSTER_RAFT_SERVICE_NAME,
        KLOG_CLUSTER_INTER_SERVICE_NAME,
        KLOG_CLUSTER_ADMIN_SERVICE_NAME,
    ];
    let selected_planes = only_plane
        .map(|plane| vec![plane])
        .unwrap_or_else(|| planes.to_vec());

    for plane in selected_planes {
        let port = instance
            .service_ports
            .get(plane)
            .copied()
            .or_else(|| fallback_ports.and_then(|ports| ports.get(plane).copied()));
        if let Some(port) = port {
            node_ports
                .entry(instance.node_id.clone())
                .or_default()
                .insert(plane.to_string(), port);
        }
    }
}

fn collect_klog_ports_from_service_info(
    node_ports: &mut HashMap<String, HashMap<String, u16>>,
    service_info: &ServiceInfo,
    only_plane: Option<&str>,
    fallback_ports: Option<&HashMap<String, u16>>,
) {
    match service_info {
        ServiceInfo::SingleInstance(instance) => {
            collect_klog_ports_from_instance(node_ports, instance, only_plane, fallback_ports);
        }
        ServiceInfo::RandomCluster(cluster) => {
            for (_, instance) in cluster.values() {
                collect_klog_ports_from_instance(node_ports, instance, only_plane, fallback_ports);
            }
        }
    }
}

fn build_klog_cluster_route_entry(
    scheduler_ctx: &NodeScheduler,
    zone_config: &ZoneDocument,
    input_system_config: &HashMap<String, String>,
) -> Option<NodeGatewayClusterRouteEntry> {
    let mut node_ports: HashMap<String, HashMap<String, u16>> = HashMap::new();
    let fallback_ports = scheduler_ctx
        .specs
        .get(KLOG_SERVICE_UNIQUE_ID)
        .map(|spec| &spec.service_ports_config);

    for (service_info_id, service_info) in scheduler_ctx.service_infos.iter() {
        let (spec_id, service_name) = get_spec_id_from_service_info_id(service_info_id);
        if spec_id != KLOG_SERVICE_UNIQUE_ID {
            continue;
        }

        let only_plane = match service_name.as_str() {
            "www" => None,
            KLOG_CLUSTER_RAFT_SERVICE_NAME => Some(KLOG_CLUSTER_RAFT_SERVICE_NAME),
            KLOG_CLUSTER_INTER_SERVICE_NAME => Some(KLOG_CLUSTER_INTER_SERVICE_NAME),
            KLOG_CLUSTER_ADMIN_SERVICE_NAME => Some(KLOG_CLUSTER_ADMIN_SERVICE_NAME),
            _ => continue,
        };
        collect_klog_ports_from_service_info(
            &mut node_ports,
            service_info,
            only_plane,
            fallback_ports,
        );
    }

    if extract_klog_settings(input_system_config)
        .deployment
        .mode
        .is_ood_voters()
    {
        if let Some(fallback_ports) = fallback_ports {
            for ood in zone_config.oods.iter() {
                if !ood.node_type.is_ood() {
                    continue;
                }
                if node_ports.contains_key(&ood.name) {
                    continue;
                }

                let mut ports = HashMap::new();
                ports.insert(
                    KLOG_CLUSTER_RAFT_SERVICE_NAME.to_string(),
                    fallback_ports
                        .get(KLOG_CLUSTER_RAFT_SERVICE_NAME)
                        .copied()
                        .unwrap_or(KLOG_CLUSTER_RAFT_PORT),
                );
                ports.insert(
                    KLOG_CLUSTER_INTER_SERVICE_NAME.to_string(),
                    fallback_ports
                        .get(KLOG_CLUSTER_INTER_SERVICE_NAME)
                        .copied()
                        .unwrap_or(KLOG_CLUSTER_INTER_PORT),
                );
                ports.insert(
                    KLOG_CLUSTER_ADMIN_SERVICE_NAME.to_string(),
                    fallback_ports
                        .get(KLOG_CLUSTER_ADMIN_SERVICE_NAME)
                        .copied()
                        .unwrap_or(KLOG_CLUSTER_ADMIN_PORT),
                );
                node_ports.insert(ood.name.clone(), ports);
            }
        }
    }

    let nodes = node_ports
        .into_iter()
        .filter(|(_, ports)| !ports.is_empty())
        .map(|(node_id, ports)| (node_id, NodeGatewayClusterRouteNodeEntry { ports }))
        .collect::<HashMap<_, _>>();
    if nodes.is_empty() {
        return None;
    }

    Some(NodeGatewayClusterRouteEntry {
        route_prefix: extract_klog_cluster_route_prefix(input_system_config),
        ingress_port: DEFAULT_NODE_GATEWAY_HTTP_PORT,
        nodes,
    })
}

fn insert_trust_key(
    trust_key: &mut HashMap<String, String>,
    key_id: &str,
    jwk: &jsonwebtoken::jwk::Jwk,
) {
    match get_x_from_jwk(jwk) {
        Ok(x) => {
            trust_key.insert(key_id.to_string(), x);
        }
        Err(err) => {
            warn!("parse trust key {} failed: {:?}", key_id, err);
        }
    }
}

fn build_trust_keys(
    node_id: &str,
    boot_config: &ZoneConfig,
    zone_config: &ZoneDocument,
    device_list: &HashMap<String, DeviceInfo>,
) -> HashMap<String, String> {
    let mut trust_key = HashMap::new();

    if let Some(verify_hub_info) = boot_config.verify_hub_info.as_ref() {
        insert_trust_key(&mut trust_key, "verify-hub", &verify_hub_info.public_key);
    }

    if let Some(owner_key) = zone_config.get_default_key() {
        insert_trust_key(&mut trust_key, "root", &owner_key);
        insert_trust_key(&mut trust_key, "$default", &owner_key);
        insert_trust_key(
            &mut trust_key,
            zone_config.owner.to_string().as_str(),
            &owner_key,
        );
        insert_trust_key(&mut trust_key, zone_config.owner.id.as_str(), &owner_key);
    }

    if let Some(device_info) = device_list.get(node_id) {
        if let Some(node_key) = device_info.get_default_key() {
            insert_trust_key(&mut trust_key, node_id, &node_key);
        }
    }

    trust_key
}

fn build_fixed_selector_from_oods(
    zone_config: &ZoneDocument,
    port: u16,
) -> HashMap<String, NodeGatewaySelectorTarget> {
    let mut selector = HashMap::new();
    for ood in zone_config.oods.iter() {
        selector.insert(
            ood.name.clone(),
            NodeGatewaySelectorTarget {
                port,
                weight: FIXED_SERVICE_WEIGHT,
            },
        );
    }
    selector
}

fn build_gateway_endpoints(
    zone_config: &ZoneDocument,
    scheduler_ctx: &NodeScheduler,
    input_system_config: &HashMap<String, String>,
) -> Result<GatewayEndpoints> {
    let zone_gateway_settings = get_zone_gateway_settings(input_system_config)?;
    let mut node_gateway_info = GatewayEndpoints::default();
    if let Some(klog_cluster_route) =
        build_klog_cluster_route_entry(scheduler_ctx, zone_config, input_system_config)
    {
        node_gateway_info
            .cluster_route_map
            .insert(KLOG_SERVICE_UNIQUE_ID.to_string(), klog_cluster_route);
    }

    for (service_info_id, service_info) in scheduler_ctx.service_infos.iter() {
        let (spec_id, service_name) = get_spec_id_from_service_info_id(service_info_id);
        let selector = build_service_selector(service_info, service_name.as_str());

        if let Some(selector) = selector.as_ref() {
            if !spec_id.contains('@') {
                node_gateway_info.service_info.insert(
                    spec_id.clone(),
                    NodeGatewayServiceInfoEntry {
                        selector: selector.clone(),
                    },
                );
            }
        }

        if service_name == "www" {
            if spec_id.contains('@') {
                if let Ok(app_spec) = get_app_spec_by_spec_id(spec_id.as_str(), input_system_config)
                {
                    if let Some(expose_config) = app_spec.spec_config.expose_config.get("www") {
                        let guest_allowed =
                            app_guest_allowed(app_spec.app_instance_id(), input_system_config);
                        let app_entry = build_app_host_entry(
                            &app_spec,
                            service_info,
                            service_name.as_str(),
                            guest_allowed,
                        )
                        .or_else(|| {
                            if !is_non_sdk_container_app_service(&app_spec) {
                                return None;
                            }
                            let persisted_service_info =
                                load_persisted_service_info(spec_id.as_str(), input_system_config)?;
                            build_app_host_entry_from_persisted_service_info(
                                &app_spec,
                                &persisted_service_info,
                                service_name.as_str(),
                                guest_allowed,
                            )
                        });

                        if let Some(app_entry) = app_entry {
                            for host in
                                zone_gateway_settings.get_shortcut(app_spec.app_instance_id())
                            {
                                node_gateway_info
                                    .app_info
                                    .insert(host, NodeGatewayAppEntry::App(app_entry.clone()));
                            }
                            for host in expose_config.sub_hostname() {
                                node_gateway_info.app_info.insert(
                                    host.clone(),
                                    NodeGatewayAppEntry::App(app_entry.clone()),
                                );
                            }
                        }
                    }
                }
            } else if spec_id == "control-panel" {
                if let Some(selector) = selector.as_ref() {
                    let service_entry =
                        NodeGatewayAppEntry::Service(NodeGatewayAppServiceInfoEntry {
                            service_id: spec_id.clone(),
                            selector: selector.clone(),
                        });
                    // `homestation.<zone>` is HomeStation's own short host: like `www.<zone>`,
                    // the Desktop serves it and opens the zone's default feed at `/`.
                    for host in ["_", "www", "sys", "homestation"] {
                        node_gateway_info
                            .app_info
                            .entry(host.to_string())
                            .or_insert_with(|| service_entry.clone());
                    }
                }
            } else if spec_id == "aiworkspace" {
                // `aiws-<workspace id>.<zone>`: every Workspace's own origin (AI Workspace 内核架构改进 D21); the
                // gateway folds such hosts onto the `aiws` entry (boot_gateway.yaml get_app_info_from_req)
                if let Some(selector) = selector.as_ref() {
                    node_gateway_info.app_info.insert(
                        "aiws".to_string(),
                        NodeGatewayAppEntry::Service(NodeGatewayAppServiceInfoEntry {
                            service_id: spec_id.clone(),
                            selector: selector.clone(),
                        }),
                    );
                }
            } else if spec_id == NFS_SERVER_SERVICE_NAME {
                // `share.<zone>/s/{token}`: share links served by nfs-server (its own
                // origin, apart from the Desktop), see notepads/done/share-content-mgr-tech-design-todo.md.
                // `s3.<zone>`: the S3 compatible endpoint of application object buckets.
                if let Some(selector) = selector.as_ref() {
                    for host in NFS_SERVER_HOSTS {
                        node_gateway_info.app_info.insert(
                            host.to_string(),
                            NodeGatewayAppEntry::Service(NodeGatewayAppServiceInfoEntry {
                                service_id: spec_id.clone(),
                                selector: selector.clone(),
                            }),
                        );
                    }
                }
            }
        }
    }

    for web_app in get_web_app_list(input_system_config)? {
        let full_app_id = web_app.app_instance_id();
        let Some(expose_config) = web_app.spec_config.expose_config.get("www") else {
            continue;
        };
        let guest_allowed = app_guest_allowed(full_app_id, input_system_config);
        let Some(app_entry) = build_static_web_app_host_entry(&web_app, guest_allowed) else {
            continue;
        };

        for host in zone_gateway_settings.get_shortcut(full_app_id) {
            node_gateway_info
                .app_info
                .insert(host, NodeGatewayAppEntry::App(app_entry.clone()));
        }
        for host in expose_config.sub_hostname() {
            node_gateway_info
                .app_info
                .insert(host.clone(), NodeGatewayAppEntry::App(app_entry.clone()));
        }
    }

    for (path, value) in input_system_config {
        if !path.starts_with("users/") || !path.contains("/agents/") || !path.ends_with("/spec") {
            continue;
        }
        let agent_spec: AgentSpec = serde_json::from_str(value)?;
        agent_spec
            .validate()
            .map_err(|error| anyhow::anyhow!("invalid AgentSpec at {path}: {error}"))?;
        let target_id = agent_spec.binding.target_app_instance_id.to_string();
        let service_name = agent_spec.binding.service_name.as_str();
        let service_info_id = if service_name == "www" {
            target_id.clone()
        } else {
            format!("{target_id}:{service_name}")
        };
        let Some(service_info) = scheduler_ctx.service_infos.get(&service_info_id) else {
            continue;
        };
        let target_spec = get_app_spec_by_spec_id(&target_id, input_system_config)?;
        let guest_allowed = app_guest_allowed(target_spec.app_instance_id(), input_system_config);
        if let Some(entry) =
            build_app_host_entry(&target_spec, service_info, service_name, guest_allowed)
        {
            node_gateway_info.app_info.insert(
                agent_spec.agent_id.to_string(),
                NodeGatewayAppEntry::App(entry),
            );
        }
        if let Some(selector) = build_service_selector(service_info, service_name) {
            node_gateway_info.service_info.insert(
                agent_spec.agent_id.to_string(),
                NodeGatewayServiceInfoEntry { selector },
            );
        }
    }

    let system_config_selector =
        build_fixed_selector_from_oods(zone_config, SYSTEM_CONFIG_SERVICE_PORT);
    if !system_config_selector.is_empty() {
        node_gateway_info.service_info.insert(
            "system_config".to_string(),
            NodeGatewayServiceInfoEntry {
                selector: system_config_selector,
            },
        );
    }

    let control_panel_selector = node_gateway_info
        .service_info
        .get("control-panel")
        .map(|entry| entry.selector.clone())
        .filter(|selector| !selector.is_empty())
        .unwrap_or_else(|| {
            build_fixed_selector_from_oods(zone_config, CONTROL_PANEL_SERVICE_PORT)
        });
    if !control_panel_selector.is_empty() {
        node_gateway_info.service_info.insert(
            "control-panel".to_string(),
            NodeGatewayServiceInfoEntry {
                selector: control_panel_selector.clone(),
            },
        );

        if node_gateway_info.service_info.contains_key("msg-center") {
            node_gateway_info.app_info.insert("messagehub".into(), NodeGatewayAppEntry::Service(NodeGatewayAppServiceInfoEntry {
                service_id:"msg-center".into(), selector:control_panel_selector.clone(),
            }));
        }
        let control_panel_entry = NodeGatewayAppEntry::Service(NodeGatewayAppServiceInfoEntry {
            service_id: "control-panel".to_string(),
            selector: control_panel_selector,
        });
        node_gateway_info
            .app_info
            .insert("sys".to_string(), control_panel_entry.clone());
        node_gateway_info
            .app_info
            .entry("_".to_string())
            .or_insert_with(|| control_panel_entry.clone());
        node_gateway_info
            .app_info
            .entry("www".to_string())
            .or_insert_with(|| control_panel_entry.clone());
        node_gateway_info
            .app_info
            .entry("homestation".to_string())
            .or_insert(control_panel_entry);
    }

    Ok(node_gateway_info)
}

/// Gateway documents are rebuilt whenever a node changes, which is most rounds, and their
/// maps serialize in a different order each time. Only a change in content is worth info.
fn log_gateway_doc_write(
    input_system_config: &HashMap<String, String>,
    node_id: &str,
    key: &str,
    value: &str,
) {
    let unchanged = input_system_config.get(key).is_some_and(|current| {
        match (
            serde_json::from_str::<serde_json::Value>(current),
            serde_json::from_str::<serde_json::Value>(value),
        ) {
            (Ok(current), Ok(new)) => current == new,
            _ => false,
        }
    });
    if unchanged {
        debug!("rewrite {} for node {}, content unchanged", key, node_id);
    } else {
        info!("will update {} for node {}: {}", key, node_id, value);
    }
}

fn update_node_gateway_infos(
    changed_nodes: &HashSet<String>,
    scheduler_ctx: &NodeScheduler,
    device_list: &HashMap<String, DeviceInfo>,
    input_system_config: &HashMap<String, String>,
) -> Result<HashMap<String, KVAction>> {
    let boot_config = get_boot_config(input_system_config)?;
    let zone_config = boot_config.zone_document()?;
    let zone_host = zone_document_hostname(&zone_config);
    let endpoints = build_gateway_endpoints(&zone_config, scheduler_ctx, input_system_config)?;
    let stale_nodes = scheduler_ctx.nodes.keys().filter(|node_id| {
        !changed_nodes.contains(*node_id)
            && input_system_config
                .get(&format!("nodes/{node_id}/gateway_info"))
                .and_then(|raw| serde_json::from_str::<GatewayEndpoints>(raw).ok())
                .is_none_or(|current| current != endpoints)
    });

    let prefer_tcp_direct = dev_boot_lan_tcp_direct_enabled();
    let mut result = HashMap::new();
    for node_id in changed_nodes.iter().chain(stale_nodes) {
        let forward_plan = if prefer_tcp_direct {
            build_forward_plan_with_dev_tcp_direct(node_id, &zone_config, &zone_host, device_list)
        } else {
            build_forward_plan(node_id, &zone_config, &zone_host, device_list)
        };
        let info = NodeGatewayInfo {
            node_info: NodeGatewayNodeInfo {
                this_node_id: node_id.clone(),
                this_zone_host: zone_host.clone(),
                cross_zone_relay: cross_zone_relay_url(node_id, &zone_config, &zone_host, device_list),
            },
            endpoints: &endpoints,
            node_route_map: build_node_route_map(
                node_id,
                &zone_config,
                &zone_host,
                device_list,
                prefer_tcp_direct,
            ),
            routes: forward_plan.routes,
            trust_key: build_trust_keys(node_id, &boot_config, &zone_config, device_list),
        };
        let key = format!("nodes/{node_id}/gateway_info");
        let value = serde_json::to_string_pretty(&info)?;
        log_gateway_doc_write(input_system_config, node_id, &key, &value);
        result.insert(key, KVAction::Update(value));
    }

    Ok(result)
}

/// The SN API of a Zone that has an SN account, whatever its access mode: DNS-01 through the
/// SN and the self-cert report go there. Whether traffic is relayed is decided by the net_id.
fn node_sn_api_url(zone_sn: Option<&str>, ddns_sn_url: Option<&str>) -> Option<String> {
    zone_sn
        .map(|sn_host| format!("https://{}/kapi/sn", sn_host))
        .or_else(|| ddns_sn_url.map(str::to_string))
}

fn get_domain_hosting(
    input_system_config: &HashMap<String, String>,
    zone_config: &ZoneDocument,
) -> Result<Option<DomainHosting>> {
    let Some(raw) = input_system_config.get(DOMAIN_HOSTING_KEY) else {
        return Ok(None);
    };
    let hosting = DomainHosting::parse(raw).map_err(anyhow::Error::msg)?;
    let zone_hostname = zone_document_hostname(zone_config);
    if hosting.domain != zone_hostname {
        return Err(anyhow::anyhow!(
            "it is for {}, the Zone is {}",
            hosting.domain,
            zone_hostname
        ));
    }
    Ok(Some(hosting))
}

/// Sections of `nodes/<id>/gateway_config` that follow the Zone's domain hosting and its static web Apps.
const GATEWAY_CONFIG_SECTIONS: [&str; 4] = ["acme", "stacks", "self_cert_report", "servers"];

fn build_domain_gateway_config(
    node_id: &str,
    zone_config: &ZoneDocument,
    hosting: Option<&DomainHosting>,
    device_info: Option<&DeviceInfo>,
) -> Result<Value> {
    let ddns_sn_url = device_info.and_then(|d| d.device_doc.ddns_sn_url.as_deref());
    let sn_url = node_sn_api_url(zone_config.sn.as_deref(), ddns_sn_url);
    if sn_url.is_none() && hosting.is_none() {
        return Ok(json!({}));
    }
    let device_info =
        device_info.ok_or_else(|| anyhow::anyhow!("device info {} not found", node_id))?;
    let identity_paths = buckyos_api::device_identity_paths(&device_info.device_doc.id)
        .map_err(|err| anyhow::anyhow!("build device identity paths failed: {}", err))?;
    let key_path = identity_paths.authentication_private_key.display().to_string();
    let device_config_path = identity_paths.did_json.display().to_string();
    let zone_hostname = zone_document_hostname(zone_config);
    let hosts = [format!("*.{}", zone_hostname), zone_hostname];

    let mut config = json!({
        "stacks": {
            "zone_tls": {
                "bind": "[::]:443",
                "protocol": "tls",
                "hosts": hosts,
                // node_gateway speaks HTTP/2 too: browsers then share one connection
                // instead of running out of their 6 HTTP/1.1 connections per host.
                "alpn_protocols": ["h2", "http/1.1"],
                "hook_point": {
                    "main": {
                        "blocks": {
                            "default": {
                                "block": "return \"server node_gateway\";\n"
                            }
                        }
                    }
                }
            }
        }
    });

    let dns_provider = match hosting {
        Some(hosting) if !hosting.uses_acme() => None,
        Some(DomainHosting {
            mode: DomainHostingMode::DnsApi,
            credential_id: Some(credential_id),
            ..
        }) => {
            let credential_path = buckyos_api::identity_roots()
                .map_err(anyhow::Error::msg)?
                .security_root
                .join("dns_credentials")
                .join(format!("{credential_id}.json"));
            Some((
                "dns-api",
                json!({ "credential_path": credential_path.display().to_string() }),
            ))
        }
        _ => sn_url.as_ref().map(|sn_url| {
            (
                "sn-dns",
                json!({
                    "sn": sn_url,
                    "key_path": key_path,
                    "device_config_path": device_config_path
                }),
            )
        }),
    };
    if let Some((name, params)) = dns_provider {
        let acme_hosts = hosts.each_ref().map(|host| {
            json!({ "host": host, "challenge_type": "dns-01", "dns_provider": name })
        });
        config["acme"] = json!({ "dns_providers": { name: params }, "hosts": acme_hosts });
        if let Some(issuer) = hosting.and_then(|hosting| hosting.acme_issuer.as_deref()) {
            config["acme"]["issuer"] = json!(issuer);
        }
    }
    if let Some(sn_url) = sn_url {
        config["self_cert_report"] = json!({
            "sn": sn_url,
            "key_path": key_path,
            "device_config_path": device_config_path,
            "hosts": hosts
        });
    }
    Ok(config)
}

/// Nodes whose gateway_config no longer matches the Zone's domain hosting or its static web Apps.
fn nodes_with_stale_gateway_config<'a>(
    node_ids: impl Iterator<Item = &'a String>,
    input_system_config: &HashMap<String, String>,
) -> Result<HashSet<String>> {
    let zone_config = get_zone_config(input_system_config)?;
    let hosting = match get_domain_hosting(input_system_config, &zone_config) {
        Ok(hosting) => hosting,
        Err(err) => {
            error!("keep the gateway configs, {DOMAIN_HOSTING_KEY} is invalid: {err}");
            return Ok(HashSet::new());
        }
    };
    let web_app_servers = build_web_app_servers(input_system_config)?;
    let device_list = get_device_list(input_system_config)?;
    let mut stale = HashSet::new();
    for node_id in node_ids {
        let (Some(device_info), Some(current)) = (
            device_list.get(node_id),
            input_system_config.get(&format!("nodes/{node_id}/gateway_config")),
        ) else {
            continue;
        };
        let expected = build_node_gateway_config(
            node_id,
            &zone_config,
            hosting.as_ref(),
            Some(device_info),
            &web_app_servers,
        )?;
        let current: Value = serde_json::from_str(current).unwrap_or_default();
        if GATEWAY_CONFIG_SECTIONS
            .iter()
            .any(|section| current.get(section) != expected.get(section))
        {
            stale.insert(node_id.clone());
        }
    }
    Ok(stale)
}

fn build_node_gateway_config(
    node_id: &str,
    zone_config: &ZoneDocument,
    hosting: Option<&DomainHosting>,
    device_info: Option<&DeviceInfo>,
    web_app_servers: &HashMap<String, Value>,
) -> Result<Value> {
    let mut config = build_domain_gateway_config(node_id, zone_config, hosting, device_info)?;
    if !web_app_servers.is_empty() {
        config["servers"] = json!(web_app_servers);
    }
    Ok(config)
}

pub(crate) async fn update_node_gateway_config(
    need_update_gateway_node_list: &HashSet<String>,
    input_system_config: &HashMap<String, String>,
) -> Result<HashMap<String, KVAction>> {
    let zone_config = get_zone_config(input_system_config)?;
    let mut result = HashMap::new();
    let hosting = match get_domain_hosting(input_system_config, &zone_config) {
        Ok(hosting) => hosting,
        Err(err) => {
            error!("keep the gateway configs, {DOMAIN_HOSTING_KEY} is invalid: {err}");
            return Ok(result);
        }
    };
    let web_app_servers = build_web_app_servers(input_system_config)?;
    let device_list = get_device_list(input_system_config)?;

    for node_id in need_update_gateway_node_list.iter() {
        let node_gateway_json = build_node_gateway_config(
            node_id,
            &zone_config,
            hosting.as_ref(),
            device_list.get(node_id),
            &web_app_servers,
        )?;
        let node_gateway_config_str = serde_json::to_string_pretty(&node_gateway_json)?;
        let key = format!("nodes/{}/gateway_config", node_id);
        log_gateway_doc_write(input_system_config, node_id, &key, &node_gateway_config_str);
        result.insert(key, KVAction::Update(node_gateway_config_str));
    }

    Ok(result)
}

async fn update_rbac(
    input_config: &HashMap<String, String>,
    scheduler_ctx: &NodeScheduler,
) -> Result<HashMap<String, KVAction>> {
    let current_rbac_policy = input_config.get("system/rbac/policy");
    let mut rbac_policy = String::new();
    fn push_policy_line(policy: &mut String, line: String) {
        if !policy.is_empty() {
            policy.push('\n');
        }
        policy.push_str(line.as_str());
    }
    let mut agent_specs = Vec::new();
    let mut read_only_apps = BTreeSet::new();
    let mut paths = input_config.keys().collect::<Vec<_>>();
    paths.sort();
    for path in paths {
        let parts = path.split('/').collect::<Vec<_>>();
        if !matches!(parts.as_slice(), ["users", _, "agents", _, "spec"]) {
            continue;
        }
        let agent_spec: AgentSpec = serde_json::from_str(&input_config[path])?;
        agent_spec
            .validate()
            .map_err(|error| anyhow::anyhow!("invalid AgentSpec at {path}: {error}"))?;
        if agent_spec.agent_id.as_str() != parts[3]
            || agent_spec.binding.target_app_instance_id.owner_user_id() != parts[1]
        {
            return Err(anyhow::anyhow!("AgentSpec at {path} has inconsistent ownership"));
        }
        if agent_spec.permission_mode == AgentPermissionMode::ReadOnly {
            read_only_apps.insert(agent_spec.binding.target_app_instance_id.app_id().clone());
        }
        agent_specs.push(agent_spec);
    }

    let defined_user_groups: HashSet<&str> = input_config
        .keys()
        .filter_map(|key| key.strip_prefix(&format!("{USER_GROUPS_CONFIG_PREFIX}/")))
        .filter(|group_id| validate_user_group_id(group_id).is_ok())
        .collect();
    let mut user_ids = scheduler_ctx.users.keys().collect::<Vec<_>>();
    user_ids.sort();
    for user_id in user_ids {
        let user_item = &scheduler_ctx.users[user_id];
        if user_id == "root" {
            continue;
        }
        match user_item.user_type {
            ApiUserType::Admin => {
                debug!("add admin rbac policy for user {}", user_id);
                push_policy_line(&mut rbac_policy, format!("g, {}, admin", user_id));
                push_policy_line(&mut rbac_policy, format!("g, su_{}, su_admin", user_id));
            }
            ApiUserType::User => {
                debug!("add users rbac policy for user {}", user_id);
                push_policy_line(&mut rbac_policy, format!("g, {}, users", user_id));
                push_policy_line(&mut rbac_policy, format!("g, su_{}, su_users", user_id));
            }
            ApiUserType::Limited => {
                debug!("add limited rbac policy for user {}", user_id);
                push_policy_line(&mut rbac_policy, format!("g, {}, limited", user_id));
            }
            ApiUserType::Root => {
                continue;
            }
        }
        let mut groups = user_item.groups.iter().collect::<Vec<_>>();
        groups.sort();
        groups.dedup();
        for group_id in groups {
            if defined_user_groups.contains(group_id.as_str()) {
                push_policy_line(
                    &mut rbac_policy,
                    format!("g, {}, {}{}", user_id, USER_GROUP_REF_PREFIX, group_id),
                );
            } else {
                warn!("user {} refers to undefined user group `{}`", user_id, group_id);
            }
        }
    }

    let mut node_ids = scheduler_ctx.nodes.keys().collect::<Vec<_>>();
    node_ids.sort();
    for node_id in node_ids {
        match scheduler_ctx.nodes[node_id].node_type {
            NodeType::OOD => {
                push_policy_line(&mut rbac_policy, format!("g, {}, ood", node_id));
            }
            NodeType::Server => {
                push_policy_line(&mut rbac_policy, format!("g, {}, node", node_id));
            }
            _ => {
                continue;
            }
        }
    }

    let mut spec_ids = scheduler_ctx.specs.keys().collect::<Vec<_>>();
    spec_ids.sort();
    for spec_id in spec_ids {
        let service_spec = &scheduler_ctx.specs[spec_id];
        match service_spec.spec_type {
            ServiceSpecType::App => {
                if !read_only_apps
                    .iter()
                    .any(|app_id| app_id.as_str() == service_spec.app_id)
                {
                    push_policy_line(
                        &mut rbac_policy,
                        format!("g, app:{}, app", service_spec.app_id),
                    );
                }
            }
            ServiceSpecType::Service => {
                push_policy_line(
                    &mut rbac_policy,
                    format!("g, system:{}, system", service_spec.app_id),
                );
            }
            ServiceSpecType::Kernel => {
                push_policy_line(
                    &mut rbac_policy,
                    format!("g, system:{}, kernel", service_spec.app_id),
                );
            }
        }
    }

    // A static web app has no service spec but acts as its app all the same
    // (its own settings, uploads and buckets).
    match get_web_app_list(input_config) {
        Ok(web_apps) => {
            let mut lines = web_apps
                .iter()
                .filter(|app| !read_only_apps.iter().any(|id| id.as_str() == app.app_id().as_str()))
                .map(|app| format!("g, app:{}, app", app.app_id().as_str()))
                .collect::<Vec<_>>();
            lines.sort();
            lines.dedup();
            for line in lines {
                if !rbac_policy.lines().any(|l| l == line) {
                    push_policy_line(&mut rbac_policy, line);
                }
            }
        }
        Err(error) => warn!("web apps left out of the app group: {error}"),
    }

    for agent_spec in &agent_specs {
        let runtime_app_id = agent_spec.binding.target_app_instance_id.app_id();
        let runtime_subject = format!("app:{runtime_app_id}");
        let agent_subject = agent_spec.agent_did.to_string();
        let runtime_read_only = read_only_apps.contains(runtime_app_id);
        if runtime_read_only {
            push_policy_line(
                &mut rbac_policy,
                format!("g, {runtime_subject}, agent_read_only"),
            );
        } else {
            for role in ["agent_read_write", "agent_runtime", "agent"] {
                push_policy_line(
                    &mut rbac_policy,
                    format!("g, {runtime_subject}, {role}"),
                );
            }
        }
        if agent_spec.permission_mode == AgentPermissionMode::ReadWrite {
            push_policy_line(&mut rbac_policy, format!("g, {agent_subject}, agent"));
        }
        let owner = rbac_literal(agent_spec.binding.target_app_instance_id.owner_user_id());
        let agent_id = rbac_literal(agent_spec.agent_id.as_str());
        let app_instance_id =
            rbac_literal(&agent_spec.binding.target_app_instance_id.to_string());
        let mailbox = MailboxAddress::new(agent_spec.agent_did.clone(), None)
            .map_err(anyhow::Error::msg)?;
        let owner_contacts = MailboxAddress::new(agent_spec.agent_doc.owner.clone(), None)
            .map_err(anyhow::Error::msg)?.contacts_resource();
        let agent_host = rbac_literal(&agent_spec.agent_did.to_host_name());
        for resource in [format!("obj://{agent_host}"), format!("obj://{agent_host}/*")] {
            push_policy_line(
                &mut rbac_policy,
                format!("p, {owner}, {resource},read|list|query|subscribe,allow"),
            );
        }
        for subject in [&runtime_subject, &agent_subject] {
            let contact_actions = if agent_spec.permission_mode == AgentPermissionMode::ReadWrite
                && (subject != &runtime_subject || !runtime_read_only)
            {
                "read|write"
            } else {
                "read"
            };
            push_policy_line(
                &mut rbac_policy,
                format!("p, {subject}, {},{contact_actions},allow", rbac_literal(&owner_contacts)),
            );
            for key in ["settings", "profile", "spec", "info"] {
                push_policy_line(
                    &mut rbac_policy,
                    format!(
                        "p, {subject}, obj://config/users/{owner}/agents/{agent_id}/{key},read,allow"
                    ),
                );
            }
            for resource in [
                format!("obj://config/users/{owner}/agents/{agent_id}/info"),
                format!(
                    "obj://config/users/{owner}/apps/{}/info",
                    rbac_literal(runtime_app_id.as_str())
                ),
                format!("obj://config/services/{app_instance_id}/instances/{{node}}"),
            ] {
                push_policy_line(
                    &mut rbac_policy,
                    format!("p, {subject}, {resource},write,allow"),
                );
            }
            push_policy_line(
                &mut rbac_policy,
                format!(
                    "p, {subject}, {},read|write,allow",
                    rbac_literal(&mailbox.owner_resource())
                ),
            );
            push_policy_line(
                &mut rbac_policy,
                format!(
                    "p, {subject}, {}/*,read|write,allow",
                    rbac_literal(&mailbox.owner_resource())
                ),
            );
            for resource in [format!("obj://{agent_host}"), format!("obj://{agent_host}/*")] {
                push_policy_line(&mut rbac_policy, format!("p, {subject}, {resource},all,allow"));
            }
            for kind in [MailboxKind::Inbox, MailboxKind::Sent, MailboxKind::RequestBox] {
                let resource = rbac_literal(&mailbox.resource(kind));
                for resource in [resource.clone(), format!("{resource}/*")] {
                    push_policy_line(
                        &mut rbac_policy,
                        format!("p, {subject}, {resource},read|write,allow"),
                    );
                }
            }
        }
    }
    for line in crate::executor_auth::executor_rbac_lines(input_config) {
        push_policy_line(&mut rbac_policy, line);
    }
    for app_id in read_only_apps {
        push_policy_line(
            &mut rbac_policy,
            format!("p, app:{app_id}, obj://*,all,deny"),
        );
    }

    let mut result = HashMap::new();
    if current_rbac_policy.is_some() {
        let current_rbac_policy = current_rbac_policy.unwrap();
        if *current_rbac_policy == rbac_policy {
            return Ok(HashMap::new());
        }
    }

    info!("will update system/rbac/policy => {}", &rbac_policy);
    result.insert(
        "system/rbac/policy".to_string(),
        KVAction::Update(rbac_policy),
    );

    Ok(result)
}

#[cfg(test)]
pub(crate) async fn update_rbac_for_test(
    input_config: &HashMap<String, String>,
) -> HashMap<String, KVAction> {
    update_rbac(input_config, &NodeScheduler::new_empty(1))
        .await
        .unwrap()
}

/// Held by tests that install the process-wide RBAC enforcer and then check
/// against it, so parallel tests do not swap the policy under each other.
#[cfg(test)]
pub(crate) static RBAC_ENFORCER_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
#[path = "system_config_agent_node_gateway_tests.rs"]
mod node_gateway_tests;

#[cfg(test)]
mod user_type_rbac_tests {
    use super::*;

    fn settings(user_id: &str, user_type: &str, groups: &[&str]) -> String {
        json!({
            "user_id": user_id,
            "type": user_type,
            "password": "",
            "state": "active",
            "res_pool_id": "default",
            "groups": groups,
        })
        .to_string()
    }

    #[tokio::test]
    async fn user_types_and_system_groups_become_rbac_groups() {
        let mut input = HashMap::new();
        for (user_id, user_type, groups) in [
            ("root", "root", vec![]),
            ("alice", "admin", vec!["staff"]),
            ("bob", "user", vec![]),
            ("carol", "limited", vec!["customer", "ghost"]),
            ("dave", "guest", vec!["customer"]),
        ] {
            input.insert(
                format!("users/{user_id}/settings"),
                settings(user_id, user_type, &groups),
            );
        }
        for group_id in ["customer", "staff"] {
            input.insert(
                format!("{USER_GROUPS_CONFIG_PREFIX}/{group_id}"),
                json!({"group_id": group_id, "name": group_id, "updated_by": "alice", "created_at": 1, "updated_at": 1}).to_string(),
            );
        }
        let (scheduler, _) = create_scheduler_by_system_config(&input).unwrap();
        assert!(!scheduler.users.contains_key("dave"));
        let actions = update_rbac(&input, &scheduler).await.unwrap();
        let Some(KVAction::Update(policy)) = actions.get("system/rbac/policy") else {
            panic!("RBAC policy should be generated");
        };
        for line in [
            "g, alice, admin",
            "g, alice, group:staff",
            "g, bob, users",
            "g, carol, limited",
            "g, carol, group:customer",
            "g, su_bob, su_users",
        ] {
            assert!(policy.lines().any(|l| l == line), "{line}");
        }
        assert!(!policy.contains("ghost"));
        assert!(!policy.contains("dave"));
        assert!(!policy.lines().any(|l| l.starts_with("g, root,")));
        assert!(!policy.lines().any(|l| l.starts_with("p,") && l.contains("group:")));
        assert!(!policy.lines().any(|l| l.starts_with("p, su_")));

        // PRE-01: a User's sudo session cannot rewrite its own settings or doc.
        let _rbac = RBAC_ENFORCER_TEST_LOCK.lock().await;
        let config = buckyos_api::build_current_rbac_config(Some(policy));
        rbac::create_enforcer(&config.model, &config.policy)
            .await
            .unwrap();
        let sudo = || Some(rbac::SudoMode::Sudo("su_bob".to_string()));
        for key in ["settings", "doc"] {
            let resource = format!("obj://config/users/bob/{key}");
            assert!(!rbac::enforce("bob", "system:control-panel", &resource, "write", sudo()).await, "{key}");
        }
        assert!(
            rbac::enforce(
                "bob",
                "system:control-panel",
                "obj://config/users/bob/profile",
                "write",
                sudo()
            )
            .await
        );
    }
}

#[cfg(test)]
#[path = "system_config_agent_klog_tests.rs"]
mod klog_tests;

#[cfg(test)]
#[path = "system_config_agent_agent_rbac_tests.rs"]
mod agent_rbac_tests;

const SNAPSHOT_KEY: &str = "system/scheduler/snapshot";

fn collect_tx_action_keys(tx_actions: &HashMap<String, KVAction>) -> Vec<String> {
    let mut keys = tx_actions.keys().cloned().collect::<Vec<_>>();
    keys.sort();
    keys
}

async fn load_scheduler_input_config(
    client: &SystemConfigClient,
    initial: Option<&HashMap<String, String>>,
) -> Result<HashMap<String, String>> {
    let mut input: HashMap<String, String> =
        serde_json::from_value(client.dump_configs_for_scheduler().await?)?;
    if let Some(initial) = initial {
        input.extend(initial.clone());
    }
    validate_beta22_app_state(&input)?;
    Ok(input)
}

fn validate_beta22_app_state(input: &HashMap<String, String>) -> Result<()> {
    let registry_raw = input.get(APP_REGISTRY_KEY).ok_or_else(|| {
        anyhow::anyhow!(
            "beta 2.2 requires an initialized system/app_registry; rebuild SystemConfig from empty state"
        )
    })?;
    let registry: AppRegistry = serde_json::from_str(registry_raw)?;
    let mut reserved = BTreeSet::from([
        "_".to_string(),
        "www".to_string(),
        "sys".to_string(),
        "jump".to_string(),
        "homestation".to_string(),
        "messagehub".to_string(),
        "share".to_string(),
        "s3".to_string(),
        // every AI Workspace's own origin folds onto this entry (`aiws-<id>.<zone>`)
        "aiws".to_string(),
    ]);
    if let Some(raw) = input.get(buckyos_api::ZONE_GATEWAY_SETTINGS_KEY) {
        let settings = ZoneGatewaySettings::parse(raw).map_err(anyhow::Error::msg)?;
        reserved.extend(settings.shortcuts.keys().cloned());
    }
    registry.validate(&reserved).map_err(anyhow::Error::msg)?;
    ProductProfile::from_system_config(input).map_err(|error| {
        anyhow::anyhow!(
            "{PRODUCT_PROFILE_KEY} is unreadable, waiting for control-panel to republish it: {error}"
        )
    })?;

    for (path, raw) in input {
        let parts = path.split('/').collect::<Vec<_>>();
        if matches!(parts.as_slice(), ["users", _, "apps", _, "spec"]) {
            let spec: AppServiceSpec = serde_json::from_str(raw)?;
            let owner = parts[1];
            let app_id = AppId::parse(parts[3]).map_err(anyhow::Error::msg)?;
            if spec.owner_user_id != owner
                || spec.app_id() != &app_id
                || spec.app_instance_id.owner_user_id() != owner
            {
                return Err(anyhow::anyhow!("invalid AppSpec identity at `{path}`"));
            }
            let app_allocation = registry.apps.get(&app_id).ok_or_else(|| {
                anyhow::anyhow!("AppSpec `{path}` has no AppRegistry app allocation")
            })?;
            let instance_allocation =
                registry
                    .instances
                    .get(&spec.app_instance_id)
                    .ok_or_else(|| {
                        anyhow::anyhow!("AppSpec `{path}` has no AppRegistry instance allocation")
                    })?;
            if app_allocation.app_did != spec.app_did
                || app_allocation.app_name != spec.app_name
                || instance_allocation.app_host_name != spec.app_host_name
                || instance_allocation.app_index != spec.app_index
            {
                return Err(anyhow::anyhow!(
                    "AppSpec `{path}` contains stale scheduler allocation projections"
                ));
            }
        } else if matches!(parts.as_slice(), ["users", _, "agents", _, "spec"]) {
            let spec: AgentSpec = serde_json::from_str(raw)?;
            spec.validate().map_err(anyhow::Error::msg)?;
            if spec.agent_id.as_str() != parts[3] {
                return Err(anyhow::anyhow!("invalid AgentSpec key at `{path}`"));
            }
        } else if matches!(parts.as_slice(), ["nodes", _, "config"]) {
            let node_config: NodeConfig = serde_json::from_str(raw)?;
            for (app_instance_id, config) in &node_config.apps {
                if app_instance_id != &config.node_execution_spec.app_instance_id {
                    return Err(anyhow::anyhow!(
                        "NodeConfig `{path}` App map key does not equal AppInstanceId"
                    ));
                }
                config
                    .node_execution_spec
                    .validate_against(&config.deployment)
                    .map_err(anyhow::Error::msg)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod app_lifecycle_tests {
    use super::*;
    use buckyos_api::{
        AppDataDisposition, AppDoc, AppRemovalRequest, AppServiceInstanceConfig,
        DeploymentIdentity, MountPointConfig, ServiceInstanceState, ServiceSpecConfig, SubPkgDesc,
    };
    use name_lib::{DeviceDocument, DID};
    use ndn_lib::NamedObject;

    pub(crate) fn app_spec() -> AppServiceSpec {
        let owner = DID::new("bns", "alice");
        let app_doc = AppDoc::builder(AppType::AppService, "notes", "0.1.2", "alice", &owner)
            .amd64_docker_image(
                SubPkgDesc::new("all.image.notes.alice.bns.did#0.1.2")
                    .package_meta_object_id(ndn_lib::ObjId::new_by_raw("pkg".into(), vec![1; 32]))
                    .docker_image_name("notes:0.1.2"),
            )
            .build()
            .unwrap();
        let app_instance_id =
            AppInstanceId::new(AppId::from_app_did(app_doc.app_did()).unwrap(), "alice").unwrap();
        let mut spec_config = ServiceSpecConfig::default();
        spec_config.data_mount_point.insert(
            "/data".into(),
            MountPointConfig {
                target_path: "cyfs:///home/alice/.local/share/notes".into(),
                access: "read_write".into(),
            },
        );
        AppServiceSpec {
            app_instance_id: app_instance_id.clone(),
            app_did: app_doc.app_did().clone(),
            deployment: DeploymentIdentity {
                app_instance_id,
                task_id: "install-1".into(),
                app_doc_object_id: app_doc.gen_obj_id().0,
                spec_generation: 1,
                pikg_digest: Some("digest-1".into()),
            },
            app_doc,
            app_name: "notes".into(),
            app_host_name: "notes-alice".into(),
            app_index: 11,
            owner_user_id: "alice".into(),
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

    #[tokio::test]
    async fn static_web_apps_act_as_their_app_in_rbac() {
        let mut spec = app_spec();
        spec.app_doc.selector_type = SelectorType::Static;
        let input = HashMap::from([(
            buckyos_api::user_app_spec_key("alice", spec.app_id()),
            serde_json::to_string(&spec).unwrap(),
        )]);
        let actions = update_rbac_for_test(&input).await;
        let Some(KVAction::Update(policy)) = actions.get("system/rbac/policy") else {
            panic!("RBAC policy should be generated");
        };
        let line = format!("g, app:{}, app", spec.app_id().as_str());
        assert_eq!(policy.lines().filter(|l| *l == line).count(), 1, "{policy}");
    }

    fn input_with_instance(
        spec: &AppServiceSpec,
        target_state: ServiceInstanceState,
    ) -> HashMap<String, String> {
        let mut config = AppServiceInstanceConfig::new("node1", spec).unwrap();
        config.target_state = target_state;
        config.service_ports_config.insert("www".into(), 23111);
        let mut device = DeviceInfo::from_device_doc(&DeviceDocument::new(
            "node1",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
        ));
        device.arch = "amd64".into();
        HashMap::from([
            (
                "devices/node1/info".into(),
                serde_json::to_string(&device).unwrap(),
            ),
            (
                buckyos_api::user_app_spec_key("alice", spec.app_id()),
                serde_json::to_string(spec).unwrap(),
            ),
            (
                "nodes/node1/config".into(),
                json!({
                    "node_id": "node1", "node_did": device.id,
                    "kernel": {}, "frame_services": {}, "state": buckyos_api::NodeState::Running,
                    "apps": {spec.app_instance_id.to_string(): config},
                })
                .to_string(),
            ),
        ])
    }

    fn apply_node_actions(input: &mut HashMap<String, String>, actions: HashMap<String, KVAction>) {
        for (key, action) in actions {
            let KVAction::SetByJsonPath(paths) = action else {
                panic!("unexpected action")
            };
            let mut config: Value = serde_json::from_str(&input[&key]).unwrap();
            for (path, value) in paths {
                assert!(
                    config.pointer(&path).is_some() || path.ends_with("/removal"),
                    "existing node allocation"
                );
                buckyos_kit::set_json_by_path(&mut config, &path, value.as_ref());
            }
            input.insert(key, config.to_string());
        }
    }

    /// In a product without containers, the zone owner's Agent whose default
    /// runtime is the node's host runtime: no container is needed,
    /// it is pinned to that node and its instance runs natively; switching
    /// the default back to the container flips the instance in place.
    #[test]
    fn an_owner_agent_on_its_host_runtime_runs_natively() {
        use buckyos_api::{AgentRuntimeSettings, AgentRuntimeTarget, AgentSettings, AppRunMode};
        for node_has_containers in [true, false] {
            let owner = DID::new("bns", "alice");
            let app_doc = AppDoc::builder(AppType::Agent, "jarvis", "0.7.0", "alice", &owner)
                .app_did(DID::from_str("did:web:jarvis.test.buckyos.io").unwrap())
                .agent_pkg(
                    SubPkgDesc::new("agent.jarvis.test.buckyos.io#0.7.0")
                        .package_meta_object_id(ndn_lib::ObjId::new_by_raw("pkg".into(), vec![2; 32])),
                )
                .build()
                .unwrap();
            let app_instance_id =
                AppInstanceId::new(AppId::from_app_did(app_doc.app_did()).unwrap(), "alice").unwrap();
            let spec = AppServiceSpec {
                app_instance_id: app_instance_id.clone(),
                app_did: app_doc.app_did().clone(),
                deployment: DeploymentIdentity {
                    app_instance_id: app_instance_id.clone(),
                    task_id: "agent-1".into(),
                    app_doc_object_id: app_doc.gen_obj_id().0,
                    spec_generation: 1,
                    pikg_digest: None,
                },
                app_doc,
                app_name: "jarvis".into(),
                app_host_name: "jarvis".into(),
                app_index: 12,
                owner_user_id: "alice".into(),
                permission: Vec::new(),
                selected_components: Vec::new(),
                packages: Vec::new(),
                enable: true,
                expected_instance_count: 1,
                state: ServiceState::New,
                spec_config: ServiceSpecConfig::default(),
                model: None,
            };
            let mut doc = DeviceDocument::new("node1", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into());
            doc.support_container = node_has_containers;
            let mut device = DeviceInfo::from_device_doc(&doc);
            device.arch = "amd64".into();
            let agent_id = buckyos_api::AgentId::parse(spec.app_id().as_str()).unwrap();
            let settings = |default: Option<&str>| AgentSettings {
                runtimes: std::collections::BTreeMap::from([(
                    "host".to_string(),
                    AgentRuntimeSettings {
                        enabled: true,
                        target: AgentRuntimeTarget::Node { node_id: "node1".into(), node_did: device.id.to_string() },
                    },
                )]),
                default_runtime_id: default.map(str::to_string),
                ..AgentSettings::default()
            };
            let mut input = HashMap::from([
                ("devices/node1/info".to_string(), serde_json::to_string(&device).unwrap()),
                (buckyos_api::user_app_spec_key("alice", spec.app_id()), serde_json::to_string(&spec).unwrap()),
                (buckyos_api::ZONE_OWNER_USER_ID_KEY.to_string(), json!("alice").to_string()),
                (buckyos_api::PRODUCT_PROFILE_KEY.to_string(), include_str!("../../../product/lite.json").to_string()),
                (
                    buckyos_api::agent_settings_key("alice", &agent_id),
                    serde_json::to_string(&settings(Some("host"))).unwrap(),
                ),
                (
                    buckyos_api::node_settings_key("node1"),
                    json!({"executor": {"enabled": true, "owner_agents": {"enabled": true, "workdir_roots": ["/home/alice"]}}}).to_string(),
                ),
                (
                    "nodes/node1/config".to_string(),
                    json!({"node_id": "node1", "node_did": device.id, "kernel": {}, "frame_services": {},
                           "state": buckyos_api::NodeState::Running, "apps": {}})
                    .to_string(),
                ),
            ]);
            let (mut scheduler, devices) = create_scheduler_by_system_config(&input).unwrap();
            let agent_spec = scheduler.get_service_spec(&app_instance_id.to_string()).unwrap().clone();
            assert!(!agent_spec.need_container, "containers={node_has_containers}");
            assert_eq!(agent_spec.node_affinity.as_deref(), Some("node:node1"));
            let actions = scheduler.schedule(None).unwrap();
            let instance = actions
                .iter()
                .find_map(|a| match a {
                    SchedulerAction::InstanceReplica(i) => Some(i.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no placement (containers={node_has_containers}): {actions:?}"));
            assert_eq!(instance.node_id, "node1");
            let node_actions = instance_app_service(&instance, &devices, &input).unwrap();
            let Some(KVAction::SetByJsonPath(paths)) = node_actions.get("nodes/node1/config") else {
                panic!("no node config action")
            };
            let mut config: Value = serde_json::from_str(&input["nodes/node1/config"]).unwrap();
            config["apps"][app_instance_id.to_string()] = paths[&format!("/apps/{app_instance_id}")].clone().unwrap();
            input.insert("nodes/node1/config".into(), config.to_string());
            let node: NodeConfig = serde_json::from_str(&input["nodes/node1/config"]).unwrap();
            assert_eq!(node.apps[&app_instance_id].run_mode, AppRunMode::Native);
            assert!(reconcile_app_instance_specs(&input).unwrap().0.is_empty(), "stable");

            // The owner makes the container the default again.
            input.insert(
                buckyos_api::agent_settings_key("alice", &agent_id),
                serde_json::to_string(&settings(None)).unwrap(),
            );
            let (scheduler, _) = create_scheduler_by_system_config(&input).unwrap();
            let agent_spec = scheduler.get_service_spec(&app_instance_id.to_string()).unwrap();
            assert!(agent_spec.need_container && agent_spec.node_affinity.is_none());
            let (actions, nodes) = reconcile_app_instance_specs(&input).unwrap();
            assert!(nodes.contains("node1"));
            apply_node_actions(&mut input, actions);
            let node: NodeConfig = serde_json::from_str(&input["nodes/node1/config"]).unwrap();
            assert_eq!(node.apps[&app_instance_id].run_mode, AppRunMode::Container);
        }
    }

    /// An App with a script package needs no container: on a node with a
    /// container runtime its instance runs in a container, on one without
    /// natively, and it keeps that run mode once placed.
    #[test]
    fn a_script_app_runs_in_a_container_where_its_node_has_one_else_natively() {
        use buckyos_api::AppRunMode;
        for node_has_containers in [true, false] {
            let mut spec = app_spec();
            let owner = DID::new("bns", "alice");
            spec.app_doc = AppDoc::builder(AppType::AppService, "notes", "0.1.2", "alice", &owner)
                .script_pkg(
                    SubPkgDesc::new("all.script.notes.alice.bns.did#0.1.2")
                        .package_meta_object_id(ndn_lib::ObjId::new_by_raw("pkg".into(), vec![3; 32])),
                )
                .service_port("www", 3000)
                .build()
                .unwrap();
            assert_eq!(spec.app_doc.app_did(), &spec.app_did);
            spec.deployment.app_doc_object_id = spec.app_doc.gen_obj_id().0;
            spec.state = ServiceState::New;
            let mut doc = DeviceDocument::new("node1", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into());
            doc.support_container = node_has_containers;
            let mut device = DeviceInfo::from_device_doc(&doc);
            device.arch = "amd64".into();
            let mut input = HashMap::from([
                ("devices/node1/info".to_string(), serde_json::to_string(&device).unwrap()),
                (buckyos_api::user_app_spec_key("alice", spec.app_id()), serde_json::to_string(&spec).unwrap()),
                (
                    "nodes/node1/config".to_string(),
                    json!({"node_id": "node1", "node_did": device.id, "kernel": {}, "frame_services": {},
                           "state": buckyos_api::NodeState::Running, "apps": {}})
                    .to_string(),
                ),
            ]);
            let (mut scheduler, devices) = create_scheduler_by_system_config(&input).unwrap();
            let app_id = spec.app_instance_id.to_string();
            assert!(!scheduler.get_service_spec(&app_id).unwrap().need_container);
            let actions = scheduler.schedule(None).unwrap();
            let instance = actions
                .iter()
                .find_map(|a| match a {
                    SchedulerAction::InstanceReplica(i) => Some(i.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no placement (containers={node_has_containers}): {actions:?}"));
            assert_eq!(instance.node_id, "node1");
            let node_actions = instance_app_service(&instance, &devices, &input).unwrap();
            let Some(KVAction::SetByJsonPath(paths)) = node_actions.get("nodes/node1/config") else {
                panic!("no node config action")
            };
            let mut config: Value = serde_json::from_str(&input["nodes/node1/config"]).unwrap();
            config["apps"][&app_id] = paths[&format!("/apps/{app_id}")].clone().unwrap();
            input.insert("nodes/node1/config".into(), config.to_string());
            let node: NodeConfig = serde_json::from_str(&input["nodes/node1/config"]).unwrap();
            let expected = if node_has_containers {
                AppRunMode::Container
            } else {
                AppRunMode::Native
            };
            assert_eq!(node.apps[&spec.app_instance_id].run_mode, expected);
            assert!(reconcile_app_instance_specs(&input).unwrap().0.is_empty(), "stable");
        }
    }

    #[test]
    fn stop_start_and_retained_uninstall_reinstall_reuse_node_and_volume() {
        for reinstall in [false, true] {
            let mut spec = app_spec();
            let mut input = input_with_instance(&spec, ServiceInstanceState::Started);
            let original: NodeConfig = serde_json::from_str(&input["nodes/node1/config"]).unwrap();
            spec.state = ServiceState::Stopped;
            let spec_key = buckyos_api::user_app_spec_key("alice", spec.app_id());
            input.insert(spec_key.clone(), serde_json::to_string(&spec).unwrap());
            let (mut scheduler, _) = create_scheduler_by_system_config(&input).unwrap();
            let actions = scheduler.schedule_spec_change().unwrap();
            assert_eq!(actions.len(), 1);
            let SchedulerAction::UpdateInstance(_, instance) = &actions[0] else {
                panic!("stop action missing")
            };
            apply_node_actions(&mut input, update_app_service_instance(instance).unwrap());

            if reinstall {
                spec.state = ServiceState::Deleted;
                input.insert(spec_key.clone(), serde_json::to_string(&spec).unwrap());
                let (mut scheduler, _) = create_scheduler_by_system_config(&input).unwrap();
                let replica = scheduler.replica_instances.values().next().unwrap().clone();
                let actions = scheduler.schedule_spec_change().unwrap();
                assert!(actions
                    .iter()
                    .any(|action| matches!(action, SchedulerAction::RemoveInstance(..))));
                let removal = AppRemovalRequest {
                    task_id: "uninstall-1".into(),
                    data_disposition: AppDataDisposition::Delete,
                    requested_at: 7,
                };
                apply_node_actions(
                    &mut input,
                    uninstance_app_service(&replica, Some(&removal)).unwrap(),
                );
                let removed: NodeConfig =
                    serde_json::from_str(&input["nodes/node1/config"]).unwrap();
                let removed = &removed.apps[&spec.app_instance_id];
                assert_eq!(removed.target_state, ServiceInstanceState::Stopped);
                assert_eq!(removed.removal.as_ref(), Some(&removal));
                spec.deployment.spec_generation += 1;
                spec.deployment.task_id = "install-2".into();
            }
            spec.state = if reinstall {
                ServiceState::New
            } else {
                ServiceState::Running
            };
            input.insert(spec_key, serde_json::to_string(&spec).unwrap());
            let (mut scheduler, devices) = create_scheduler_by_system_config(&input).unwrap();
            let last_snapshot = scheduler.clone();
            let actions = scheduler.schedule(Some(&last_snapshot)).unwrap();
            let instances: Vec<_> = actions
                .iter()
                .filter_map(|action| match action {
                    SchedulerAction::InstanceReplica(instance) => Some(instance),
                    _ => None,
                })
                .collect();
            assert_eq!(instances.len(), 1);
            assert_eq!(instances[0].node_id, "node1");
            assert_eq!(instances[0].last_update_time, 0);
            let node_actions = instance_app_service(instances[0], &devices, &input).unwrap();
            apply_node_actions(&mut input, node_actions);
            let restored: NodeConfig = serde_json::from_str(&input["nodes/node1/config"]).unwrap();
            assert_eq!(restored.apps.len(), 1);
            let restored = &restored.apps[&spec.app_instance_id];
            let original = &original.apps[&spec.app_instance_id];
            assert_eq!(restored.target_state, ServiceInstanceState::Started);
            assert!(restored.removal.is_none(), "a reinstall drops the removal request");
            assert_eq!(restored.service_ports_config, original.service_ports_config);
            assert_eq!(
                restored.node_execution_spec.service_spec_config,
                original.node_execution_spec.service_spec_config
            );
            assert_eq!(
                restored.node_execution_spec.app_index,
                original.node_execution_spec.app_index
            );
            assert_eq!(restored.deployment, spec.deployment);
            assert_eq!(scheduler.replica_instances.len(), 1);
            assert!(scheduler.schedule_spec_change().unwrap().is_empty());
        }
    }

    #[test]
    fn reports_preserve_node_targets_and_ports_and_do_not_create_placements() {
        let spec = app_spec();
        for target in [ServiceInstanceState::Started, ServiceInstanceState::Stopped] {
            for reported in [ServiceInstanceState::Started, ServiceInstanceState::Stopped] {
                let mut input = input_with_instance(&spec, target.clone());
                input.insert(format!("services/{}/instances/node1", spec.app_instance_id), json!({
                    "node_id": "node1", "node_did": "did:bns:node1", "state": reported,
                    "service_ports": {"www": 80}, "last_update_time": 123, "start_time": 1, "pid": 1,
                    "instance_epoch": "test", "node_session_id": "test", "observed_at": 123,
                    "expires_at": 200, "health": buckyos_api::DeploymentHealth::Healthy,
                }).to_string());
                let (scheduler, _) = create_scheduler_by_system_config(&input).unwrap();
                let instance = scheduler.replica_instances.values().next().unwrap();
                assert_eq!(instance.state, InstanceState::from(target.clone()));
                assert_eq!(instance.service_ports["www"], 23111);
                assert_eq!(
                    instance.last_update_time,
                    if reported == ServiceInstanceState::Started {
                        123
                    } else {
                        0
                    }
                );
                input.remove("nodes/node1/config");
                let (scheduler, _) = create_scheduler_by_system_config(&input).unwrap();
                assert!(scheduler.replica_instances.is_empty());
            }
        }
    }
}

#[cfg(test)]
mod beta22_state_tests {
    use super::*;
    use buckyos_api::AppAvailabilityGroupRule;

    #[test]
    fn missing_registry_fails_closed() {
        let error = validate_beta22_app_state(&HashMap::new()).unwrap_err();
        assert!(error
            .to_string()
            .contains("rebuild SystemConfig from empty state"));
    }

    #[test]
    fn an_unreadable_product_skips_the_round() {
        let mut input = HashMap::from([(
            APP_REGISTRY_KEY.to_string(),
            serde_json::to_string(&AppRegistry::default()).unwrap(),
        )]);
        validate_beta22_app_state(&input).unwrap();
        input.insert(PRODUCT_PROFILE_KEY.to_string(), "{\"edition\":\"lite\"}".to_string());
        let error = validate_beta22_app_state(&input).unwrap_err();
        assert!(error.to_string().contains(PRODUCT_PROFILE_KEY));
        input.insert(
            PRODUCT_PROFILE_KEY.to_string(),
            serde_json::to_string(&ProductProfile::full()).unwrap(),
        );
        validate_beta22_app_state(&input).unwrap();
    }

    #[test]
    fn unknown_registry_schema_fails_closed() {
        let mut registry = AppRegistry::default();
        registry.schema_version += 1;
        let input = HashMap::from([(
            APP_REGISTRY_KEY.to_string(),
            serde_json::to_string(&registry).unwrap(),
        )]);
        assert!(validate_beta22_app_state(&input).is_err());
    }

    #[test]
    fn no_app_takes_a_host_name_nfs_server_serves() {
        for host in NFS_SERVER_HOSTS {
            let app_did = name_lib::DID::new("web", &format!("{host}.example.com"));
            let mut registry = AppRegistry::default();
            registry.apps.insert(
                AppId::from_app_did(&app_did).unwrap(),
                buckyos_api::AppAllocation {
                    app_did,
                    app_name: host.to_string(),
                    allocated_at: 1,
                },
            );
            let input = HashMap::from([(
                APP_REGISTRY_KEY.to_string(),
                serde_json::to_string(&registry).unwrap(),
            )]);
            let error = validate_beta22_app_state(&input).unwrap_err();
            assert_eq!(error.to_string(), format!("reserved app_name `{host}`"));
        }
    }

    #[test]
    fn guest_gateway_access_comes_only_from_matching_availability_policy() {
        let app_instance_id =
            AppInstanceId::new(AppId::parse("notes.example").unwrap(), "alice").unwrap();
        let mut policy = AppAvailabilityPolicy::owner_default(app_instance_id.clone());
        policy.group_rules.push(AppAvailabilityGroupRule {
            group_id: "guest".to_string(),
            effect: AvailabilityEffect::Allow,
        });
        let policy_key = app_availability_policy_key(&app_instance_id);
        let input = HashMap::from([(policy_key.clone(), serde_json::to_string(&policy).unwrap())]);
        assert!(app_guest_allowed(&app_instance_id, &input));

        let other_instance =
            AppInstanceId::new(AppId::parse("notes.example").unwrap(), "bob").unwrap();
        assert!(!app_guest_allowed(&other_instance, &input));

        let invalid = HashMap::from([(policy_key, "not-json".to_string())]);
        assert!(!app_guest_allowed(&app_instance_id, &invalid));
    }
}

fn update_managed_sn_ai_provider(
    input_system_config: &HashMap<String, String>,
) -> Result<HashMap<String, KVAction>> {
    const AICC_SETTINGS_KEY: &str = "services/aicc/settings";
    let Some(current_settings) = input_system_config.get(AICC_SETTINGS_KEY) else {
        return Ok(HashMap::new());
    };
    let buckyos_api::StoredAiccSettings::V1(current_settings) =
        serde_json::from_str::<buckyos_api::StoredAiccSettings<Value>>(current_settings)?;

    let endpoints = (|| -> Result<_> {
        let boot_config = input_system_config
            .get("boot/config")
            .ok_or_else(|| anyhow::anyhow!("boot/config is missing"))?;
        let zone_config: ZoneConfig = serde_json::from_str(boot_config)?;
        let zone_document = zone_config
            .zone_document()
            .map_err(|err| anyhow::anyhow!("decode ZoneDocument from boot/config failed: {err}"))?;
        let user_name = zone_document.owner.id.trim();
        if user_name.is_empty() {
            return Err(anyhow::anyhow!("ZoneDocument owner has no SN user name"));
        }
        Ok((
            derive_sn_ai_provider_endpoints(zone_document.sn.as_deref())?,
            user_name.to_string(),
        ))
    })();

    // Runs every round (5 s), and a Zone without an SN fails the same way each time:
    // warn once per reason, until the endpoint is valid again.
    static LAST_SN_ENDPOINT_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let mut last_sn_endpoint_error = LAST_SN_ENDPOINT_ERROR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let reconciled = match &endpoints {
        Ok((endpoints, user_name)) => {
            *last_sn_endpoint_error = None;
            reconcile_managed_sn_ai_provider(
                &current_settings,
                Ok(endpoints),
                Some(user_name.as_str()),
            )?
        }
        Err(err) => {
            let reason = err.to_string();
            if last_sn_endpoint_error.as_deref() == Some(reason.as_str()) {
                debug!("keep managed SN AI provider unchanged: {}", reason);
            } else {
                warn!(
                    "keep managed SN AI provider unchanged because Zone SN endpoint is invalid: {}",
                    reason
                );
                *last_sn_endpoint_error = Some(reason);
            }
            reconcile_managed_sn_ai_provider(&current_settings, Err(err), None)?
        }
    };
    drop(last_sn_endpoint_error);
    let Some(reconciled) = reconciled else {
        return Ok(HashMap::new());
    };

    let mut actions = HashMap::new();
    actions.insert(
        AICC_SETTINGS_KEY.to_string(),
        KVAction::Update(serde_json::to_string_pretty(&buckyos_api::StoredAiccSettings::V1(reconciled))?),
    );
    Ok(actions)
}

/// One scheduler round at a time in this process: the main loop, the install executor's round
/// and `refresh_rbac` each read the config, plan and write it back without a CAS.
static SCHEDULE_ROUND: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) async fn refresh_rbac() -> Result<SchedulerRefreshRbacResponse> {
    let _round = SCHEDULE_ROUND.lock().await;
    let buckyos_api_runtime = get_buckyos_api_runtime()?;
    let system_config_client = buckyos_api_runtime.get_system_config_client().await?;
    let input_system_config = load_scheduler_input_config(&system_config_client, None).await?;
    let (scheduler_ctx, _) = create_scheduler_by_system_config(&input_system_config)?;
    let tx_actions = update_rbac(&input_system_config, &scheduler_ctx).await?;
    let tx_action_count = tx_actions.len();

    if tx_action_count > 0 {
        let tx_action_keys = collect_tx_action_keys(&tx_actions);
        system_config_client.exec_tx(tx_actions, None).await?;
        info!(
            "refresh_rbac applied {} actions, keys={:?}",
            tx_action_count, tx_action_keys
        );
    } else {
        info!("refresh_rbac skipped, RBAC policy is already current");
    }

    Ok(SchedulerRefreshRbacResponse {
        updated: tx_action_count > 0,
        tx_action_count,
    })
}

fn content_registry_action(input: &HashMap<String, String>) -> Option<(String, KVAction)> {
    let mut handlers: serde_json::Map<String, Value> = buckyos_api::system_content_handlers().into_iter().collect();
    for (key, value) in input {
        let parts: Vec<_> = key.split('/').collect();
        if parts.len() != 5 || parts[0] != "users" || parts[2] != "apps" || parts[4] != "spec" { continue; }
        let Ok(spec) = serde_json::from_str::<AppServiceSpec>(value) else { continue; };
        if !spec.enable || matches!(spec.state, ServiceState::Deleted | ServiceState::Stopped | ServiceState::Stopping) { continue; }
        if spec.app_doc.get_app_type() == AppType::Model { continue; }
        if let Err(error) = buckyos_api::validate_content_handlers(&spec.app_doc) {
            log::warn!("invalid content handlers at {key}: {error}");
            continue;
        }
        for handler in &spec.app_doc.content_handlers {
            let id = handler["handler_id"].as_str().unwrap();
            let instance = spec.app_instance_id.to_string();
            handlers.insert(format!("{instance}#{id}"), json!({
                "provider":"app", "app_instance_id": instance,
                "app_doc_object_id": spec.deployment.app_doc_object_id,
                "app_version": spec.app_doc.version,
                "handler_id": id, "handler_version": handler["version"],
                "selectors": handler["selectors"], "intents": handler["intents"],
                "permissions": handler.get("permissions").cloned().unwrap_or(json!([])),
                "enabled": true, "registered_at": spec.app_doc.create_time,
            }));
        }
    }
    let key = "system/content_registry".to_string();
    let registry = json!({"schema_version":1, "handlers":handlers});
    if input.get(&key).and_then(|s| serde_json::from_str::<Value>(s).ok()).as_ref() == Some(&registry) { return None; }
    Some((key, KVAction::Update(registry.to_string())))
}

#[cfg(test)]
mod content_registry_tests {
    use super::*;

    #[test]
    fn registry_tracks_lifecycle_visibility_and_is_idempotent() {
        let mut spec = app_lifecycle_tests::app_spec();
        spec.app_doc.pkg_list.web = Some(serde_json::from_value(json!({"pkg_id":"notes.web#0.1.2"})).unwrap());
        spec.app_doc.content_handlers = vec![json!({"handler_id":"text","version":1,"selectors":[{"mime":"text/*"}],"intents":{"open":{"entry":{"type":"web","path":"/open?src={source}"},"priority":60}}})];
        let key = buckyos_api::user_app_spec_key("alice", spec.app_id());
        let mut input = HashMap::from([(key.clone(), serde_json::to_string(&spec).unwrap())]);
        let (registry_key, KVAction::Update(body)) = content_registry_action(&input).unwrap() else { panic!() };
        let registry: Value = serde_json::from_str(&body).unwrap();
        let system = buckyos_api::system_content_handlers();
        assert_eq!(registry["handlers"].as_object().unwrap().len(), system.len() + 1);
        for (key, handler) in &system {
            assert_eq!(&registry["handlers"][key], handler);
        }
        assert_eq!(registry["handlers"][format!("{}#text", spec.app_instance_id)]["app_instance_id"], spec.app_instance_id.to_string());
        input.insert(registry_key, body);
        assert!(content_registry_action(&input).is_none());
        for state in [ServiceState::Stopped, ServiceState::Stopping, ServiceState::Deleted] {
            spec.state = state;
            input.insert(key.clone(), serde_json::to_string(&spec).unwrap());
            let (_, KVAction::Update(body)) = content_registry_action(&input).unwrap() else { panic!() };
            assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["handlers"].as_object().unwrap().len(), system.len());
        }
        spec.state = ServiceState::Running;
        spec.enable = false;
        input.insert(key.clone(), serde_json::to_string(&spec).unwrap());
        let (_, KVAction::Update(body)) = content_registry_action(&input).unwrap() else { panic!() };
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["handlers"].as_object().unwrap().len(), system.len());
        spec.enable = true;
        spec.app_doc.content_handlers[0]["intents"]["open"]["priority"] = json!(81);
        input.insert(key, serde_json::to_string(&spec).unwrap());
        let (_, KVAction::Update(body)) = content_registry_action(&input).unwrap() else { panic!() };
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["handlers"].as_object().unwrap().len(), system.len());
    }
}

#[cfg(test)]
mod schedule_snapshot_tests {
    use super::*;
    use crate::model_pass_test::zone_input;

    #[tokio::test]
    async fn an_unreadable_snapshot_is_discarded_and_rewritten() {
        let mut input = zone_input(&[("ood1", "ood", true)]);
        let fresh = build_schedule_plan(&input, false).await.unwrap();
        assert!(fresh.contains_key(SNAPSHOT_KEY));

        input.insert(SNAPSHOT_KEY.to_string(), "{\"nodes\":7}".to_string());
        assert!(load_schedule_snapshot(&input).is_none());
        let plan = build_schedule_plan(&input, false).await.unwrap();
        assert_eq!(collect_tx_action_keys(&plan), collect_tx_action_keys(&fresh));

        crate::model_pass_test::apply_tx(&mut input, &plan);
        assert!(load_schedule_snapshot(&input).is_some());
    }
}

#[cfg(test)]
mod schedule_loop_tests {
    use super::*;
    use tokio::time::timeout;

    #[tokio::test(start_paused = true)]
    async fn round_failures_and_task_exit_back_off_then_recover() {
        let start = Instant::now();
        let mut starts = Vec::new();
        let mut health = Vec::new();
        let supervisor = supervise_schedule(
            |step| {
                starts.push(start.elapsed().as_secs());
                async move {
                    match step {
                        2 => panic!("unexpected worker exit"),
                        1..=5 => anyhow::bail!("system-config unavailable"),
                        _ => Ok(()),
                    }
                }
            },
            |healthy| health.push((start.elapsed().as_secs(), healthy)),
        );
        assert!(timeout(Duration::from_secs(107), supervisor).await.is_err());
        assert_eq!(starts, [5, 10, 20, 40, 70, 100, 105]);
        assert_eq!(health, [(90, false), (100, true)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_round_is_monitored_without_starting_a_second_worker() {
        let start = Instant::now();
        let mut starts = Vec::new();
        let mut health = Vec::new();
        let supervisor = supervise_schedule(
            |step| {
                starts.push(start.elapsed().as_secs());
                async move {
                    if step == 2 {
                        sleep(Duration::from_secs(100)).await;
                    }
                    Ok(())
                }
            },
            |healthy| health.push((start.elapsed().as_secs(), healthy)),
        );
        assert!(timeout(Duration::from_secs(117), supervisor).await.is_err());
        assert_eq!(starts, [5, 10, 115]);
        assert_eq!(health, [(95, false), (110, true)]);
    }
}

fn is_model_action(action: &SchedulerAction, scheduler_ctx: &NodeScheduler) -> bool {
    let spec_id = match action {
        SchedulerAction::InstanceReplica(instance) => instance.spec_id.clone(),
        SchedulerAction::DropInstance(replica_key) => replica_key.spec_id(),
        _ => return false,
    };
    scheduler_ctx
        .get_service_spec(&spec_id)
        .is_some_and(|spec| spec.model.is_some())
}

fn generic_specs(specs: &HashMap<String, ServiceSpec>) -> HashMap<&String, ServiceSpec> {
    specs.iter().map(|(id, spec)| (id, spec.generic_part())).collect()
}

pub(crate) fn load_schedule_snapshot(
    input_system_config: &HashMap<String, String>,
) -> Option<NodeScheduler> {
    let snapshot_str = input_system_config.get(SNAPSHOT_KEY)?;
    match serde_json::from_str::<NodeScheduler>(snapshot_str) {
        Ok(snapshot) => Some(snapshot),
        Err(err) => {
            warn!("discarding unreadable system/scheduler/snapshot, rescheduling from specs: {err}");
            None
        }
    }
}

fn persisted_json_matches(current_value: Option<&String>, expected_value: &str) -> bool {
    let Some(current_value) = current_value else {
        return false;
    };

    match (
        serde_json::from_str::<Value>(current_value),
        serde_json::from_str::<Value>(expected_value),
    ) {
        (Ok(current_json), Ok(expected_json)) => current_json == expected_json,
        _ => current_value == expected_value,
    }
}

fn persisted_service_info_has_nodes(value: &str) -> bool {
    serde_json::from_str::<Value>(value)
        .ok()
        .and_then(|value| {
            value
                .get("node_list")
                .and_then(|node_list| node_list.as_object())
                .map(|node_list| !node_list.is_empty())
        })
        .unwrap_or(false)
}

fn repair_stale_service_info_actions(
    scheduler_ctx: &NodeScheduler,
    device_list: &HashMap<String, DeviceInfo>,
    input_system_config: &HashMap<String, String>,
    existing_tx_actions: &HashMap<String, KVAction>,
) -> Result<HashMap<String, KVAction>> {
    let mut result = HashMap::new();

    for (spec_id, service_info) in scheduler_ctx.service_infos.iter() {
        if should_skip_app_service_info_deletion(
            spec_id.as_str(),
            service_info,
            input_system_config,
        )? {
            continue;
        }

        let update_actions = update_service_info(spec_id.as_str(), service_info, device_list)?;

        for (key, action) in update_actions {
            if existing_tx_actions.contains_key(&key) {
                continue;
            }

            let needs_update = match &action {
                KVAction::Update(expected_value) => {
                    let current_value = input_system_config.get(&key);
                    let expected_has_nodes = persisted_service_info_has_nodes(expected_value);
                    (current_value.is_some() || expected_has_nodes)
                        && !persisted_json_matches(current_value, expected_value)
                }
                _ => true,
            };

            if needs_update {
                info!("will repair stale service info: {}", spec_id);
                result.insert(key, action);
            }
        }
    }

    Ok(result)
}

pub(crate) async fn build_schedule_plan(
    input_system_config: &HashMap<String, String>,
    is_boot: bool,
) -> Result<HashMap<String, KVAction>> {
    let (mut scheduler_ctx, device_list) = create_scheduler_by_system_config(input_system_config)?;
    let last_schedule_snapshot = load_schedule_snapshot(input_system_config);
    debug!(
        "build_schedule_plan: is_boot={} nodes={} specs={} instances={} last_snapshot_present={}",
        is_boot,
        scheduler_ctx.nodes.len(),
        scheduler_ctx.specs.len(),
        scheduler_ctx.replica_instances.len(),
        last_schedule_snapshot.is_some()
    );

    let action_list = scheduler_ctx
        .schedule(last_schedule_snapshot.as_ref())
        .context("scheduler.schedule failed")?;
    debug!("scheduler.schedule produced {} actions", action_list.len());

    let mut tx_actions = HashMap::new();
    if !is_boot {
        if let Some((key, action)) = content_registry_action(input_system_config) {
            tx_actions.insert(key, action);
        }
    }
    let mut need_update_gateway_node_list: HashSet<String> = HashSet::new();
    let mut need_update_rbac = false;
    for action in action_list {
        let new_tx_actions = match schedule_action_to_tx_actions(
            &action,
            &scheduler_ctx,
            &device_list,
            input_system_config,
            &mut need_update_gateway_node_list,
        ) {
            Ok(tx) => tx,
            // A model App that cannot be written this round does not hold up the others.
            Err(error) if is_model_action(&action, &scheduler_ctx) => {
                warn!("skip model app action {:?}: {}", action, error);
                continue;
            }
            Err(error) => return Err(error),
        };
        extend_kv_action_map(&mut tx_actions, &new_tx_actions);
    }

    // The snapshot keeps the scheduler's own ServiceInfo; services/<id>/info is the published
    // form. A round that ran before a node's device info existed published an incomplete
    // node_list, which has to be corrected even though the internal state does not change again.
    let service_info_repair_actions = repair_stale_service_info_actions(
        &scheduler_ctx,
        &device_list,
        input_system_config,
        &tx_actions,
    )?;
    extend_kv_action_map(&mut tx_actions, &service_info_repair_actions);

    let (app_instance_spec_actions, refreshed_app_nodes) =
        reconcile_app_instance_specs(input_system_config)?;
    extend_kv_action_map(&mut tx_actions, &app_instance_spec_actions);
    need_update_gateway_node_list.extend(refreshed_app_nodes);

    if is_boot || last_schedule_snapshot.is_none() {
        need_update_rbac = true;
    }

    if let Some(last_schedule_snapshot) = last_schedule_snapshot.as_ref() {
        if scheduler_ctx.nodes != last_schedule_snapshot.nodes {
            need_update_rbac = true;
            need_update_gateway_node_list = scheduler_ctx.nodes.keys().cloned().collect();
        } else if generic_specs(&scheduler_ctx.specs) != generic_specs(&last_schedule_snapshot.specs)
            || scheduler_ctx.users != last_schedule_snapshot.users
        {
            need_update_rbac = true;
        }
    }

    if !is_boot {
        need_update_gateway_node_list.extend(nodes_with_stale_gateway_config(
            scheduler_ctx.nodes.keys(),
            input_system_config,
        )?);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let (executor_actions, executor_changed) =
            crate::executor_auth::update_executor_snapshots(input_system_config, now_ms);
        extend_kv_action_map(&mut tx_actions, &executor_actions);
        if executor_changed {
            need_update_rbac = true;
        }
        extend_kv_action_map(
            &mut tx_actions,
            &crate::ext_tools_projection::update_ext_tools_projection(input_system_config),
        );
    }

    if need_update_rbac {
        let rbac_actions = update_rbac(input_system_config, &scheduler_ctx).await?;
        extend_kv_action_map(&mut tx_actions, &rbac_actions);
    }

    let gateway_info_actions = update_node_gateway_infos(
        &need_update_gateway_node_list,
        &scheduler_ctx,
        &device_list,
        input_system_config,
    )?;
    extend_kv_action_map(&mut tx_actions, &gateway_info_actions);

    if !need_update_gateway_node_list.is_empty() {
        let update_gateway_config_actions =
            update_node_gateway_config(&need_update_gateway_node_list, input_system_config).await?;
        extend_kv_action_map(&mut tx_actions, &update_gateway_config_actions);
    }

    let aicc_actions = update_managed_sn_ai_provider(input_system_config)?;
    extend_kv_action_map(&mut tx_actions, &aicc_actions);

    if scheduler_ctx.needs_snapshot_persist(last_schedule_snapshot.as_ref()) {
        let snapshot = serde_json::to_string(&scheduler_ctx).context("serialize scheduler snapshot")?;
        tx_actions.insert(SNAPSHOT_KEY.to_string(), KVAction::Update(snapshot));
    }

    debug!(
        "build_schedule_plan result: tx_actions={} need_update_rbac={} gateway_nodes={} need_persist_snapshot={}",
        tx_actions.len(),
        need_update_rbac,
        gateway_info_actions.len(),
        tx_actions.contains_key(SNAPSHOT_KEY)
    );
    Ok(tx_actions)
}

const ROUND_INTERVAL: Duration = Duration::from_secs(5);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);
const STALL_THRESHOLD: Duration =
    Duration::from_secs(buckyos_api::SERVICE_INSTANCE_INFO_UPDATE_INTERVAL * 3);

pub(crate) fn include_boot_config(
    actions: &mut HashMap<String, KVAction>,
    initial: HashMap<String, String>,
) -> Result<()> {
    for (key, seed) in initial {
        let value = match actions.remove(&key) {
            None => seed,
            Some(KVAction::Update(value)) => value,
            Some(KVAction::SetByJsonPath(paths)) => {
                let mut doc: Value = serde_json::from_str(&seed)?;
                for (path, value) in paths {
                    set_json_by_path(&mut doc, &path, value.as_ref());
                }
                serde_json::to_string(&doc)?
            }
            Some(_) => anyhow::bail!("conflicting boot action for {key}"),
        };
        actions.insert(key, KVAction::Create(value));
    }
    Ok(())
}

pub(crate) async fn execute_schedule_round(
    client: &SystemConfigClient,
    initial: Option<HashMap<String, String>>,
    step: u64,
) -> Result<()> {
    let _round = SCHEDULE_ROUND.lock().await;
    let input = load_scheduler_input_config(client, initial.as_ref())
        .await
        .context("load scheduler input")?;
    let mut actions = build_schedule_plan(&input, initial.is_some())
        .await
        .context("build schedule plan")?;
    if let Some(initial) = initial {
        include_boot_config(&mut actions, initial)?;
    }
    let keys = collect_tx_action_keys(&actions);
    client
        .exec_tx(actions, None)
        .await
        .with_context(|| format!("exec_tx failed, keys={keys:?}"))?;
    if keys.is_empty() || (keys.len() == 1 && keys[0] == SNAPSHOT_KEY) {
        debug!("schedule loop step:{step} complete, keys={keys:?}");
    } else {
        info!(
            "schedule loop step:{step} exec_tx applied {} actions, keys={keys:?}",
            keys.len()
        );
    }
    Ok(())
}

pub(crate) async fn schedule_once(
    client: &SystemConfigClient,
    initial: Option<HashMap<String, String>>,
) -> Result<()> {
    sleep(ROUND_INTERVAL).await;
    execute_schedule_round(client, initial, 1).await
}

pub(crate) async fn schedule_loop(runtime: &'static buckyos_api::BuckyOSRuntime) -> ! {
    supervise_schedule(
        |step| async move {
            let client = runtime
                .get_system_config_client()
                .await
                .context("get system-config client")?;
            execute_schedule_round(&client, None, step).await
        },
        |healthy| runtime.set_service_healthy(healthy),
    )
    .await
}

async fn supervise_schedule<F>(
    mut run_round: impl FnMut(u64) -> F,
    mut set_healthy: impl FnMut(bool),
) -> !
where
    F: Future<Output = Result<()>> + Send + 'static,
{
    let mut rounds = tokio::task::JoinSet::new();
    let mut step = 0;
    let mut failures = 0u64;
    let mut delay = ROUND_INTERVAL;
    let mut last_success = Instant::now();
    let mut next_round = last_success + delay;
    let mut stalled = false;
    loop {
        tokio::select! {
            _ = sleep_until(next_round), if rounds.is_empty() => {
                step += 1;
                rounds.spawn(run_round(step));
            }
            Some(result) = rounds.join_next() => {
                let now = Instant::now();
                match result.unwrap_or_else(|err| Err(err.into())) {
                    Ok(()) => {
                        if failures > 0 || stalled {
                            info!("schedule loop recovered at step:{step} after {failures} failures");
                        }
                        if stalled {
                            set_healthy(true);
                            stalled = false;
                        }
                        last_success = now;
                        failures = 0;
                        delay = ROUND_INTERVAL;
                    }
                    Err(err) => {
                        failures += 1;
                        if failures > 1 {
                            delay = (delay * 2).min(MAX_RETRY_DELAY);
                        }
                        error!(
                            "schedule loop step:{step} failed, consecutive_failures={failures}, no_progress_secs={}, retry_secs={}: {err:#}",
                            last_success.elapsed().as_secs(), delay.as_secs()
                        );
                    }
                }
                next_round = now + delay;
            }
            _ = sleep_until(last_success + STALL_THRESHOLD), if !stalled => {
                stalled = true;
                set_healthy(false);
                error!("schedule loop stalled at step:{step}, no_progress_secs={}", last_success.elapsed().as_secs());
            }
        }
    }
}
