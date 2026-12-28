mod app;
mod executor_auth;
mod ext_tools_projection;
mod install_plan_executor;
mod scheduler;
mod scheduler_server;
mod service;
mod system_config_agent;
mod system_config_builder;
mod thunk_runner;
mod zone_route_builder;

#[cfg(test)]
mod scheduler_test;
#[cfg(test)]
mod model_pass_test;

use jsonwebtoken::jwk::Jwk;
use log::*;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::process::exit;
//use upon::Engine;

use anyhow::Result;
use buckyos_api::*;
use buckyos_http_server::*;
use buckyos_kit::*;
use name_client::*;
use name_lib::*;
use scheduler_server::*;
use std::sync::Arc;
use system_config_agent::{schedule_loop, schedule_once};
use system_config_builder::{StartConfigSummary, SystemConfigBuilder};

const BUCKYOS_ZONE_DOC_ENV: &str = "BUCKYOS_ZONE_DOC";

fn boot_ood_names(zone_document: &ZoneDocument) -> Vec<String> {
    zone_document
        .oods
        .iter()
        .filter(|ood| ood.node_type.is_ood())
        .map(|ood| ood.name.clone())
        .collect()
}

// buckyos_root 显式传入：get_buckyos_root_dir() 的进程级缓存会被并行/先行调用者
// 固定住，测试无法用 env 覆盖，导致读到宿主机安装目录下的旧模板。
async fn create_init_list_by_template(
    zone_document: &ZoneDocument,
    zone_document_str: &str,
    buckyos_root_dir: &Path,
    security_root_dir: &Path,
) -> Result<HashMap<String, String>> {
    //load start_parms from active_service.
    let etc_dir = buckyos_root_dir.join("etc");
    let start_params_file_path = security_root_dir.join("start_config.json");
    info!(
        "load start_params from :{}",
        start_params_file_path.to_string_lossy()
    );
    let start_params_str = tokio::fs::read_to_string(start_params_file_path).await?;
    let mut start_params: serde_json::Value = serde_json::from_str(&start_params_str)?;
    let start_config = StartConfigSummary::from_value(&start_params)?;
    // 将Windows路径中的反斜杠转换为正斜杠，避免TOML转义问题
    let buckyos_root = buckyos_root_dir
        .to_string_lossy()
        .to_string()
        .replace('\\', "/");
    start_params["BUCKYOS_ROOT"] = json!(buckyos_root);

    //generate dynamic params
    let (private_key_pem, public_key_jwk) = generate_ed25519_key_pair();
    let verify_hub_public_key: Jwk = serde_json::from_value(public_key_jwk)
        .map_err(|e| anyhow::anyhow!("invalid jwk: {}", e))?;

    //load boot.template
    let private_template_path = security_root_dir.join("scheduler").join("boot.template.toml");
    let template_file_path = if tokio::fs::try_exists(&private_template_path).await? {
        private_template_path
    } else {
        etc_dir.join("scheduler").join("boot.template.toml")
    };
    let template_str = match tokio::fs::read_to_string(&template_file_path).await {
        Ok(content) => content,
        Err(err) => {
            error!(
                "read template failed: path={}, err={}",
                template_file_path.to_string_lossy(),
                err
            );
            exit(1);
        }
    };

    let mut engine = upon::Engine::new();
    engine.add_template("config", &template_str)?;
    let result = engine
        .template("config")
        .render(&start_params)
        .to_string()?;

    if result.find("{{").is_some() {
        return Err(anyhow::anyhow!(
            "template contains unescaped double curly braces"
        ));
    }
    let boot_config: HashMap<String, String> = toml::from_str(&result)?;

    let ood_names = boot_ood_names(zone_document);
    if ood_names.is_empty() {
        return Err(anyhow::anyhow!("zone document has no OOD nodes"));
    }

    let mut builder = SystemConfigBuilder::new(boot_config);
    builder
        .add_boot_config(&start_config, &verify_hub_public_key, zone_document_str)?
        .add_user_doc(&start_config)?
        .add_default_accounts(&start_config)?
        .add_domain_hosting(&start_config)?
        .add_system_defaults()?
        .add_verify_hub(&private_key_pem)
        .await?
        .add_scheduler()
        .await?
        .add_task_mgr()
        .await?
        .add_kmsg()
        .await?
        .add_klog()
        .await?
        .add_repo_service()
        .await?
        .add_aicc(&start_config, zone_document.sn.as_deref())
        .await?
        .add_msg_center(&start_config)
        .await?
        .add_nfs_server()
        .await?
        .add_aiworkspace()
        .await?
        .add_homestation()
        .await?
        .add_local_models()
        .await?
        .add_workflow()
        .await?
        .add_control_panel()
        .await?;

    info!("add_kernel_services success, add default apps and gateway settings...");
    builder
        .add_default_apps(&start_config)
        .await?
        .add_gateway_settings()?;
    for ood_name in ood_names.iter() {
        builder.add_node(ood_name.as_str())?;
    }
    let config = builder.build();

    Ok(config)
}

