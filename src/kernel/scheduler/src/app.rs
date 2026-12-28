use buckyos_api::*;
use log::*;
use name_lib::*;
use serde_json::json;
use std::collections::HashMap;

use crate::scheduler::*;
use crate::*;

use anyhow::Result;
use buckyos_api::MAX_APP_INDEX;

fn app_service_spec_key_candidates(user_id: &str, app_id: &str) -> Vec<String> {
    vec![format!("users/{user_id}/apps/{app_id}/spec")]
}

fn load_app_service_spec(
    user_id: &str,
    app_id: &str,
    input_config: &HashMap<String, String>,
) -> Result<(String, AppServiceSpec)> {
    for key in app_service_spec_key_candidates(user_id, app_id) {
        if let Some(raw) = input_config.get(&key) {
            let spec: AppServiceSpec = serde_json::from_str(raw.as_str()).map_err(|err| {
                anyhow::anyhow!("app_config {} is not a valid json: {}", key, err)
            })?;
            if spec.owner_user_id != user_id
                || spec.app_id().as_str() != app_id
                || spec.app_instance_id.owner_user_id() != user_id
            {
                return Err(anyhow::anyhow!(
                    "app_config {} has mismatched app or owner",
                    key
                ));
            }
            return Ok((key, spec));
        }
    }

    Err(anyhow::anyhow!(
        "app_config not found for app_id={} user_id={}",
        app_id,
        user_id
    ))
}

/// How `node_id` runs an instance of `app_config`: an Agent as
/// [`agent_run_mode`] says; a model App natively (node_daemon's `Model`
/// runtime starts its engine); an App with a script package in a container
/// where the node has a container runtime, else natively; any other App in
/// a container.
pub fn app_run_mode(
    node_id: &str,
    node_info: &DeviceInfo,
    app_config: &AppServiceSpec,
    input_config: &HashMap<String, String>,
) -> AppRunMode {
    match app_config.app_doc.get_app_type() {
        AppType::Agent => return agent_run_mode(node_id, app_config, input_config),
        AppType::Model => return AppRunMode::Native,
        _ => {}
    }
    if app_config.app_doc.pkg_list.script.is_some() && !node_info.support_container {
        return AppRunMode::Native;
    }
    AppRunMode::Container
}

/// How `node_id` runs an instance of the Agent `app_config`: natively when
/// it is the zone owner's Agent whose default runtime is this node's
/// host-native runtime ([`native_agent_node`]), else in a container.
pub fn agent_run_mode(
    node_id: &str,
    app_config: &AppServiceSpec,
    input_config: &HashMap<String, String>,
) -> AppRunMode {
    match native_agent_node(input_config, &app_config.owner_user_id, &app_config.app_id()) {
        Some(node) if node == node_id => AppRunMode::Native,
        _ => AppRunMode::Container,
    }
}

fn build_app_service_config(
    node_id: &str,
    app_config: &AppServiceSpec,
    node_info: &DeviceInfo,
    instance_service_ports: HashMap<String, u16>,
    run_mode: AppRunMode,
) -> Result<AppServiceInstanceConfig> {
    let mut result_config = AppServiceInstanceConfig::new(node_id, app_config)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    result_config.run_mode = run_mode;
    let has_script_pkg = app_config.app_doc.pkg_list.script.is_some();
    if app_config.app_doc.get_app_type() == AppType::Model {
        // The weights are the only package; the engine comes from the node's ext-model-loader.
        if !app_config.app_doc.pkg_list.others.contains_key(MODEL_SUB_PKG_KEY) {
            return Err(anyhow::anyhow!("a model App needs its model package"));
        }
    } else if run_mode == AppRunMode::Native {
        // The node's own OpenDAN runs the Agent package and its own Deno a
        // script package: no image needed.
        if app_config.app_doc.get_app_type() == AppType::Agent {
            if app_config.app_doc.pkg_list.agent.is_none() {
                return Err(anyhow::anyhow!("a natively run Agent needs its agent package"));
            }
        } else if !has_script_pkg {
            return Err(anyhow::anyhow!("a natively run script app needs its script package"));
        }
    } else if node_info.support_container {
        let docker_pkg_name = format!("{}_docker_image", node_info.arch.as_str());
        let docker_pkg_info = app_config.app_doc.pkg_list.get(&docker_pkg_name);
        if docker_pkg_info.is_none()
            && app_config.app_doc.get_app_type() != AppType::Agent
            && !has_script_pkg
        {
            return Err(anyhow::anyhow!(
                "docker_pkg_name: {} not found",
                docker_pkg_name
            ));
        }
        if docker_pkg_info.is_none()
            && app_config.app_doc.pkg_list.agent.is_none()
            && !has_script_pkg
        {
            return Err(anyhow::anyhow!(
                "docker_pkg_name: {} or agent pkg not found",
                docker_pkg_name
            ));
        }
    } else {
        // 解析是否有<arch>_<os_type>_app字段
        let app_pkg_name = format!("{}_{}_app", node_info.arch.as_str(), node_info.os.as_str());
        if app_config.app_doc.pkg_list.get(&app_pkg_name).is_none() && !has_script_pkg {
            return Err(anyhow::anyhow!("app_pkg_name: {} not found", app_pkg_name));
        }
    }

    result_config.service_ports_config = instance_service_ports;

    return Ok(result_config);
}

