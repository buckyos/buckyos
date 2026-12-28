use anyhow::{anyhow, Result};
use buckyos_api::msg_queue::{
    generate_kmsg_service_doc, KMSG_SERVICE_MAIN_PORT, KMSG_SERVICE_UNIQUE_ID,
};
use buckyos_api::{
    generate_aicc_service_doc, generate_aiworkspace_doc, generate_control_panel_service_doc,
    default_klog_buckyos_settings, generate_homestation_doc, generate_klog_service_doc,
    generate_msg_center_service_doc, generate_nfs_server_doc, generate_repo_service_doc, generate_scheduler_service_doc,
    generate_task_manager_service_doc, generate_verify_hub_service_doc,
    generate_workflow_service_doc, AppDoc, AppRegistry, BuckyOSDevConfig, BuckyOSInfo,
    DomainHosting, KernelServiceSpec, MsgCenterSettings, NodeConfig, NodeState, ShortcutTarget,
    ServiceEndpointConfig, ServiceExposeConfig, ServiceExposeRouteConfig, ServiceProtocol,
    ServiceSpecConfig, ServiceState, SubPkgDesc, UserPrivateProfile, UserProfile, UserSettings,
    TelegramGatewayMode, TelegramGatewaySettings, TelegramTunnelSettings, UserState, UserType,
    ZoneConfig, ZoneGatewaySettings, APP_REGISTRY_KEY, BUCKYOS_DEV_CONFIG_KEY, BUCKYOS_INFO_KEY,
    DOMAIN_HOSTING_KEY, SCHEDULER_SERVICE_UNIQUE_ID, START_CONFIG_DOMAIN_HOSTING,
    VERIFY_HUB_UNIQUE_ID, ZONE_OWNER_USER_ID_KEY,
};
use buckyos_api::{
    AiWorkspaceSettings, HomeStationSettings, NfsServerSettings, AICC_SERVICE_SERVICE_PORT,
    AICC_SERVICE_UNIQUE_ID, AIWORKSPACE_SERVICE_PORT, AIWORKSPACE_UNIQUE_ID,
    CONTROL_PANEL_SERVICE_PORT, CONTROL_PANEL_SERVICE_UNIQUE_ID, HOMESTATION_SERVICE_PORT,
    HOMESTATION_UNIQUE_ID, KLOG_CLUSTER_ADMIN_PORT, KLOG_CLUSTER_ADMIN_SERVICE_NAME,
    KLOG_CLUSTER_INTER_PORT, KLOG_CLUSTER_INTER_SERVICE_NAME, KLOG_CLUSTER_RAFT_PORT,
    KLOG_CLUSTER_RAFT_SERVICE_NAME, KLOG_SERVICE_PORT, KLOG_SERVICE_UNIQUE_ID, MSG_CENTER_SERVICE_PORT, MSG_CENTER_SERVICE_UNIQUE_ID,
    NFS_SERVER_SERVICE_PORT, NFS_SERVER_UNIQUE_ID, REPO_SERVICE_UNIQUE_ID,
    TASK_MANAGER_SERVICE_PORT,
    TASK_MANAGER_SERVICE_UNIQUE_ID, WORKFLOW_SERVICE_PORT, WORKFLOW_SERVICE_UNIQUE_ID,
};
use buckyos_kit::{
    buckyos_get_unix_timestamp, get_channel, get_target, get_version,
};
use jsonwebtoken::jwk::Jwk;
use log::info;
use name_lib::{OwnerDocument, VerifyHubInfo};
use package_lib::PackageId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::TryFrom;
use url::Url;

const DEFAULT_PROVIDER_TIMEOUT_MS: u64 = 600_000;
const MANAGED_SN_PROVIDER_INSTANCE_NAME: &str = "sn-ai-provider-default";
const MANAGED_SN_DEVICE_TOKEN_REF: &str = "runtime://device-jwt";

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct SnAiProviderEndpoints {
    pub login_url: String,
    pub responses_url: String,
}

pub(crate) fn derive_sn_ai_provider_endpoints(
    zone_sn: Option<&str>,
) -> Result<SnAiProviderEndpoints> {
    let zone_sn = zone_sn
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("ZoneDocument.sn is required for the SN AI provider"))?;
    let normalized = if zone_sn.contains("://") {
        zone_sn.to_string()
    } else {
        format!("https://{zone_sn}")
    };
    let mut origin = Url::parse(&normalized)
        .map_err(|err| anyhow!("invalid ZoneDocument.sn {zone_sn:?}: {err}"))?;
    if origin.scheme() != "https" {
        return Err(anyhow!("ZoneDocument.sn must use https"));
    }
    if origin.host_str().is_none() {
        return Err(anyhow!("ZoneDocument.sn must include a host"));
    }
    if !origin.username().is_empty() || origin.password().is_some() {
        return Err(anyhow!("ZoneDocument.sn must not include user info"));
    }
    if !matches!(origin.path(), "" | "/") || origin.query().is_some() || origin.fragment().is_some()
    {
        return Err(anyhow!(
            "ZoneDocument.sn must be an HTTPS origin without path, query, or fragment"
        ));
    }

    origin.set_path("/");
    let login_url = origin
        .join("api/user/login_by_device_token")
        .map_err(|err| anyhow!("failed to derive SN user login URL: {err}"))?
        .to_string();
    let responses_url = origin
        .join("api/v1/ai/")
        .map_err(|err| anyhow!("failed to derive SN AI responses URL: {err}"))?
        .to_string();
    Ok(SnAiProviderEndpoints {
        login_url,
        responses_url,
    })
}