async fn do_boot_scheduler() -> Result<()> {
    let zone_document_str = std::env::var(BUCKYOS_ZONE_DOC_ENV);

    if zone_document_str.is_err() {
        warn!("{} is not set", BUCKYOS_ZONE_DOC_ENV);
        return Err(anyhow::anyhow!("{} is not set", BUCKYOS_ZONE_DOC_ENV));
    }

    info!(
        "{}:{}",
        BUCKYOS_ZONE_DOC_ENV,
        zone_document_str.as_ref().unwrap()
    );
    let zone_document_str = zone_document_str.unwrap();
    let zone_document: ZoneDocument = serde_json::from_str(&zone_document_str).unwrap();
    let rpc_session_token_str = std::env::var("SCHEDULER_SESSION_TOKEN");

    if rpc_session_token_str.is_err() {
        return Err(anyhow::anyhow!("SCHEDULER_SESSION_TOKEN is not set"));
    }

    let rpc_session_token = rpc_session_token_str.unwrap();
    let system_config_client = Arc::new(SystemConfigClient::new(
        None,
        Some(rpc_session_token.as_str()),
    ));
    match system_config_client.get("boot/config").await {
        Ok(_) => anyhow::bail!("boot/config already exists, boot scheduler failed"),
        Err(SystemConfigError::KeyNotFound(_)) => {}
        Err(err) => return Err(err.into()),
    }

    let roots = identity_roots().map_err(anyhow::Error::msg)?;
    let init_list = create_init_list_by_template(
        &zone_document,
        &zone_document_str,
        get_buckyos_root_dir().as_path(),
        &roots.security_root,
    )
    .await
    .map_err(|e| {
        error!("create_init_list_by_template failed: {:?}", e);
        e
    })?;

    let boot_config_str = init_list.get("boot/config");
    if boot_config_str.is_none() {
        return Err(anyhow::anyhow!("boot/config not found in init list"));
    }
    let boot_config_str = boot_config_str.unwrap();
    info!("after boot_config_str: {}", boot_config_str);
    let _zone_config: ZoneConfig = serde_json::from_str(boot_config_str.as_str()).map_err(|e| {
        error!("load ZoneConfig from boot/config failed: {:?}", e);
        e
    })?;
    info!("start boot schedule...");
    schedule_once(&system_config_client, Some(init_list)).await?;
    system_config_client.refresh_trust_keys().await?;
    info!("system_config_service refresh trust keys success.");

    info!("do boot scheduler success!");
    return Ok(());
}