/// The node config entry of a model App instance: native, started or stopped as the model
/// pass decided, the engine port, and the allocation carrying the node's copy of the spec's
/// `model` section with `requested_at` zeroed, so a new request does not rewrite it.
pub fn model_instance_config(
    node_id: &str,
    app_config: &AppServiceSpec,
    node_info: &DeviceInfo,
    alloc: &ModelInstanceAlloc,
    running: bool,
) -> Result<AppServiceInstanceConfig> {
    let section = app_config
        .model
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("model App {} has no model section", app_config.app_instance_id))?;
    let ports = model_service_ports(app_config.app_index);
    let mut config =
        build_app_service_config(node_id, app_config, node_info, ports, AppRunMode::Native)?;
    config.target_state = if running {
        ServiceInstanceState::Started
    } else {
        ServiceInstanceState::Stopped
    };
    let mut alloc = alloc.clone();
    alloc.spec = Some(ModelSpecSection {
        requested_at: 0,
        ..section.clone()
    });
    config.model = Some(alloc);
    Ok(config)
}

/// Drops an instance's node config entry.
pub fn drop_app_instance(replica_key: &ReplicaKey) -> Result<HashMap<String, KVAction>> {
    let app_instance_id = replica_key
        .app_instance_id()
        .ok_or_else(|| anyhow::anyhow!("app replica must use an AppInstanceId key"))?;
    Ok(HashMap::from([(
        format!("nodes/{}/config", replica_key.node_id),
        KVAction::SetByJsonPath(HashMap::from([(format!("/apps/{app_instance_id}"), None)])),
    )]))
}

// pub fn alloc_app_service_port(app_index:u16,service_name:&str,expose_port:Option<u16>)->u16 {
//     if service_name == "www" {
//         return app_index * 16 + BASE_APP_PORT;
//     }

//     if expose_port.is_some() {
//         //TODO:需要读取scheduler_ctx,防止expose_port冲突
//         return expose_port.unwrap();
//     }
//     warn!("alloc_app_service_port: service_name: {} alloc instance port failed!",service_name);
//     return 0;
// }