pub(crate) fn reconcile_managed_sn_ai_provider(
    current: &Value,
    endpoints: std::result::Result<&SnAiProviderEndpoints, &anyhow::Error>,
    user_name: Option<&str>,
) -> Result<Option<Value>> {
    let mut next = current.clone();
    let Some(root) = next.as_object_mut() else {
        return Ok(None);
    };
    let Some(providers) = root.get_mut("providers").and_then(Value::as_array_mut) else {
        return Ok(None);
    };
    let (endpoints, user_name) = match (endpoints, user_name.map(str::trim)) {
        (Ok(endpoints), Some(user_name)) if !user_name.is_empty() => (endpoints, user_name),
        _ => return Ok(None),
    };
    let mut changed = false;
    for provider in providers.iter_mut().filter_map(Value::as_object_mut) {
        if provider
            .get("provider_instance_name")
            .and_then(Value::as_str)
            != Some(MANAGED_SN_PROVIDER_INSTANCE_NAME)
        {
            continue;
        }
        if provider.get("enabled").and_then(Value::as_bool) == Some(false) {
            return Ok(None);
        }
        if provider.get("provider_profile_id").and_then(Value::as_str) != Some("sn") {
            return Ok(None);
        }
        if provider.get("base_url").and_then(Value::as_str)
            != Some(endpoints.responses_url.as_str())
        {
            provider.insert(
                "base_url".to_string(),
                Value::String(endpoints.responses_url.clone()),
            );
            changed = true;
        }
        if provider.get("account").and_then(Value::as_str) != Some(user_name) {
            provider.insert("account".to_string(), Value::String(user_name.to_string()));
            changed = true;
        }
        let credentials = json!({
            "device_token_ref": {
                "runtime_ref": MANAGED_SN_DEVICE_TOKEN_REF
            }
        });
        if provider.get("credentials") != Some(&credentials) {
            provider.insert("credentials".to_string(), credentials);
            changed = true;
        }
        let Some(auth) = provider.get_mut("auth").and_then(Value::as_object_mut) else {
            return Ok(None);
        };
        if auth.get("mode").and_then(Value::as_str) != Some("dynamic_login")
            || auth.get("login_profile").and_then(Value::as_str) != Some("device_jwt")
        {
            return Ok(None);
        }
        if auth.get("login_endpoint").and_then(Value::as_str) != Some(endpoints.login_url.as_str())
        {
            auth.insert(
                "login_endpoint".to_string(),
                Value::String(endpoints.login_url.clone()),
            );
            changed = true;
        }
        return Ok(changed.then_some(next));
    }
    Ok(None)
}