async fn service_main(is_boot: bool) -> Result<i32> {
    init_logging("scheduler", true);
    info!("Starting scheduler service............................");

    if is_boot {
        info!("do_boot_scheduler,scheduler run once");
        let runtime =
            init_buckyos_api_runtime("scheduler", None, BuckyOSRuntimeType::KernelService)
                .await
                .map_err(|e| {
                    error!("init_buckyos_api_runtime failed: {:?}", e);
                    e
                })?;
        runtime.set_all_background_tasks_enabled(false).await;
        let mut real_machine_config = BuckyOSMachineConfig::default();
        let machine_config = BuckyOSMachineConfig::load_machine_config();
        if machine_config.is_some() {
            real_machine_config = machine_config.unwrap();
        }
        info!("machine_config: {:?}", &real_machine_config);

        init_name_lib(&real_machine_config.web3_bridge)
            .await
            .map_err(|err| {
                error!("init default name client failed! {}", err);
                return String::from("init default name client failed!");
            })
            .unwrap();
        info!("init default name client OK!");
        set_buckyos_api_runtime(runtime).map_err(|err| {
            error!("register global runtime failed: {}", err);
            anyhow::anyhow!("register global runtime failed: {}", err)
        })?;
        do_boot_scheduler().await.map_err(|e| {
            error!("do_boot_scheduler failed: {:?}", e);
            e
        })?;
        return Ok(0);
    } else {
        info!("Enter schedule loop.");
        let mut runtime =
            init_buckyos_api_runtime("scheduler", None, BuckyOSRuntimeType::KernelService)
                .await
                .map_err(|e| {
                    error!("init_buckyos_api_runtime failed: {:?}", e);
                    e
                })?;

        runtime.login().await.map_err(|e| {
            error!("buckyos-api-runtime::login failed: {:?}", e);
            e
        })?;
        runtime.renew_token_from_verify_hub().await.map_err(|e| {
            error!("exchange scheduler login assertion failed: {:?}", e);
            e
        })?;
        runtime
            .set_main_service_port(SCHEDULER_SERVICE_MAIN_PORT)
            .await;
        set_buckyos_api_runtime(runtime).map_err(|err| {
            error!("register global runtime failed: {}", err);
            anyhow::anyhow!("register global runtime failed: {}", err)
        })?;

        let runtime = get_buckyos_api_runtime()?;
        let system_config_client = runtime.get_system_config_client().await?;
        let scheduler_server = SchedulerServer::new(system_config_client);
        scheduler_server.recover_install_plan_executions().await?;

        //start!
        info!("Start Scheduler Server...");
        let runner = Runner::new(SCHEDULER_SERVICE_MAIN_PORT);
        runner
            .add_http_server("/kapi/scheduler".to_string(), Arc::new(scheduler_server))
            .map_err(|err| anyhow::anyhow!("add scheduler http server failed: {:?}", err))?;
        tokio::select! {
            result = runner.run() => {
                result.map_err(|err| anyhow::anyhow!("scheduler runner exited: {err:?}"))?;
                Ok(0)
            }
            _ = schedule_loop(runtime) => Err(anyhow::anyhow!("schedule loop stopped")),
        }
    }
}

#[tokio::main]
async fn main() {
    let args = std::env::args().collect::<Vec<String>>();
    let mut is_boot = false;
    if args.len() > 1 {
        if args[1] == "--boot" {
            is_boot = true;
        }
    }

    let ret = service_main(is_boot).await;
    if ret.is_err() {
        println!("service_main failed: {:?}", ret);
        exit(-1);
    }
    exit(ret.unwrap());
}

#[cfg(test)]
mod test {
    use super::*;
    use async_trait::async_trait;
    use buckyos_api::test_config;
    use jsonwebtoken::{jwk::Jwk, DecodingKey};
    use name_client::{
        Carrier, DidDocType, NameClient, NameClientConfig, ResolveOpts, Revision, Source,
        SourceAnswer, SourceRef, SourceTier, GLOBAL_NAME_CLIENT,
    };
    use name_lib::{DeviceDocument, DeviceInfo, EncodedDocument, OODDescriptionString};
    use package_lib::PackageId;
    use serde_json::json;
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use system_config_agent::*;
    use tempfile::TempDir;

    const TEST_USERNAME: &str = "devtest";
    const TEST_HOSTNAME: &str = "devtest.buckyos.io";
    const TEST_DEVICE_NAME: &str = "ood1";
    const TEST_NET_ID: &str = "lan1";

    #[tokio::test]
    async fn test_gen_service_doc() -> Result<()> {
        let docs = test_config::gen_kernel_service_docs();
        for (did, doc) in docs.iter() {
            let doc_path = format!("/tmp/{}.doc.json", did.to_raw_host_name());
            fs::write(doc_path.clone(), doc.to_string()).unwrap();
            println!("path: {}, doc: {}", doc_path, doc.to_string());
        }
        Ok(())
    }

    #[tokio::test]
    async fn test_boot_schedule() {
        let temp_root = TempDir::new().unwrap();
        unsafe {
            //std::env::set_var("BUCKY_LOG", "debug");
            std::env::set_var(
                "BUCKYOS_ROOT",
                temp_root.path().to_string_lossy().to_string(),
            );
        }

        buckyos_kit::init_logging("scheduler-test", false);

        write_boot_template(temp_root.path());
        init_static_name_client().await;

        let zone_document = prepare_scheduler_test_configs(temp_root.path()).await;
        let zone_document_str = serde_json::to_string(&zone_document).unwrap();
        let mut init_map = create_init_list_by_template(
            &zone_document,
            &zone_document_str,
            temp_root.path(),
            &temp_root.path().join("security"),
        )
        .await
        .expect("init list generation should succeed");
        let start_config_value: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(temp_root.path().join("security").join("start_config.json"))
                .expect("failed to read start_config"),
        )
        .expect("start_config should be valid json");
        StartConfigSummary::from_value(&start_config_value)
            .expect("start_config summary should parse");
        ensure_device_info_entry(
            &mut init_map,
            start_config_value["ood_jwt"]
                .as_str()
                .expect("start_config ood_jwt missing"),
            zone_document
                .get_default_key()
                .as_ref()
                .expect("owner key missing"),
        )
        .expect("device info generation failed");