pub fn instance_app_service(
    new_instance: &ReplicaInstance,
    device_list: &HashMap<String, DeviceInfo>,
    input_config: &HashMap<String, String>,
) -> Result<HashMap<String, KVAction>> {
    let mut result = HashMap::new();

    let app_instance_id = new_instance
        .replica_key
        .app_instance_id()
        .ok_or_else(|| anyhow::anyhow!("app replica must use an AppInstanceId key"))?;
    let user_id = app_instance_id.owner_user_id().to_string();
    let app_id = app_instance_id.app_id().to_string();
    let (app_config_path, app_config) = load_app_service_spec(&user_id, &app_id, input_config)?;
    info!("instance_app_service app_config_path: {}", app_config_path);
    if app_config.app_index > MAX_APP_INDEX {
        warn!("app_index: {} is too large,skip", app_config.app_index);
        return Err(anyhow::anyhow!(
            "app_index: {} is too large",
            app_config.app_index
        ));
    }

    let node_info = device_list.get(&new_instance.node_id);
    if node_info.is_none() {
        return Err(anyhow::anyhow!(
            "node_info: {} not found",
            new_instance.node_id
        ));
    }
    let node_info = node_info.unwrap();

    //write to node_config
    info!(
        "will instance_app_service app_config: {},service_ports: {:?}",
        app_instance_id, new_instance.service_ports
    );
    let app_service_config = if app_config.app_doc.get_app_type() == AppType::Model {
        let alloc = new_instance
            .model
            .as_ref()
            .and_then(|model| model.alloc.as_ref())
            .ok_or_else(|| anyhow::anyhow!("model App instance {} has no allocation", app_instance_id))?;
        let config = model_instance_config(
            new_instance.node_id.as_str(),
            &app_config,
            node_info,
            alloc,
            new_instance.state == InstanceState::Running,
        )?;
        // The entry carries the engine key: log the decision, not the entry.
        info!(
            "will instance model app {} on {}: target={:?} reservations={:?}",
            app_instance_id, new_instance.node_id, config.target_state, alloc.reservations
        );
        config
    } else {
        let config = build_app_service_config(
            new_instance.node_id.as_str(),
            &app_config,
            &node_info,
            new_instance.service_ports.clone(),
            app_run_mode(new_instance.node_id.as_str(), node_info, &app_config, input_config),
        )?;
        info!(
            "will instance_app_service app_service_config: {}",
            serde_json::to_string(&config).unwrap()
        );
        config
    };

    let mut set_action = HashMap::new();
    set_action.insert(
        format!("/apps/{app_instance_id}"),
        Some(serde_json::to_value(&app_service_config).unwrap()),
    );
    let app_service_config_set_action = KVAction::SetByJsonPath(set_action);
    result.insert(
        format!("nodes/{}/config", new_instance.node_id),
        app_service_config_set_action,
    );

    // //write to gateway_config
    // let http_port = app_service_config.get_host_service_port("www");
    // if let Some(http_port) = http_port {
    //     let app_prefix;
    //     let mut user_owner_domain:Option<String> = None;
    //     //if user_id is owner,then use app_id as prefix
    //     if user_id == "root" {
    //         app_prefix = format!("{}*",app_id);
    //     } else {
    //         if user_owner_domain.is_none() {
    //             app_prefix = format!("{}-{}*",app_id,user_id);
    //         } else {
    //             app_prefix = format!("{}.{}",app_id,user_owner_domain.as_ref().unwrap());
    //         }
    //     }

    //     //创建默认的appid-userid的短域名给node-gateway.json
    //     let gateway_path = format!("/servers/zone_gateway/hosts/{}",app_prefix);
    //     let app_gateway_config = json!(
    //         {
    //             "routes":{
    //                 "/":{
    //                     "upstream":format!("http://127.0.0.1:{}",http_port)
    //                 }
    //             }
    //         }
    //     );
    //     let mut set_action = HashMap::new();
    //     set_action.insert(gateway_path,Some(app_gateway_config));

    //     if let Some(gateway_settings) = input_config.get("services/gateway/settings") {
    //         let gateway_settings: GatewaySettings = serde_json::from_str(gateway_settings)?;
    //         for (key,node) in gateway_settings.shortcuts.iter() {
    //             if node.target_type != "app" {
    //                 continue;
    //             }
    //             if node.user_id.is_none() {
    //                 continue;
    //             }
    //             let target_user_id = node.user_id.as_ref().unwrap();
    //             if target_user_id != &user_id {
    //                 continue;
    //             }
    //             let target_app_id = node.app_id.clone();
    //             if target_app_id != app_id {
    //                 continue;
    //             }

    //             info!("will create gatewayshortcut: {} -> {}",key,app_prefix);
    //             // 如果用户设置了独立的域名,则使用 app_id.独立域名
    //             // 使用系统快捷方式会让 appid前缀失效（我们不希望有两个不同的URL都可以访问APP），注意谨慎选择
    //             let short_prefix = match key.as_str() {
    //                 "www" => "*".to_string(),
    //                 _ => format!("{}*",key.as_str()),
    //             };
    //             let gateway_path = format!("/servers/zone_gateway/hosts/{}/routes/\"/\"",short_prefix);
    //             set_action.insert(gateway_path,Some(json!({
    //                 "upstream":format!("http://127.0.0.1:{}",http_port)
    //             })));

    //         }
    //     }
    //     info!("instance_app_service set gateway_config: {:?}",set_action);
    //     result.insert(format!("nodes/{}/gateway_config",new_instance.node_id.as_str()),
    //         KVAction::SetByJsonPath(set_action));

    // }

    //调度器不处理权限,权限是在安装应用的时候就完成的配置
    Ok(result)
}