fn managed_sn_ai_provider_instance(endpoints: &SnAiProviderEndpoints, user_name: &str) -> Value {
    json!({
        "provider_instance_name": MANAGED_SN_PROVIDER_INSTANCE_NAME,
        "provider_type": "cloud_api",
        "provider_profile_id": "sn",
        "provider_rules_id": "sn",
        "base_url": endpoints.responses_url,
        "credentials": {
            "device_token_ref": {
                "runtime_ref": MANAGED_SN_DEVICE_TOKEN_REF
            }
        },
        "auth": {
            "mode": "dynamic_login",
            "login_profile": "device_jwt",
            "login_endpoint": endpoints.login_url
        },
        "account": user_name,
        "enabled": true,
        "timeout_ms": DEFAULT_PROVIDER_TIMEOUT_MS,
    })
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct EnabledFeaturesSummary {
    #[serde(default)]
    pub llm_router: bool,
}

#[derive(Debug, Deserialize)]
pub struct StartConfigSummary {
    pub user_name: String,
    pub admin_password_hash: String,
    pub owner_document: OwnerDocument,
    pub zone_name: String, //zone hostname
    #[serde(default)]
    pub enabled_features: EnabledFeaturesSummary,
    #[serde(default)]
    pub domain_hosting: Option<DomainHosting>,
}

pub struct SystemConfigBuilder {
    entries: HashMap<String, String>,
}

impl SystemConfigBuilder {
    pub fn new(init_map: HashMap<String, String>) -> Self {
        Self { entries: init_map }
    }

    pub fn add_default_accounts(&mut self, config: &StartConfigSummary) -> Result<&mut Self> {
        let root_settings = UserSettings {
            user_type: UserType::Root,
            user_id: config.user_name.clone(),
            password: config.admin_password_hash.clone(),
            state: UserState::Active,
            res_pool_id: "default".to_string(),
            is_local: true,
            allow_password_change: None,
            allow_contact_edit: None,
            groups: Vec::new(),
            password_state: buckyos_api::PasswordState::Set,
        };
        self.insert_json("users/root/settings", &root_settings)?;

        let admin_key = format!("users/{}/settings", config.user_name);
        let admin_settings = UserSettings {
            user_type: UserType::Admin,
            user_id: config.user_name.clone(),
            password: config.admin_password_hash.clone(),
            state: UserState::Active,
            res_pool_id: "default".to_string(),
            is_local: true,
            allow_password_change: None,
            allow_contact_edit: None,
            groups: Vec::new(),
            password_state: buckyos_api::PasswordState::Set,
        };
        self.insert_json(&admin_key, &admin_settings)?;
        self.insert_json_if_absent(ZONE_OWNER_USER_ID_KEY, &config.user_name)?;
        self.append_policy(&format!("g, {}, admin", config.user_name))?;
        Ok(self)
    }

    pub fn add_user_doc(&mut self, config: &StartConfigSummary) -> Result<&mut Self> {
        let owner_config = config.owner_document.clone();
        if owner_config.name != config.user_name {
            return Err(anyhow!(
                "OwnerDocument name {} does not match start config user {}",
                owner_config.name,
                config.user_name
            ));
        }

        let key = format!("users/{}/doc", config.user_name);
        self.insert_json(&key, &owner_config)?;

        let profile = UserPrivateProfile::from(UserProfile {
            did: owner_config.id.clone(),
            name: Some(owner_config.name.clone()),
            display_name: Some(owner_config.display_name.clone()),
            avatar: owner_config.avatar.clone(),
            meta: owner_config.meta.clone(),
            headline: None,
            bio: None,
            location: None,
            organization: None,
            title: None,
            birthday: None,
            tags: Vec::new(),
            bkg_image: None,
            links: HashMap::new(),
            public_contacts: HashMap::new(),
            extra: owner_config.extra_info.clone(),
        });
        let profile_key = format!("users/{}/profile", config.user_name);
        self.insert_json_if_absent(&profile_key, &profile)?;
        Ok(self)
    }

    pub async fn add_default_apps(&mut self, _config: &StartConfigSummary) -> Result<&mut Self> {
        let install_settings = self.entries.get("system/install_settings");
        if install_settings.is_none() {
            return Err(anyhow!("system/install_settings not found"));
        }
        let install_settings: buckyos_api::SystemInstallSettings =
            serde_json::from_str(install_settings.unwrap())?;
        let _ = install_settings;

        Ok(self)
    }

    pub fn add_system_defaults(&mut self) -> Result<&mut Self> {
        let installed_at = buckyos_get_unix_timestamp();
        let release_channel = get_channel().to_string();
        let buckyos_info = BuckyOSInfo::from_runtime(
            get_version(),
            release_channel.as_str(),
            get_target(),
            installed_at,
        );
        buckyos_info.validate().map_err(anyhow::Error::msg)?;
        self.insert_json(BUCKYOS_INFO_KEY, &buckyos_info)?;
        self.insert_json(BUCKYOS_DEV_CONFIG_KEY, &BuckyOSDevConfig::default())?;
        self.insert_json_if_absent(APP_REGISTRY_KEY, &AppRegistry::default())?;
        Ok(self)
    }

    pub fn add_domain_hosting(&mut self, config: &StartConfigSummary) -> Result<&mut Self> {
        if let Some(hosting) = &config.domain_hosting {
            self.insert_json(DOMAIN_HOSTING_KEY, hosting)?;
        }
        Ok(self)
    }

    pub async fn add_control_panel(&mut self) -> Result<&mut Self> {
        // NOTE: scheduler loads any `services/<name>/spec` as `KernelServiceSpec`.
        // We follow the same pattern as other kernel-like services to make
        // control-panel available through the existing scheduling pipeline.
        let service_doc = generate_control_panel_service_doc();

        let mut config = build_kernel_service_spec(
            CONTROL_PANEL_SERVICE_UNIQUE_ID,
            CONTROL_PANEL_SERVICE_PORT,
            1,
            service_doc,
        )
        .await?;
        config.spec_config.buckets = buckyos_api::control_panel_bucket_decls();
        config.spec_config.storage_quota_mib = Some(buckyos_api::CONTROL_PANEL_STORAGE_QUOTA_MIB);

        self.insert_json("services/control-panel/spec", &config)?;
        Ok(self)
    }

    pub async fn add_verify_hub(&mut self, verify_hub_private_key: &str) -> Result<&mut Self> {
        self.entries.insert(
            "security/verify-hub/key".into(),
            verify_hub_private_key.to_string(),
        );

        let service_doc = generate_verify_hub_service_doc();

        let config = build_kernel_service_spec(VERIFY_HUB_UNIQUE_ID, 3300, 1, service_doc).await?;
        self.insert_json("services/verify-hub/spec", &config)?;

        Ok(self)
    }

    pub async fn add_scheduler(&mut self) -> Result<&mut Self> {
        let service_doc = generate_scheduler_service_doc();
        let config =
            build_kernel_service_spec(SCHEDULER_SERVICE_UNIQUE_ID, 3400, 1, service_doc).await?;
        self.insert_json("services/scheduler/spec", &config)?;
        Ok(self)
    }

    pub async fn add_task_mgr(&mut self) -> Result<&mut Self> {
        let service_doc = generate_task_manager_service_doc();
        let mut config = build_kernel_service_spec(
            TASK_MANAGER_SERVICE_UNIQUE_ID,
            TASK_MANAGER_SERVICE_PORT,
            1,
            service_doc,
        )
        .await?;
        config.spec_config.rdb_instances.insert(
            buckyos_api::TASK_MANAGER_RDB_INSTANCE_ID.to_string(),
            buckyos_api::task_manager_default_rdb_instance_config(),
        );
        // Task Dispatch Center rides in the same process/deployment unit but
        // owns an independent rdb instance (no shared tables/schema/joins).
        config.spec_config.rdb_instances.insert(
            buckyos_api::TASK_DISPATCHER_RDB_INSTANCE_ID.to_string(),
            buckyos_api::task_dispatcher_default_rdb_instance_config(),
        );
        self.insert_json("services/task-manager/spec", &config)?;
        Ok(self)
    }

    pub async fn add_kmsg(&mut self) -> Result<&mut Self> {
        let service_doc = generate_kmsg_service_doc();
        let config = build_kernel_service_spec(
            KMSG_SERVICE_UNIQUE_ID,
            KMSG_SERVICE_MAIN_PORT,
            1,
            service_doc,
        )
        .await?;
        self.insert_json("services/kmsg/spec", &config)?;
        Ok(self)
    }

    pub async fn add_klog(&mut self) -> Result<&mut Self> {
        let service_doc = generate_klog_service_doc();
        let config = build_klog_service_spec(service_doc).await?;
        self.insert_json("services/klog-service/spec", &config)?;
        self.insert_json_if_absent(
            "services/klog-service/settings",
            &default_klog_buckyos_settings(),
        )?;
        Ok(self)
    }

    pub async fn add_aicc(
        &mut self,
        config: &StartConfigSummary,
        zone_sn: Option<&str>,
    ) -> Result<&mut Self> {
        let service_doc = generate_aicc_service_doc();
        let mut service_spec = build_kernel_service_spec(
            AICC_SERVICE_UNIQUE_ID,
            AICC_SERVICE_SERVICE_PORT,
            1,
            service_doc,
        )
        .await?;
        service_spec.spec_config.rdb_instances.insert(
            buckyos_api::AICC_USAGE_LOG_RDB_INSTANCE_ID.to_string(),
            buckyos_api::aicc_usage_log_default_rdb_instance_config(),
        );
        service_spec.spec_config.buckets = buckyos_api::aicc_bucket_decls();
        service_spec.spec_config.storage_quota_mib = Some(buckyos_api::AICC_STORAGE_QUOTA_MIB);
        self.insert_json("services/aicc/spec", &service_spec)?;
        let sn_ai_provider_endpoints = if config.llm_router_enabled() {
            Some(derive_sn_ai_provider_endpoints(zone_sn)?)
        } else {
            None
        };
        if let Some(input) = self.entries.get("services/aicc/settings") {
            anyhow::ensure!(
                serde_json::from_str::<buckyos_api::StoredAiccSettings<Value>>(input).is_ok(),
                "invalid services/aicc/settings in the scheduler boot template: \
                 expected a JSON object with schema buckyos.aicc.settings.v1"
            );
            return Ok(self);
        }
        let settings =
            build_aicc_settings_with_endpoints(config, sn_ai_provider_endpoints.as_ref());
        self.insert_json(
            "services/aicc/settings",
            &buckyos_api::StoredAiccSettings::V1(settings),
        )?;
        Ok(self)
    }

    pub async fn add_msg_center(&mut self, config: &StartConfigSummary) -> Result<&mut Self> {
        let service_doc = generate_msg_center_service_doc();
        let mut service_spec = build_kernel_service_spec(
            MSG_CENTER_SERVICE_UNIQUE_ID,
            MSG_CENTER_SERVICE_PORT,
            1,
            service_doc,
        )
        .await?;
        service_spec.spec_config.rdb_instances.insert(
            buckyos_api::MSG_CENTER_RDB_INSTANCE_ID.to_string(),
            buckyos_api::msg_center_default_rdb_instance_config(),
        );
        service_spec.spec_config.buckets = buckyos_api::msg_center_bucket_decls();
        service_spec.spec_config.storage_quota_mib =
            Some(buckyos_api::MSG_CENTER_STORAGE_QUOTA_MIB);
        self.insert_json("services/msg-center/spec", &service_spec)?;
        let settings = build_msg_center_settings(config);
        self.insert_settings_if_absent(
            buckyos_api::MSG_CENTER_SETTINGS_KEY,
            &settings,
            MsgCenterSettings::parse,
        )?;
        Ok(self)
    }

    pub async fn add_workflow(&mut self) -> Result<&mut Self> {
        let service_doc = generate_workflow_service_doc();
        let mut config = build_kernel_service_spec(
            WORKFLOW_SERVICE_UNIQUE_ID,
            WORKFLOW_SERVICE_PORT,
            1,
            service_doc,
        )
        .await?;
        config.spec_config.buckets = buckyos_api::workflow_bucket_decls();
        self.insert_json("services/workflow/spec", &config)?;
        Ok(self)
    }

    pub fn add_gateway_settings(&mut self) -> Result<&mut Self> {
        let settings = ZoneGatewaySettings {
            shortcuts: HashMap::from([(
                "_".to_string(),
                ShortcutTarget::System {
                    service_id: "control-panel".to_string(),
                },
            )]),
            ..Default::default()
        };
        self.insert_json(buckyos_api::ZONE_GATEWAY_SETTINGS_KEY, &settings)?;
        Ok(self)
    }

    pub async fn add_repo_service(&mut self) -> Result<&mut Self> {
        let service_doc = generate_repo_service_doc();
        let mut config =
            build_kernel_service_spec(REPO_SERVICE_UNIQUE_ID, 4000, 1, service_doc).await?;
        config.spec_config.rdb_instances.insert(
            buckyos_api::REPO_SERVICE_RDB_INSTANCE_ID.to_string(),
            buckyos_api::repo_service_default_rdb_instance_config(),
        );
        config.spec_config.buckets = buckyos_api::repo_service_bucket_decls();
        config.spec_config.storage_quota_mib = Some(buckyos_api::REPO_SERVICE_STORAGE_QUOTA_MIB);
        self.insert_json("services/repo-service/spec", &config)?;
        Ok(self)
    }

    pub async fn add_nfs_server(&mut self) -> Result<&mut Self> {
        let service_doc = generate_nfs_server_doc();
        let mut config = build_kernel_service_spec(
            NFS_SERVER_UNIQUE_ID,
            NFS_SERVER_SERVICE_PORT,
            1,
            service_doc,
        )
        .await?;
        // NFSP is a zone-level protocol: the gateway exposes it at the root
        // `/nfs/v1/*` path (see boot_gateway.yaml get_service_info_from_req),
        // not under /kapi/<service>; the NDM protocols `/ndm/*` go to this
        // service the same way. Keep the spec metadata in sync.
        if let Some(expose) = config.spec_config.expose_config.get_mut("www") {
            expose.route = ServiceExposeRouteConfig::Web {
                sub_hostname: Vec::new(),
                expose_uri: Some("/nfs/v1".to_string()),
            };
        }
        config.spec_config.rdb_instances.insert(
            buckyos_api::BUCKET_INDEX_RDB_INSTANCE_ID.to_string(),
            buckyos_api::bucket_index_rdb_instance_config(),
        );
        config.spec_config.buckets = buckyos_api::nfs_server_bucket_decls();
        config.spec_config.storage_quota_mib = Some(buckyos_api::NFS_SERVER_STORAGE_QUOTA_MIB);
        self.insert_json("services/nfs-server/spec", &config)?;

        let settings = NfsServerSettings::default();
        self.insert_settings_if_absent(
            "services/nfs-server/settings",
            &settings,
            NfsServerSettings::parse,
        )?;
        Ok(self)
    }

    pub async fn add_aiworkspace(&mut self) -> Result<&mut Self> {
        let service_doc = generate_aiworkspace_doc();
        // reached through the generic /kapi/aiworkspace gateway route
        let mut config = build_kernel_service_spec(
            AIWORKSPACE_UNIQUE_ID,
            AIWORKSPACE_SERVICE_PORT,
            1,
            service_doc,
        )
        .await?;
        config.spec_config.buckets = buckyos_api::aiworkspace_bucket_decls();
        config.spec_config.storage_quota_mib = Some(buckyos_api::AIWORKSPACE_STORAGE_QUOTA_MIB);
        self.insert_json("services/aiworkspace/spec", &config)?;

        let settings = AiWorkspaceSettings::default();
        self.insert_settings_if_absent(
            "services/aiworkspace/settings",
            &settings,
            AiWorkspaceSettings::parse,
        )?;
        Ok(self)
    }

    pub async fn add_homestation(&mut self) -> Result<&mut Self> {
        let service_doc = generate_homestation_doc();
        // owner kRPC through the generic /kapi/homestation route; the zone-level /home/
        // protocol paths are forwarded by boot_gateway.yaml
        let mut config = build_kernel_service_spec(
            HOMESTATION_UNIQUE_ID,
            HOMESTATION_SERVICE_PORT,
            1,
            service_doc,
        )
        .await?;
        config.spec_config.rdb_instances.insert(
            buckyos_api::HOMESTATION_RDB_INSTANCE_ID.to_string(),
            buckyos_api::homestation_default_rdb_instance_config(),
        );
        config.spec_config.buckets = buckyos_api::homestation_bucket_decls();
        config.spec_config.storage_quota_mib = Some(buckyos_api::HOMESTATION_STORAGE_QUOTA_MIB);
        self.insert_json("services/homestation/spec", &config)?;

        let settings = HomeStationSettings::default();
        self.insert_settings_if_absent(
            "services/homestation/settings",
            &settings,
            HomeStationSettings::parse,
        )?;
        Ok(self)
    }

    pub async fn add_local_models(&mut self) -> Result<&mut Self> {
        let service_doc = AppDoc::builder(
            buckyos_api::AppType::Service,
            buckyos_api::LOCAL_MODELS_UNIQUE_ID,
            env!("CARGO_PKG_VERSION"),
            "did:bns:buckyos",
            &name_lib::DID::new("bns", "buckyos"),
        )
        .show_name("Local Models Service")
        .selector_type(buckyos_api::SelectorType::Single)
        .build()
        .map_err(|e| anyhow!("local-models doc: {e}"))?;
        let config = build_kernel_service_spec(
            buckyos_api::LOCAL_MODELS_UNIQUE_ID,
            buckyos_api::LOCAL_MODELS_SERVICE_PORT,
            1,
            service_doc,
        )
        .await?;
        self.insert_json("services/local-models/spec", &config)?;
        Ok(self)
    }

    pub fn append_policy(&mut self, policy: &str) -> Result<&mut Self> {
        let policy_str = self.entries.get("system/rbac/policy");
        if policy_str.is_none() {
            self.entries
                .insert("system/rbac/policy".to_string(), policy.to_string());
            return Ok(self);
        }
        let policy_str = policy_str.unwrap();
        let new_policy_str = format!("{}\n{}", policy_str, policy);
        self.entries
            .insert("system/rbac/policy".to_string(), new_policy_str);
        Ok(self)
    }

    pub fn add_node(&mut self, ood_name: &str) -> Result<&mut Self> {
        let config = NodeConfig {
            node_id: ood_name.to_string(),
            node_did: format!("did:bns:{ood_name}"),
            kernel: HashMap::new(),
            apps: HashMap::new(),
            frame_services: HashMap::new(),
            state: NodeState::Running,
            executor: None,
            ext_tools: Default::default(),
        };
        self.insert_json(&format!("nodes/{}/config", ood_name), &config)?;

        let gateway_config = json!({});
        self.insert_json(
            &format!("nodes/{}/gateway_config", ood_name),
            &gateway_config,
        )?;

        let gateway_info = json!({});
        self.insert_json(&format!("nodes/{}/gateway_info", ood_name), &gateway_info)?;

        self.append_policy(&format!("g, {ood_name}, ood"))?;
        self.insert_json_if_absent(buckyos_api::DEFAULT_DEVICE_KEY, &json!(ood_name))?;
        Ok(self)
    }

    pub fn add_boot_config(
        &mut self,
        _config: &StartConfigSummary,
        verify_hub_public_key: &Jwk,
        zone_document: &str,
    ) -> Result<&mut Self> {
        let public_key_value = verify_hub_public_key.clone();
        let verify_hub_info = VerifyHubInfo {
            public_key: public_key_value,
        };
        let mut boot_config = ZoneConfig::new(zone_document.to_string());
        boot_config.verify_hub_info = Some(verify_hub_info);
        info!(
            "add_boot_config: boot_config: {}",
            serde_json::to_string_pretty(&boot_config)?
        );
        self.insert_json("boot/config", &boot_config)?;
        Ok(self)
    }

    pub fn build(self) -> HashMap<String, String> {
        self.entries
    }

    fn insert_json<T: ?Sized + serde::Serialize>(&mut self, key: &str, value: &T) -> Result<()> {
        let content = serde_json::to_string_pretty(value)?;
        self.entries.insert(key.to_string(), content);
        Ok(())
    }

    fn insert_json_if_absent<T: ?Sized + serde::Serialize>(
        &mut self,
        key: &str,
        value: &T,
    ) -> Result<()> {
        if self.entries.contains_key(key) {
            return Ok(());
        }
        self.insert_json(key, value)
    }

    /// A service's settings, unless the boot template gives them; then those must read.
    fn insert_settings_if_absent<T: serde::Serialize>(
        &mut self,
        key: &str,
        value: &T,
        parse: fn(&str) -> std::result::Result<T, String>,
    ) -> Result<()> {
        match self.entries.get(key) {
            Some(seeded) => parse(seeded)
                .map(|_| ())
                .map_err(|e| anyhow!("the scheduler boot template: {e}")),
            None => self.insert_json(key, value),
        }
    }
}

fn trim_to_option(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// The Telegram tunnel instance's transport DID (DELIVERY_QUEUE owner).
fn resolve_telegram_transport_did(config: &StartConfigSummary) -> String {
    config
        .zone_name
        .strip_prefix("did:web:")
        .map(|zone_host| format!("did:web:tg-tunnel.{}", zone_host))
        .unwrap_or_else(|| buckyos_api::MSG_CENTER_DEFAULT_TG_TUNNEL_DID.to_string())
}

fn build_aicc_settings_with_endpoints(
    config: &StartConfigSummary,
    sn_ai_provider_endpoints: Option<&SnAiProviderEndpoints>,
) -> Value {
    let mut providers = Vec::new();
    if config.llm_router_enabled() {
        let endpoints = sn_ai_provider_endpoints
            .expect("SN AI endpoints are validated before building enabled provider settings");
        providers.push(managed_sn_ai_provider_instance(
            endpoints,
            config.user_name.as_str(),
        ));
    }

    json!({ "providers": providers })
}

fn build_msg_center_settings(config: &StartConfigSummary) -> MsgCenterSettings {
    MsgCenterSettings {
        telegram_tunnel: TelegramTunnelSettings {
            transport_did: resolve_telegram_transport_did(config),
            gateway: TelegramGatewaySettings {
                mode: TelegramGatewayMode::BotApi,
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    }
}

async fn build_kernel_service_spec(
    pkg_name: &str,
    port: u16,
    expected_instance_count: u32,
    mut service_doc: AppDoc,
) -> Result<KernelServiceSpec> {
    let _service_did = PackageId::unique_name_to_did(pkg_name);
    attach_current_platform_service_pkg(&mut service_doc, pkg_name);

    let mut install_config = ServiceSpecConfig::default();
    let service_expose_config = ServiceExposeConfig {
        route: ServiceExposeRouteConfig::Web {
            sub_hostname: Vec::new(),
            expose_uri: Some(format!("/kapi/{}", pkg_name)),
        },
        scope: String::new(),
        allow_guest: false,
        bind_address: None,
    };
    install_config.service_config.insert(
        "www".to_string(),
        ServiceEndpointConfig {
            protocol: ServiceProtocol::Http,
            inner_port: port,
        },
    );
    install_config
        .expose_config
        .insert("www".to_string(), service_expose_config);

    Ok(KernelServiceSpec {
        service_doc,
        app_index: 0,
        enable: true,
        expected_instance_count,
        state: ServiceState::default(),
        spec_config: install_config,
    })
}

async fn build_klog_service_spec(service_doc: AppDoc) -> Result<KernelServiceSpec> {
    let mut config =
        build_kernel_service_spec(KLOG_SERVICE_UNIQUE_ID, KLOG_SERVICE_PORT, 1, service_doc)
            .await?;
    // Declared so that the scheduler can publish them in cluster_route_map; the cluster planes
    // are reached through node-gateway only and get no expose_config.
    for (name, inner_port) in [
        (KLOG_CLUSTER_RAFT_SERVICE_NAME, KLOG_CLUSTER_RAFT_PORT),
        (KLOG_CLUSTER_INTER_SERVICE_NAME, KLOG_CLUSTER_INTER_PORT),
        (KLOG_CLUSTER_ADMIN_SERVICE_NAME, KLOG_CLUSTER_ADMIN_PORT),
    ] {
        config.spec_config.service_config.insert(
            name.to_string(),
            ServiceEndpointConfig {
                protocol: ServiceProtocol::Http,
                inner_port,
            },
        );
    }
    Ok(config)
}

fn attach_current_platform_service_pkg(service_doc: &mut AppDoc, service_id: &str) {
    let current_pkg = SubPkgDesc::new(service_id.to_string());

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        if service_doc.pkg_list.amd64_linux_app.is_none() {
            service_doc.pkg_list.amd64_linux_app = Some(current_pkg);
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        if service_doc.pkg_list.aarch64_linux_app.is_none() {
            service_doc.pkg_list.aarch64_linux_app = Some(current_pkg);
        }
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        if service_doc.pkg_list.amd64_win_app.is_none() {
            service_doc.pkg_list.amd64_win_app = Some(current_pkg);
        }
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        if service_doc.pkg_list.aarch64_win_app.is_none() {
            service_doc.pkg_list.aarch64_win_app = Some(current_pkg);
        }
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        if service_doc.pkg_list.amd64_apple_app.is_none() {
            service_doc.pkg_list.amd64_apple_app = Some(current_pkg);
        }
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        if service_doc.pkg_list.aarch64_apple_app.is_none() {
            service_doc.pkg_list.aarch64_apple_app = Some(current_pkg);
        }
    }
}

impl TryFrom<&Value> for StartConfigSummary {
    type Error = anyhow::Error;

    fn try_from(value: &Value) -> Result<Self> {
        buckyos_api::validate_start_config_schema(value).map_err(anyhow::Error::msg)?;
        let owner_document: OwnerDocument = serde_json::from_value(
            value
                .get("owner_document")
                .cloned()
                .ok_or_else(|| anyhow!("start_config.json missing owner_document"))?,
        )
        .map_err(|e| anyhow!("Failed to parse OwnerDocument: {}", e))?;
        let sn_active_code = value
            .get("sn_active_code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut enabled_features: EnabledFeaturesSummary = serde_json::from_value(
            value
                .get("enabled_features")
                .cloned()
                .unwrap_or_else(|| json!({})),
        )
        .map_err(|e| anyhow!("Failed to parse enabled_features: {}", e))?;
        if !enabled_features.llm_router && trim_to_option(sn_active_code.as_str()).is_some() {
            enabled_features.llm_router = true;
        }
        Ok(Self {
            user_name: value
                .get("user_name")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("start_config.json missing user_name"))?
                .to_string(),
            admin_password_hash: value
                .get("admin_password_hash")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("start_config.json missing admin_password_hash"))?
                .to_string(),
            owner_document,
            zone_name: value
                .get("zone_name")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("start_config.json missing zone_name"))?
                .to_string(),
            enabled_features,
            domain_hosting: parse_domain_hosting(value)?,
        })
    }
}

fn parse_domain_hosting(start_config: &Value) -> Result<Option<DomainHosting>> {
    let Some(value) = start_config.get(START_CONFIG_DOMAIN_HOSTING) else {
        return Ok(None);
    };
    let hosting: DomainHosting = serde_json::from_value(value.clone())
        .map_err(|err| anyhow!("invalid domain_hosting in start_config.json: {err}"))?;
    hosting
        .validate()
        .map_err(|err| anyhow!("invalid domain_hosting in start_config.json: {err}"))?;
    let access_hostname = start_config.get("access_hostname").and_then(Value::as_str);
    if access_hostname != Some(hosting.domain.as_str()) {
        return Err(anyhow!(
            "domain_hosting in start_config.json is for {}, access_hostname is {:?}",
            hosting.domain,
            access_hostname
        ));
    }
    Ok(Some(hosting))
}

impl StartConfigSummary {
    pub fn from_value(value: &Value) -> Result<Self> {
        Self::try_from(value)
    }

    pub fn llm_router_enabled(&self) -> bool {
        self.enabled_features.llm_router
    }
}

#[cfg(test)]
mod beta22_tests {
    use super::*;
    use buckyos_api::AppId;

    fn assert_no_legacy_aicc_fields(value: &Value) {
        match value {
            Value::Object(fields) => {
                for (field, value) in fields {
                    assert!(
                        !matches!(
                            field.as_str(),
                            "provider_driver"
                                | "instance_id"
                                | "api_key"
                                | "instances"
                                | "models"
                                | "features"
                                | "alias_map"
                        ),
                        "legacy AICC field `{field}` remains in {value}"
                    );
                    assert_no_legacy_aicc_fields(value);
                }
            }
            Value::Array(values) => {
                for value in values {
                    assert_no_legacy_aicc_fields(value);
                }
            }
            _ => {}
        }
    }

    fn assert_canonical_aicc_settings(value: &Value) {
        assert_no_legacy_aicc_fields(value);
        let root = value.as_object().unwrap();
        assert!(root
            .keys()
            .all(|field| matches!(field.as_str(), "providers" | "routing")));
        for provider in root["providers"].as_array().unwrap() {
            assert!(provider["provider_instance_name"].is_string());
            assert!(provider["provider_profile_id"].is_string());
            assert!(
                provider.get("protocol_adapter_id").is_none_or(Value::is_string),
                "a Known Provider takes its protocol clients from the catalog"
            );
            assert!(provider["base_url"].is_string());
            let credentials: buckyos_api::ProviderCredentials =
                serde_json::from_value(provider["credentials"].clone())
                    .expect("AICC provider credentials must match the shared API schema");
            assert!(!credentials.is_empty());
            assert!(credentials
                .values()
                .any(|credential| !credential.value().is_empty()));
        }
    }

    fn start_config_value() -> Value {
        json!({
            "schema": buckyos_api::START_CONFIG_SCHEMA,
            "user_name": "alice",
            "admin_password_hash": "hashed",
            "owner_document": {
                "@context": [
                    "https://www.w3.org/ns/did/v1",
                    "https://buckyos.org/ns/owner/v1"
                ],
                "id": "did:bns:alice",
                "verificationMethod": [{
                    "type": "Ed25519VerificationKey2020",
                    "id": "#main_key",
                    "controller": "did:bns:alice",
                    "publicKeyJwk": {
                        "kty": "OKP",
                        "crv": "Ed25519",
                        "x": "mWQ4l0Q4v0m2lj9g0WW4MZ6z9M0D7u2xN3Zf3nq4Lys"
                    }
                }],
                "authentication": ["#main_key"],
                "assertion_method": ["#main_key"],
                "capabilityInvocation": ["#main_key"],
                "exp": 4102444800u64,
                "iat": 1700000000u64,
                "name": "alice",
                "display_name": "Alice"
            },
            "zone_name": "did:web:alice.example.com",
            "access_hostname": "alice.example.com"
        })
    }

    fn start_config() -> StartConfigSummary {
        StartConfigSummary::from_value(&start_config_value()).unwrap()
    }

    #[tokio::test]
    async fn generated_kernel_service_uses_system_service_package_id() {
        let spec = build_kernel_service_spec(
            VERIFY_HUB_UNIQUE_ID,
            3300,
            1,
            generate_verify_hub_service_doc(),
        )
        .await
        .unwrap();
        let packages = spec.service_doc.pkg_list.iter();
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].1.pkg_id, VERIFY_HUB_UNIQUE_ID);
    }

    #[tokio::test]
    async fn bootstrap_preserves_preinstall_seed_without_execution_or_registry_allocation() {
        let config = start_config();
        let app_id = AppId::parse("app.buckyos.bns.did").unwrap();
        let preinstall = buckyos_api::PreInstallAppConfig {
            schema_version: buckyos_api::PRE_INSTALL_APP_SCHEMA_VERSION,
            pikg_path: "data/cache/app.buckyos.bns.did-1.0.0.pikg".to_string(),
            install_plan: buckyos_api::PreInstallPlanSeed::default(),
            desktop_shortcut: None,
        };
        let mut builder = SystemConfigBuilder::new(HashMap::from([(
            "system/install_settings".to_string(),
            serde_json::to_string(&buckyos_api::SystemInstallSettings {
                pre_install_apps: HashMap::from([(app_id.to_string(), preinstall)]),
                agent_templates: HashMap::new(),
            })
            .unwrap(),
        )]));
        builder.add_system_defaults().unwrap();
        builder.add_default_apps(&config).await.unwrap();

        let registry: AppRegistry =
            serde_json::from_str(builder.entries.get(APP_REGISTRY_KEY).unwrap()).unwrap();
        assert!(registry.apps.is_empty());
        assert!(registry.instances.is_empty());
        assert!(!builder.entries.keys().any(|key| key.starts_with("users/")
            && key.contains("/apps/")
            && key.ends_with("/spec")));
        let records = builder
            .entries
            .iter()
            .filter(|(key, _)| key.starts_with("system/scheduler/install_plan_executions/"))
            .collect::<Vec<_>>();
        assert!(records.is_empty());
        let persisted: buckyos_api::SystemInstallSettings =
            serde_json::from_str(builder.entries.get("system/install_settings").unwrap()).unwrap();
        assert_eq!(persisted.pre_install_apps.len(), 1);
    }

    #[test]
    fn msg_center_settings_enable_bot_api_without_bindings() {
        let settings = serde_json::to_value(build_msg_center_settings(&start_config())).unwrap();
        assert_eq!(
            settings,
            json!({
                "schema": buckyos_api::MSG_CENTER_SETTINGS_SCHEMA,
                "telegram_tunnel": {
                    "enabled": true,
                    "transport_did": "did:web:tg-tunnel.alice.example.com",
                    "tunnel_instance_id": "tg-main-tunnel",
                    "supports_ingress": true,
                    "supports_egress": true,
                    "gateway": {"mode": "bot_api"},
                    "bindings": []
                }
            })
        );
        MsgCenterSettings::parse(&settings.to_string()).unwrap();
    }

    #[test]
    fn domain_hosting_of_the_start_config_becomes_the_zone_setting() {
        let mut builder = SystemConfigBuilder::new(HashMap::new());
        builder.add_domain_hosting(&start_config()).unwrap();
        assert!(!builder.entries.contains_key(DOMAIN_HOSTING_KEY));

        for hosting in [
            json!({"schema_version": 1, "mode": "sn", "certificate": "acme", "domain": "alice.example.com"}),
            json!({"schema_version": 1, "mode": "manual", "certificate": "upload", "domain": "alice.example.com"}),
            json!({
                "schema_version": 1, "mode": "dns_api", "certificate": "acme", "domain": "alice.example.com",
                "provider": "cloudflare", "credential_id": "alice-example-com",
                "acme_issuer": "https://acme-staging-v02.api.letsencrypt.org/directory"
            }),
        ] {
            let mut value = start_config_value();
            value["domain_hosting"] = hosting.clone();
            let config = StartConfigSummary::from_value(&value).unwrap();
            let mut builder = SystemConfigBuilder::new(HashMap::new());
            builder.add_domain_hosting(&config).unwrap();
            let stored: Value =
                serde_json::from_str(&builder.entries[DOMAIN_HOSTING_KEY]).unwrap();
            assert_eq!(stored, hosting);
        }

        for hosting in [
            json!({"schema_version": 1, "mode": "manual", "certificate": "acme", "domain": "alice.example.com"}),
            json!({"schema_version": 1, "mode": "sn", "certificate": "acme", "domain": "other.example.com"}),
            json!({"schema_version": 1, "mode": "sn", "certificate": "acme", "domain": "alice.example.com", "token": "x"}),
            json!({"mode": "sn", "certificate": "acme", "domain": "alice.example.com"}),
        ] {
            let mut value = start_config_value();
            value["domain_hosting"] = hosting;
            let error = StartConfigSummary::from_value(&value).unwrap_err().to_string();
            assert!(error.contains("domain_hosting"), "{error}");
        }
        let mut value = start_config_value();
        value["domain_hosting"] =
            json!({"schema_version": 1, "mode": "sn", "certificate": "acme", "domain": "alice.example.com"});
        value.as_object_mut().unwrap().remove("access_hostname");
        assert!(StartConfigSummary::from_value(&value).is_err());
    }

    #[tokio::test]
    async fn llm_router_adds_the_sn_provider_from_the_zone_sn() {
        for (extra, expected) in [
            (json!({}), 0),
            (json!({"enabled_features": {"llm_router": true}}), 1),
            (json!({"sn_active_code": "invite"}), 1),
        ] {
            let mut value = start_config_value();
            value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let config = StartConfigSummary::from_value(&value).unwrap();
            let mut builder = SystemConfigBuilder::new(HashMap::new());
            builder.add_aicc(&config, Some("sn.buckyos.ai")).await.unwrap();
            let buckyos_api::StoredAiccSettings::V1(settings) =
                serde_json::from_str::<buckyos_api::StoredAiccSettings<Value>>(
                    &builder.entries["services/aicc/settings"],
                )
                .unwrap();
            let providers = settings["providers"].as_array().unwrap();
            assert_eq!(providers.len(), expected, "{value}");
            assert!(providers.iter().all(|provider| provider["provider_profile_id"] == "sn"));
        }
    }

    #[test]
    fn aicc_empty_settings_use_canonical_provider_array() {
        let settings = build_aicc_settings_with_endpoints(&start_config(), None);

        assert_eq!(settings, json!({"providers": []}));
        assert_canonical_aicc_settings(&settings);
    }

    #[tokio::test]
    async fn aicc_boot_override_requires_the_explicit_schema_before_writing_system_config() {
        let key = "services/aicc/settings";
        let example = include_str!("../../../dev_configs/aicc.json");
        let mut builder = SystemConfigBuilder::new(HashMap::from([(key.into(), example.into())]));
        builder.add_aicc(&start_config(), None).await.unwrap();
        assert_eq!(builder.entries[key], example);
        for invalid in [
            r#"{"schema":"buckyos.aicc.settings.v2","providers":[]}"#,
            r#"{"providers":[]}"#,
            r#"{"providers":["not-for-logs"]"#,
        ] {
            let mut builder =
                SystemConfigBuilder::new(HashMap::from([(key.into(), invalid.into())]));
            let error = builder
                .add_aicc(&start_config(), None)
                .await
                .err()
                .unwrap()
                .to_string();
            assert!(error.contains(key));
            assert!(error.contains("buckyos.aicc.settings.v1"));
            assert!(!error.contains("not-for-logs"));
        }
    }

    #[tokio::test]
    async fn service_settings_from_the_boot_template_must_read() {
        let key = buckyos_api::MSG_CENTER_SETTINGS_KEY;
        let example = include_str!("../../../dev_configs/msg_center.json");
        let mut builder = SystemConfigBuilder::new(HashMap::from([(key.into(), example.into())]));
        builder.add_msg_center(&start_config()).await.unwrap();
        assert_eq!(builder.entries[key], example);
        let unmarked = r#"{"telegram_tunnel":{"enabled":false}}"#;
        let mut builder = SystemConfigBuilder::new(HashMap::from([(key.into(), unmarked.into())]));
        let error = builder.add_msg_center(&start_config()).await.err().unwrap().to_string();
        assert!(error.contains(key) && error.contains(buckyos_api::MSG_CENTER_SETTINGS_SCHEMA));
        let sample: toml::Value =
            toml::from_str(include_str!("../../../rootfs/etc/scheduler/buckyos_boot.toml.sample")).unwrap();
        MsgCenterSettings::parse(sample[key].as_str().unwrap()).unwrap();
        let template: toml::Value =
            toml::from_str(include_str!("../../../rootfs/etc/scheduler/boot.template.toml")).unwrap();
        ZoneGatewaySettings::parse(template[buckyos_api::ZONE_GATEWAY_SETTINGS_KEY].as_str().unwrap()).unwrap();
    }

    #[test]
    fn checked_in_aicc_dev_and_rootfs_settings_are_canonical() {
        let dev: Value = serde_json::from_str(include_str!("../../../dev_configs/aicc.json"))
            .expect("dev AICC settings must be valid JSON");
        let buckyos_api::StoredAiccSettings::V1(dev) = serde_json::from_value(dev).unwrap();
        assert_canonical_aicc_settings(&dev);

        let rootfs: toml::Value = toml::from_str(include_str!(
            "../../../rootfs/etc/scheduler/buckyos_boot.toml.sample"
        ))
        .expect("rootfs boot sample must be valid TOML");
        let raw = rootfs["services/aicc/settings"]
            .as_str()
            .expect("rootfs boot sample must contain AICC settings");
        let buckyos_api::StoredAiccSettings::V1(settings) = serde_json::from_str(raw)
            .expect("rootfs AICC settings must match the persisted schema");
        assert_canonical_aicc_settings(&settings);
    }

    #[test]
    fn aicc_settings_add_canonical_managed_sn_provider() {
        let mut config = start_config();
        config.enabled_features.llm_router = true;
        let endpoints = derive_sn_ai_provider_endpoints(Some("sn.buckyos.ai")).unwrap();

        let settings = build_aicc_settings_with_endpoints(&config, Some(&endpoints));
        let provider = &settings["providers"][0];

        assert_eq!(provider["provider_profile_id"], "sn");
        assert!(provider.get("protocol_adapter_id").is_none());
        assert_eq!(provider["auth"]["mode"], "dynamic_login");
        assert_eq!(provider["auth"]["login_profile"], "device_jwt");
        assert_eq!(provider["account"], "alice");
        assert_eq!(
            provider["credentials"]["device_token_ref"]["runtime_ref"],
            MANAGED_SN_DEVICE_TOKEN_REF
        );
        assert_canonical_aicc_settings(&settings);
    }

    #[test]
    fn reconcile_does_not_activate_unrequested_sn_router() {
        let endpoints = derive_sn_ai_provider_endpoints(Some("sn.buckyos.ai")).unwrap();

        let reconciled = reconcile_managed_sn_ai_provider(
            &json!({"providers": []}),
            Ok(&endpoints),
            Some("did:bns:alice"),
        )
        .unwrap();

        assert!(reconciled.is_none());
    }

    #[test]
    fn reconcile_updates_only_the_canonical_managed_sn_provider() {
        let old_endpoints = derive_sn_ai_provider_endpoints(Some("old-sn.buckyos.ai")).unwrap();
        let endpoints = derive_sn_ai_provider_endpoints(Some("sn.buckyos.ai")).unwrap();
        let mut current = json!({
            "providers": [
                managed_sn_ai_provider_instance(&old_endpoints, "old-user"),
                {
                    "provider_instance_name": "custom-sn",
                    "provider_type": "cloud_api",
                    "provider_profile_id": "sn",
                    "provider_rules_id": "sn",
                    "base_url": "https://custom.example/v1",
                    "credentials": {"api_token": {"inline_secret": "secret"}},
                    "enabled": true
                }
            ]
        });
        current["providers"][0]["credentials"] = json!({
            "device_token_ref": MANAGED_SN_DEVICE_TOKEN_REF
        });

        let reconciled =
            reconcile_managed_sn_ai_provider(&current, Ok(&endpoints), Some("did:bns:alice"))
                .unwrap()
                .unwrap();

        assert_eq!(
            reconciled["providers"][0]["base_url"],
            endpoints.responses_url
        );
        assert_eq!(
            reconciled["providers"][0]["auth"]["login_endpoint"],
            endpoints.login_url
        );
        assert_eq!(reconciled["providers"][0]["account"], "did:bns:alice");
        assert_eq!(
            reconciled["providers"][0]["credentials"]["device_token_ref"]["runtime_ref"],
            MANAGED_SN_DEVICE_TOKEN_REF
        );
        assert_canonical_aicc_settings(&reconciled);
        assert_eq!(
            reconciled["providers"][1]["base_url"],
            "https://custom.example/v1"
        );
    }

    #[test]
    fn reconcile_preserves_explicitly_disabled_sn_router() {
        let endpoints = derive_sn_ai_provider_endpoints(Some("sn.buckyos.ai")).unwrap();
        let mut provider = managed_sn_ai_provider_instance(&endpoints, "did:bns:alice");
        provider["enabled"] = json!(false);
        let current = json!({"providers": [provider]});

        let reconciled =
            reconcile_managed_sn_ai_provider(&current, Ok(&endpoints), Some("did:bns:alice"))
                .unwrap();

        assert!(reconciled.is_none());
    }

    #[test]
    fn reconcile_keeps_managed_config_when_endpoint_is_temporarily_invalid() {
        let endpoints = derive_sn_ai_provider_endpoints(Some("sn.example")).unwrap();
        let current = json!({
            "providers": [managed_sn_ai_provider_instance(&endpoints, "did:bns:alice")]
        });
        let endpoint_error = anyhow!("temporary endpoint error");

        let reconciled =
            reconcile_managed_sn_ai_provider(&current, Err(&endpoint_error), None).unwrap();

        assert!(reconciled.is_none());
    }
}