        assert!(init_map.contains_key("boot/config"));
        assert!(!init_map.contains_key(DOMAIN_HOSTING_KEY));
        let buckyos_info: BuckyOSInfo = serde_json::from_str(
            init_map
                .get(BUCKYOS_INFO_KEY)
                .expect("BuckyOSInfo should be initialized"),
        )
        .expect("BuckyOSInfo should be valid JSON");
        buckyos_info
            .validate()
            .expect("boot BuckyOSInfo should be valid");
        assert_eq!(buckyos_info.release_channel, get_channel().to_string());
        assert_eq!(buckyos_info.target, get_target());
        assert_eq!(buckyos_info.installed_at, buckyos_info.updated_at);
        let buckyos_dev_config: BuckyOSDevConfig = serde_json::from_str(
            init_map
                .get(BUCKYOS_DEV_CONFIG_KEY)
                .expect("BuckyOSDevConfig should be initialized"),
        )
        .expect("BuckyOSDevConfig should be valid JSON");
        buckyos_dev_config
            .validate()
            .expect("boot BuckyOSDevConfig should be valid");
        assert!(!buckyos_dev_config.enabled);
        assert_eq!(buckyos_dev_config.enabled_at, None);
        assert_eq!(buckyos_dev_config.enabled_by, None);
        assert!(init_map.contains_key("security/verify-hub/key"));
        assert!(!init_map.contains_key("system/verify-hub/key"));
        assert!(!init_map.contains_key(&format!("devices/{}/doc", TEST_DEVICE_NAME)));
        assert!(init_map.contains_key("services/verify-hub/spec"));
        assert!(init_map.contains_key("services/scheduler/spec"));
        assert!(init_map.contains_key("services/task-manager/spec"));
        assert!(init_map.contains_key("services/kmsg/spec"));
        let klog_spec: buckyos_api::KernelServiceSpec = serde_json::from_str(
            init_map
                .get("services/klog-service/spec")
                .expect("klog spec should be initialized"),
        )
        .expect("klog spec should be valid");
        assert_eq!(
            klog_spec.spec_config.to_service_ports_config(),
            HashMap::from([
                ("www".to_string(), buckyos_api::KLOG_SERVICE_PORT),
                ("raft".to_string(), buckyos_api::KLOG_CLUSTER_RAFT_PORT),
                ("inter".to_string(), buckyos_api::KLOG_CLUSTER_INTER_PORT),
                ("admin".to_string(), buckyos_api::KLOG_CLUSTER_ADMIN_PORT),
            ])
        );
        assert_eq!(
            klog_spec.spec_config.expose_config.keys().collect::<Vec<_>>(),
            ["www"]
        );
        assert!(init_map.contains_key("services/klog-service/settings"));
        assert!(init_map.contains_key("services/repo-service/spec"));
        for unread in [
            "services/repo-service/settings",
            "services/repo-service/pkg_list",
            "services/verify-hub/settings",
            "system/system_pkgs",
        ] {
            assert!(!init_map.contains_key(unread), "{unread}");
        }
        let aicc_spec: buckyos_api::KernelServiceSpec = serde_json::from_str(
            init_map
                .get("services/aicc/spec")
                .expect("AICC spec should be initialized"),
        )
        .expect("AICC spec should be valid");
        assert_eq!(
            aicc_spec.spec_config.buckets,
            buckyos_api::aicc_bucket_decls()
        );
        assert_eq!(
            aicc_spec.spec_config.storage_quota_mib,
            Some(buckyos_api::AICC_STORAGE_QUOTA_MIB)
        );
        let aicc_settings: serde_json::Value = serde_json::from_str(
            init_map
                .get("services/aicc/settings")
                .expect("AICC settings should be initialized"),
        )
        .expect("AICC settings should be valid JSON");
        assert_eq!(aicc_settings, serde_json::json!({"schema": "buckyos.aicc.settings.v1", "providers": []}));
        assert!(init_map.contains_key("services/msg-center/spec"));
        assert!(init_map.contains_key("services/nfs-server/spec"));
        assert!(init_map.contains_key("services/nfs-server/settings"));
        assert!(init_map.contains_key("services/aiworkspace/spec"));
        assert!(init_map.contains_key("services/aiworkspace/settings"));
        assert!(init_map.contains_key("services/homestation/spec"));
        assert!(init_map.contains_key("services/homestation/settings"));
        buckyos_api::NfsServerSettings::parse(&init_map["services/nfs-server/settings"]).unwrap();
        buckyos_api::AiWorkspaceSettings::parse(&init_map["services/aiworkspace/settings"]).unwrap();
        buckyos_api::HomeStationSettings::parse(&init_map["services/homestation/settings"]).unwrap();
        buckyos_api::MsgCenterSettings::parse(&init_map[buckyos_api::MSG_CENTER_SETTINGS_KEY]).unwrap();
        buckyos_api::ZoneGatewaySettings::parse(&init_map[buckyos_api::ZONE_GATEWAY_SETTINGS_KEY]).unwrap();
        //assert!(init_map.contains_key("services/smb-service/spec"));
        assert!(init_map.contains_key(&format!("users/{}/profile", TEST_USERNAME)));
        let install_settings: buckyos_api::SystemInstallSettings = serde_json::from_str(
            init_map
                .get("system/install_settings")
                .expect("install settings should be preserved"),
        )
        .expect("install settings should use the pre-install seed schema");
        assert_eq!(install_settings.pre_install_apps.len(), 2);
        assert!(install_settings
            .pre_install_apps
            .contains_key("buckyos-systest.buckyos.bns.did"));
        assert!(install_settings
            .pre_install_apps
            .contains_key("text-editor.buckyos.bns.did"));
        assert_eq!(install_settings.agent_templates.len(), 1);
        let jarvis_template = install_settings
            .agent_templates
            .get("jarvis.buckyos.bns.did")
            .expect("Jarvis should be a bundled agent template");
        jarvis_template
            .validate()
            .expect("bundled Jarvis template should be valid");
        assert!(!init_map
            .keys()
            .any(|key| key.starts_with("users/") && key.contains("/agents/")));
        let registry: AppRegistry = serde_json::from_str(
            init_map
                .get(APP_REGISTRY_KEY)
                .expect("AppRegistry should be initialized"),
        )
        .expect("AppRegistry should be valid");
        assert!(registry.apps.is_empty());
        assert!(registry.instances.is_empty());
        assert!(!init_map.keys().any(|key| {
            key.starts_with("users/") && key.contains("/apps/buckyos-systest.buckyos.bns.did/")
        }));
        for (key, value) in init_map
            .iter()
            .filter(|(key, _)| key.starts_with("system/scheduler/install_plan_executions/"))
        {
            let record: InstallPlanExecutionRecord = serde_json::from_str(value)
                .unwrap_or_else(|error| panic!("invalid execution record {key}: {error}"));
            assert!(
                !record.plan.task_id.contains("buckyos-systest"),
                "ordinary pre-install App must not create a scheduler execution record"
            );
        }
        let user_settings: serde_json::Value = serde_json::from_str(
            init_map
                .get(&format!("users/{}/settings", TEST_USERNAME))
                .expect("user settings should exist"),
        )
        .expect("user settings should be valid json");
        assert_eq!(user_settings["is_local"], true);
        assert!(user_settings.get("show_name").is_none());
        assert!(user_settings.get("contact").is_none());