/// The App instance is removed from its node: the NodeConfig entry stays, stopped, and carries
/// the uninstall's [`AppRemovalRequest`] (M4) so node_daemon removes what the App left there.
pub fn uninstance_app_service(
    instance: &ReplicaInstance,
    removal: Option<&AppRemovalRequest>,
) -> Result<HashMap<String, KVAction>> {
    let mut result = HashMap::new();

    let key_path = format!("nodes/{}/config", instance.node_id.as_str());
    let mut set_action = HashMap::new();
    let node_instance_id = instance
        .replica_key
        .app_instance_id()
        .ok_or_else(|| anyhow::anyhow!("app replica must use an AppInstanceId key"))?;
    set_action.insert(
        format!("/apps/{}/target_state", node_instance_id),
        Some(json!(ServiceInstanceState::Stopped)),
    );
    if let Some(removal) = removal {
        set_action.insert(
            format!("/apps/{}/removal", node_instance_id),
            Some(serde_json::to_value(removal)?),
        );
    }
    result.insert(key_path, KVAction::SetByJsonPath(set_action));

    // let key_path = format!("nodes/{}/gateway_config",instance.node_id.as_str());
    // let mut set_action = HashMap::new();
    // let app_prefix;
    // if user_id == "root" {
    //     app_prefix = format!("{}.*",app_id);
    // } else {
    //     app_prefix = format!("{}_{}.*",app_id,user_id);
    // }
    // set_action.insert(format!("/servers/zone_gateway/hosts/{}",app_prefix.as_str()), None);
    //result.insert(key_path,KVAction::SetByJsonPath(set_action));
    Ok(result)
}

/// The uninstall's removal request of an App instance (`users/<owner>/apps/<app_id>/removal`).
pub fn app_removal_request(
    app_instance_id: &AppInstanceId,
    input_config: &HashMap<String, String>,
) -> Result<Option<AppRemovalRequest>> {
    let key = app_removal_request_key(app_instance_id.owner_user_id(), app_instance_id.app_id());
    let Some(raw) = input_config.get(&key) else {
        return Ok(None);
    };
    serde_json::from_str(raw).map(Some).map_err(|error| {
        anyhow::anyhow!(completed_install::pre_release_data(
            &key,
            format!("an unknown layout ({error})"),
            "an AppRemovalRequest",
        ))
    })
}

pub fn update_app_service_instance(
    instance: &ReplicaInstance,
) -> Result<HashMap<String, KVAction>> {
    let mut result = HashMap::new();
    let key_path = format!("nodes/{}/config", instance.node_id.as_str());
    let node_instance_id = instance
        .replica_key
        .app_instance_id()
        .ok_or_else(|| anyhow::anyhow!("app replica must use an AppInstanceId key"))?;
    let mut set_action = HashMap::new();
    set_action.insert(
        format!("/apps/{}/target_state", node_instance_id),
        Some(json!(ServiceInstanceState::Stopped)),
    );
    result.insert(key_path, KVAction::SetByJsonPath(set_action));
    Ok(result)
}

pub fn set_app_service_state(
    spec_id: &str,
    state: &ServiceSpecState,
    input_config: &HashMap<String, String>,
) -> Result<HashMap<String, KVAction>> {
    //spec_id 是app_id@user_id
    let (app_id, user_id) = parse_spec_id(spec_id)?;
    let key = app_service_spec_key_candidates(&user_id, &app_id)
        .into_iter()
        .find(|key| input_config.contains_key(key))
        .unwrap_or_else(|| format!("users/{}/apps/{}/spec", user_id, app_id));
    debug!("update_app_service sepc key: {}", key);
    let mut set_paths = HashMap::new();
    set_paths.insert("state".to_string(), Some(json!(state.to_config_state()?)));
    let mut result = HashMap::new();
    result.insert(key, KVAction::SetByJsonPath(set_paths));
    Ok(result)
}

#[cfg(test)]
mod removal_request_tests {
    use super::*;

    #[test]
    fn an_unreadable_removal_request_is_an_error() {
        let id = AppInstanceId::new(AppId::parse("notes.example").unwrap(), "alice").unwrap();
        let key = app_removal_request_key("alice", id.app_id());
        let mut input = HashMap::new();
        assert_eq!(app_removal_request(&id, &input).unwrap(), None);
        let request = AppRemovalRequest {
            task_id: "uninstall-1".into(),
            data_disposition: AppDataDisposition::Delete,
            requested_at: 7,
        };
        input.insert(key.clone(), serde_json::to_string(&request).unwrap());
        assert_eq!(app_removal_request(&id, &input).unwrap(), Some(request));
        input.insert(key, json!({"task_id": "uninstall-1", "keep_data": true}).to_string());
        let error = app_removal_request(&id, &input).unwrap_err().to_string();
        assert!(error.contains(completed_install::PRE_RELEASE_DATA_HINT), "{error}");
    }
}