        for (key, value) in init_map.iter() {
            println!("#{} ==> {}", key, value);
        }

        println!("start test boot scheduler...");
        let schedule_plan = build_schedule_plan(&init_map, true)
            .await
            .expect("boot schedule should succeed");

        assert!(!schedule_plan.contains_key("system/content_registry"));
        let running_plan = build_schedule_plan(&init_map, false)
            .await
            .expect("normal schedule should succeed");
        assert!(running_plan.contains_key("system/content_registry"));
        let mut expected = init_map.clone();
        crate::model_pass_test::apply_tx(&mut expected, &schedule_plan);
        let mut seeds = init_map.clone();
        let device_key = format!("devices/{TEST_DEVICE_NAME}/info");
        let device = seeds.remove(&device_key).unwrap();
        let mut applied = HashMap::from([(device_key.clone(), device)]);
        let mut boot_tx = schedule_plan;
        include_boot_config(&mut boot_tx, seeds.clone()).unwrap();
        assert!(!boot_tx.contains_key(&device_key));
        for key in seeds.keys() {
            assert!(
                matches!(boot_tx.get(key), Some(KVAction::Create(_))),
                "{key}"
            );
        }
        crate::model_pass_test::apply_tx(&mut applied, &boot_tx);
        assert_eq!(applied.len(), expected.len());
        for (key, value) in &expected {
            if applied[key] != *value {
                let parsed = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
                assert_eq!(parsed(&applied[key]), parsed(value), "{key}");
            }
        }
        let snapshot = load_schedule_snapshot(&applied).expect("boot transaction includes snapshot");
        assert_eq!(snapshot.nodes.len(), 1);
        assert!(snapshot.service_infos.contains_key("scheduler"));

        assert!(!init_map.contains_key("test/private_template"));
        let private_template_dir = temp_root.path().join("security/scheduler");
        fs::create_dir_all(&private_template_dir).unwrap();
        fs::write(
            private_template_dir.join("boot.template.toml"),
            format!(
                "{}\n\"test/private_template\" = \"selected\"\n",
                include_str!("../../../rootfs/etc/scheduler/boot.template.toml")
            ),
        )
        .unwrap();
        let private_init_map = create_init_list_by_template(
            &zone_document,
            &zone_document_str,
            temp_root.path(),
            &temp_root.path().join("security"),
        )
        .await
        .expect("private init template should load");
        assert_eq!(private_init_map["test/private_template"], "selected");

        let start_config_path = temp_root.path().join("security/start_config.json");
        let domain_hosting = json!({
            "schema_version": 1, "mode": "sn", "certificate": "acme", "domain": TEST_HOSTNAME
        });
        let mut hosted_start_config = start_config_value.clone();
        hosted_start_config["access_hostname"] = json!(TEST_HOSTNAME);
        hosted_start_config["domain_hosting"] = domain_hosting.clone();
        hosted_start_config["enabled_features"] = json!({"llm_router": true});
        fs::write(&start_config_path, hosted_start_config.to_string()).unwrap();
        let mut wan_zone_document = zone_document.clone();
        wan_zone_document.sn = Some("sn.devtests.org".to_string());
        wan_zone_document.oods = vec![OODDescriptionString::new(
            TEST_DEVICE_NAME.to_string(),
            DeviceNodeType::OOD,
            Some("wan".to_string()),
            None,
        )];
        let mut hosted_init_map = create_init_list_by_template(
            &wan_zone_document,
            &serde_json::to_string(&wan_zone_document).unwrap(),
            temp_root.path(),
            &temp_root.path().join("security"),
        )
        .await
        .expect("a wan Zone with an SN account should boot with the SN AI provider");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&hosted_init_map[DOMAIN_HOSTING_KEY]).unwrap(),
            domain_hosting
        );
        let aicc_settings: serde_json::Value =
            serde_json::from_str(&hosted_init_map["services/aicc/settings"]).unwrap();
        assert_eq!(aicc_settings["providers"][0]["provider_profile_id"], "sn");
        assert_eq!(aicc_settings["providers"].as_array().unwrap().len(), 1);
        ensure_device_info_entry(
            &mut hosted_init_map,
            start_config_value["ood_jwt"].as_str().unwrap(),
            zone_document.get_default_key().as_ref().unwrap(),
        )
        .expect("device info generation failed");
        build_schedule_plan(&hosted_init_map, true)
            .await
            .expect("boot schedule of a wan Zone with an SN account should succeed");
        fs::write(&start_config_path, start_config_value.to_string()).unwrap();

        let mut multi_ood_zone_document = zone_document.clone();
        multi_ood_zone_document.oods = vec![
            OODDescriptionString::new(
                "zone-gateway".to_string(),
                DeviceNodeType::Gateway,
                None,
                None,
            ),
            OODDescriptionString::new("ood1".to_string(), DeviceNodeType::OOD, None, None),
            OODDescriptionString::new("ood2".to_string(), DeviceNodeType::OODOnly, None, None),
        ];
        let multi_ood_zone_document_str = serde_json::to_string(&multi_ood_zone_document).unwrap();
        let multi_ood_init_map = create_init_list_by_template(
            &multi_ood_zone_document,
            &multi_ood_zone_document_str,
            temp_root.path(),
            &temp_root.path().join("security"),
        )
        .await
        .expect("multi OOD init list generation should succeed");
        assert!(multi_ood_init_map.contains_key("nodes/ood1/config"));
        assert!(multi_ood_init_map.contains_key("nodes/ood2/config"));
        assert!(!multi_ood_init_map.contains_key("nodes/zone-gateway/config"));
        assert!(!multi_ood_init_map.contains_key("devices/ood1/doc"));
        assert!(!multi_ood_init_map.contains_key("devices/ood2/doc"));

        let gateway_only_zone_document = {
            let mut document = zone_document.clone();
            document.oods = vec![OODDescriptionString::new(
                "zone-gateway".to_string(),
                DeviceNodeType::Gateway,
                None,
                None,
            )];
            document
        };
        let gateway_only_zone_document_str =
            serde_json::to_string(&gateway_only_zone_document).unwrap();
        let gateway_only_init_result = create_init_list_by_template(
            &gateway_only_zone_document,
            &gateway_only_zone_document_str,
            temp_root.path(),
            &temp_root.path().join("security"),
        )
        .await
        .err()
        .expect("gateway-only init list should fail");
        assert!(gateway_only_init_result
            .to_string()
            .contains("zone document has no OOD nodes"));

        unsafe {
            std::env::remove_var("BUCKYOS_ROOT");
        }
        drop(temp_root);
    }

    fn write_boot_template(root: &Path) {
        let scheduler_dir = root.join("etc").join("scheduler");
        fs::create_dir_all(&scheduler_dir).unwrap();
        fs::write(
            scheduler_dir.join("boot.template.toml"),
            include_str!("../../../rootfs/etc/scheduler/boot.template.toml"),
        )
        .unwrap();
    }

    async fn prepare_scheduler_test_configs(root: &Path) -> ZoneDocument {
        let output_dir = root.join("dev_env");
        fs::create_dir_all(&output_dir).unwrap();
        let output_dir_str = output_dir.to_string_lossy().to_string();

        test_config::cmd_create_user_env(
            TEST_USERNAME,
            TEST_HOSTNAME,
            "ood1",
            "",
            2980,
            Some(output_dir_str.as_str()),
            None,
        )
        .await
        .expect("failed to create user env");

        test_config::cmd_create_node_configs(
            TEST_DEVICE_NAME,
            output_dir.as_path(),
            None,
            Some(TEST_NET_ID),
        )
        .await
        .expect("failed to create node config");

        let security_dir = root.join("security");
        fs::create_dir_all(&security_dir).unwrap();
        let start_config_src: std::path::PathBuf =
            output_dir.join(TEST_DEVICE_NAME).join("start_config.json");
        fs::copy(start_config_src, security_dir.join("start_config.json"))
            .expect("failed to copy start_config");

        let owner_config_path = output_dir.join("user_config.json");
        let owner_config_value: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(owner_config_path).expect("failed to read owner config"),
        )
        .expect("failed to parse owner config");
        let owner_key_value = owner_config_value["verificationMethod"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|vm| vm.get("publicKeyJwk"))
            .cloned()
            .expect("owner public key not found");
        let owner_key: Jwk = serde_json::from_value(owner_key_value).expect("invalid owner jwk");

        let mut zone_document = ZoneDocument::new(
            DID::new("web", TEST_HOSTNAME),
            DID::new("bns", TEST_USERNAME),
            owner_key,
        );
        zone_document.oods = vec![OODDescriptionString::new(
            TEST_DEVICE_NAME.to_string(),
            DeviceNodeType::OOD,
            None,
            None,
        )];
        zone_document
    }

    fn ensure_device_info_entry(
        init_map: &mut HashMap<String, String>,
        device_doc_jwt: &str,
        owner_key: &Jwk,
    ) -> Result<(), String> {
        let encoded_doc = EncodedDocument::from_str(device_doc_jwt.to_string())
            .map_err(|e| format!("invalid encoded doc: {:?}", e))?;
        let decoding_key =
            DecodingKey::from_jwk(owner_key).map_err(|e| format!("invalid owner jwk: {}", e))?;
        let device_config = DeviceDocument::decode(&encoded_doc, Some(&decoding_key))
            .map_err(|e| format!("failed to decode device document: {}", e))?;
        let mut device_info = serde_json::to_value(DeviceInfo::from_device_doc(&device_config))
            .map_err(|e| format!("serialize device info: {}", e))?;
        let device_info_obj = device_info
            .as_object_mut()
            .ok_or_else(|| "device info is not a json object".to_string())?;
        device_info_obj.insert("support_container".to_string(), json!(true));
        device_info_obj.insert("cpu_mhz".to_string(), json!(16000));
        device_info_obj.insert("total_mem".to_string(), json!(8_u64 * 1024 * 1024 * 1024));
        device_info_obj.insert("mem_usage".to_string(), json!(0));
        device_info_obj.insert("net_id".to_string(), json!(TEST_NET_ID));
        let device_info_json = serde_json::to_string(&device_info)
            .map_err(|e| format!("serialize device info: {}", e))?;

        init_map.insert(
            format!("devices/{}/info", TEST_DEVICE_NAME),
            device_info_json,
        );
        Ok(())
    }

    async fn init_static_name_client() {
        if GLOBAL_NAME_CLIENT.get().is_some() {
            return;
        }
        let client = NameClient::new(NameClientConfig::default());

        let mut docs = buckyos_api::test_config::gen_kernel_service_docs();
        docs.insert(
            PackageId::unique_name_to_did("buckyos_filebrowser").unwrap(),
            get_filebrowser_doc(),
        );
        let docs = docs
            .into_iter()
            .map(|(did, doc)| (did.to_raw_host_name(), doc))
            .collect();
        let provider = Arc::new(StaticProvider::new(docs));
        client.set_method_authority("bns", provider.clone());
        client.set_method_authority("web", provider);
        let _ = GLOBAL_NAME_CLIENT.set(client);
    }

    fn get_filebrowser_doc() -> EncodedDocument {
        let doc_str = r#"{
  "name": "buckyos_filebrowser",
    "version": "0.5.1",
    "meta": {
      "detail": "BuckyOS File Browser"
    },
    "create_time": 1743008063,
    "last_update_time": 1743008063,
    "exp": 1837616063,
    "tag": "latest",
    "author": "did:web:buckyos.ai",
    "owner": "did:web:buckyos.ai",
    "show_name": "BuckyOS File Browser",
    "selector_type": "single",
    "service_config_tips": {
      "data_mount_points": {
        "/srv/": null,
        "/database/": null,
        "/config/": null
      },
      "local_cache_mount_points": {},
      "service_endpoints": {
        "www": {
          "protocol": "http",
          "inner_port": 80,
          "required": true,
          "expose": {
            "route": {"type": "web"}
          }
        }
      }
    },
    "pkg_list": {
      "amd64_docker_image": {
        "pkg_id": "nightly-linux-amd64.buckyos_filebrowser-img#0.5.1",
        "docker_image_name": "buckyos/nightly-buckyos_filebrowser:0.5.1-amd64"
      },
      "aarch64_docker_image": {
        "pkg_id": "nightly-linux-aarch64.buckyos_filebrowser-img#0.5.1",
        "docker_image_name": "buckyos/nightly-buckyos_filebrowser:0.5.1-aarch64"
      },
      "amd64_win_app": {
        "pkg_id": "nightly-windows-amd64.buckyos_filebrowser-bin#0.5.1"
      },
      "aarch64_apple_app": {
        "pkg_id": "nightly-apple-aarch64.buckyos_filebrowser-bin#0.5.1"
      },
      "web": null,
      "amd64_apple_app": {
        "pkg_id": "nightly-apple-amd64.buckyos_filebrowser-bin#0.5.1"
      }
    }
  }             
        "#;
        let doc: EncodedDocument = EncodedDocument::from_str(doc_str.to_string()).unwrap();
        doc
    }

    #[derive(Clone)]
    struct StaticProvider {
        docs: Arc<HashMap<String, EncodedDocument>>,
    }

    impl StaticProvider {
        fn new(docs: HashMap<String, EncodedDocument>) -> Self {
            Self {
                docs: Arc::new(docs),
            }
        }
    }

    #[async_trait]
    impl Source for StaticProvider {
        fn id(&self) -> String {
            "static-provider".to_string()
        }

        async fn get_document(
            &self,
            did: &DID,
            _doc_type: &DidDocType,
            _revision: &Revision,
            _opts: &ResolveOpts,
        ) -> SourceAnswer {
            let sref = SourceRef::provider(self.id(), SourceTier::Authority);
            let host = did.to_raw_host_name();
            match self.docs.get(&host) {
                Some(doc) => SourceAnswer::new(sref).with_body(doc.clone(), Carrier::Body),
                None => SourceAnswer::no_answer(sref, host),
            }
        }
    }
}
