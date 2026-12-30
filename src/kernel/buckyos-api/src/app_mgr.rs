//system control panel client

use crate::{
    AppDoc, AppId, AppInstanceId, DeploymentPackage, InstanceVolumeConfig, NodeExecutionSpec,
    PermissionItem, RdbInstanceConfig, ServiceProtocol, SubPkgDesc, TaskId,
    NODE_EXECUTION_SPEC_SCHEMA_VERSION,
};
use ::kRPC::*;
use name_lib::DID;
use ndn_lib::ObjId;
use package_lib::PackageId;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

pub const SERVICE_INSTANCE_INFO_UPDATE_INTERVAL: u64 = 30;

pub const KNOWN_SERVICE_WWW: (&str, u16) = ("www", 80);
pub const KNOWN_SERVICE_HTTP: (&str, u16) = ("http", 80);
pub const KNOWN_SERVICE_HTTPS: (&str, u16) = ("https", 443);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeploymentIdentity {
    pub app_instance_id: AppInstanceId,
    pub task_id: TaskId,
    pub app_doc_object_id: ObjId,
    pub spec_generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pikg_digest: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentHealth {
    Unknown,
    Healthy,
    Unhealthy,
    Materialized,
    GatewayReady,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeploymentError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StaticWebDeploymentEvidence {
    pub deployment: DeploymentIdentity,
    pub node_id: String,
    pub content_id: String,
    pub gateway_config_generation: String,
    pub materialized_at: u64,
    pub gateway_ready_at: u64,
    pub observed_at: u64,
    pub expires_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployment_error: Option<DeploymentError>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ServiceState {
    New,
    Running,
    Stopped,
    Stopping,
    Restarting,
    Updating,
    Deleted,
}

impl Default for ServiceState {
    fn default() -> Self {
        ServiceState::New
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum ServiceInstanceState {
    //InstllDeps,Updating... any maintanence state
    Deploying,
    NotExist,
    Exited,
    Started,
    Stopped,
}

//用于上报给调度器的实例信息
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ServiceInstanceReportInfo {
    pub node_id: String,
    pub node_did: DID,
    pub state: ServiceInstanceState,
    pub service_ports: HashMap<String, u16>,
    pub last_update_time: u64,
    pub start_time: u64,
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployment: Option<DeploymentIdentity>,
    pub instance_epoch: String,
    pub node_session_id: String,
    pub observed_at: u64,
    pub expires_at: u64,
    pub health: DeploymentHealth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployment_error: Option<DeploymentError>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ServiceNode {
    pub node_did: DID, //device id of node,
    pub node_net_id: Option<String>,
    pub state: ServiceInstanceState,
    pub weight: u32,
    pub service_port: HashMap<String, u16>,
}

//有调度器定期更新的ServiceInfo, 是selector的输入信息
#[derive(Serialize, Deserialize)]
pub struct ServiceInfo {
    //TODO:后续要提供类似nginx的cluster的支持
    pub selector_type: String, //random ONLY
    //node_name -> ServiceNodeInfo
    pub node_list: HashMap<String, ServiceNode>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ServiceEndpointConfig {
    pub protocol: ServiceProtocol,
    pub inner_port: u16,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServiceExposeRouteConfig {
    Web {
        #[serde(default)]
        sub_hostname: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expose_uri: Option<String>,
    },
    Port {
        expose_port: u16,
    },
}

impl Default for ServiceExposeRouteConfig {
    fn default() -> Self {
        Self::Web {
            sub_hostname: Vec::new(),
            expose_uri: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ServiceExposeSetting {
    pub route: ServiceExposeRouteConfig,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub allow_guest: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ServiceSetting {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expose: Option<ServiceExposeSetting>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ServiceSettings {
    #[serde(default)]
    pub services: HashMap<String, ServiceSetting>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ServiceExposeConfig {
    pub route: ServiceExposeRouteConfig,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub allow_guest: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bind_address: Option<String>, //为None绑定到127.0.0.1，只能通过rtcp转发访问
}

impl Default for ServiceExposeConfig {
    fn default() -> Self {
        Self {
            route: ServiceExposeRouteConfig::default(),
            scope: String::new(),
            allow_guest: false,
            bind_address: None,
        }
    }
}

impl ServiceExposeConfig {
    pub fn web(sub_hostname: Vec<String>, scope: String, allow_guest: bool) -> Self {
        Self {
            route: ServiceExposeRouteConfig::Web {
                sub_hostname,
                expose_uri: None,
            },
            scope,
            allow_guest,
            bind_address: None,
        }
    }

    pub fn port(expose_port: u16, scope: String, allow_guest: bool) -> Self {
        Self {
            route: ServiceExposeRouteConfig::Port { expose_port },
            scope,
            allow_guest,
            bind_address: None,
        }
    }

    pub fn expose_port(&self) -> Option<u16> {
        match &self.route {
            ServiceExposeRouteConfig::Port { expose_port } => Some(*expose_port),
            ServiceExposeRouteConfig::Web { .. } => None,
        }
    }

    pub fn sub_hostname(&self) -> &[String] {
        match &self.route {
            ServiceExposeRouteConfig::Web { sub_hostname, .. } => sub_hostname,
            ServiceExposeRouteConfig::Port { .. } => &[],
        }
    }

    pub fn set_sub_hostname(&mut self, value: Vec<String>) -> bool {
        match &mut self.route {
            ServiceExposeRouteConfig::Web { sub_hostname, .. } => {
                *sub_hostname = value;
                true
            }
            ServiceExposeRouteConfig::Port { .. } => false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MountPointConfig {
    pub target_path: String,
    pub access: String, //read_only, read_write, read_write_append
}

pub struct MountCheck {
    pub subject: String,
    pub check: &'static str,
    pub result: std::result::Result<(), String>,
}

fn plain_segments(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

pub fn check_mount_container_path(path: &str) -> std::result::Result<(), String> {
    let body = path.strip_suffix('/').unwrap_or(path);
    if body.strip_prefix('/').is_some_and(plain_segments) {
        Ok(())
    } else {
        Err(format!(
            "container mount path `{path}` must be an absolute Linux path without `.`, `..`, `\\` or `:`"
        ))
    }
}

pub fn zone_mount_data_path(
    target: &str,
    data_root: &Path,
) -> std::result::Result<PathBuf, String> {
    let host_path = match crate::parse_object_url(target) {
        Ok(crate::ObjectUrl::CyfsPath { zone: None, path }) => {
            crate::dfs_to_data_path(data_root, &path)
        }
        _ => None,
    };
    let host_path = host_path
        .filter(|host_path| {
            host_path.strip_prefix(data_root).is_ok_and(|relative| {
                !relative.as_os_str().is_empty()
                    && !relative.to_string_lossy().contains([':', '\0'])
            })
        })
        .ok_or_else(|| {
            format!(
                "mount target `{target}` must be a folder of this Zone written as `cyfs:///<path>`, without `:` in its names"
            )
        })?;
    check_app_rdb_mount(data_root, &host_path)?;
    Ok(host_path)
}

pub fn script_worker_options(params: &str) -> std::result::Result<Vec<String>, String> {
    let invalid = || "script Worker container_param only supports resource limits".to_owned();
    let mut words = params.split_ascii_whitespace();
    let mut options = Vec::new();
    while let Some(word) = words.next() {
        let (key, value) = match word.split_once('=') {
            Some(pair) => pair,
            None => (word, words.next().ok_or_else(invalid)?),
        };
        if !matches!(key, "--cpus" | "--cpu-shares" | "--memory" | "--memory-swap" | "--pids-limit" | "--shm-size")
            || value.is_empty()
            || !value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
        {
            return Err(invalid());
        }
        options.push(format!("{key}={value}"));
    }
    Ok(options)
}

pub fn check_app_rdb_mount(data_root: &Path, path: &Path) -> std::result::Result<(), String> {
    let denied = || "mount target overlaps managed application databases".to_string();
    if data_root.starts_with(path) {
        return Err(denied());
    }
    let Ok(relative) = path.strip_prefix(data_root) else {
        return Ok(());
    };
    let mut parts = relative.iter();
    let first = parts
        .next()
        .ok_or_else(denied)?
        .to_string_lossy()
        .to_ascii_lowercase();
    if first == "cache" {
        if parts.next().is_none_or(|s| s.to_string_lossy().eq_ignore_ascii_case("@rdb")) {
            return Err(denied());
        }
    } else if !data_root.as_os_str().is_empty()
        && !matches!(first.as_str(), "home" | "srv" | "var" | ".fsdb")
        && data_root.join("home").join(first).try_exists().map_err(|_| denied())?
    {
        return Err(denied());
    }
    Ok(())
}

pub fn check_local_cache_mount_target(target: &str) -> std::result::Result<(), String> {
    let relative = target.trim_matches('/');
    if relative.is_empty() || plain_segments(relative) {
        Ok(())
    } else {
        Err(format!(
            "local cache mount target `{target}` must be a relative path without `.`, `..`, `\\` or `:`"
        ))
    }
}

pub fn check_mount_access(access: &str) -> std::result::Result<(), String> {
    if matches!(
        access,
        "" | "read_only" | "ro" | "read_write" | "read_write_append" | "rw"
    ) {
        Ok(())
    } else {
        Err(format!("invalid mount access `{access}`"))
    }
}

//ServiceConfigTips + Installer UI = ServiceSpecConfig
// 调度器和AppLoader不关心ServiceConfigTips，只关心ServiceSpecConfig
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ServiceSpecConfig {
    #[serde(default)]
    pub service_config: HashMap<String, ServiceEndpointConfig>,
    #[serde(default)]
    pub expose_config: HashMap<String, ServiceExposeConfig>,

    #[serde(default)]
    pub data_mount_point: HashMap<String, MountPointConfig>,
    #[serde(default)]
    pub local_cache_mount_point: HashMap<String, MountPointConfig>,
    #[serde(default)]
    pub external_mount_point: HashMap<String, MountPointConfig>,
    #[serde(default)]
    pub instance_volume: InstanceVolumeConfig,

    #[serde(default, deserialize_with = "crate::rdb_mgr::deserialize_stored_rdb_instances")]
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub rdb_instances: HashMap<String, RdbInstanceConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdb_upgrade: Option<crate::AppUpgradePlan>,
    /// Declared object buckets; nfs-server creates them lazily from this spec.
    #[serde(default)]
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub buckets: HashMap<String, bucket_store::BucketDecl>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_quota_mib: Option<u64>,
    #[serde(default)]
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub bash_envs: HashMap<String, String>,

    #[serde(default = "default_res_pool_id")]
    pub res_pool_id: String,

    #[serde(default)]
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub runtime_caps: HashMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container_param: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_param: Option<String>,
}

fn default_res_pool_id() -> String {
    "default".to_string()
}

impl Default for ServiceSpecConfig {
    fn default() -> Self {
        Self {
            data_mount_point: HashMap::new(),
            local_cache_mount_point: HashMap::new(),
            external_mount_point: HashMap::new(),
            service_config: HashMap::new(),
            expose_config: HashMap::new(),
            container_param: None,
            start_param: None,
            res_pool_id: default_res_pool_id(),
            rdb_instances: HashMap::new(),
            rdb_upgrade: None,
            buckets: HashMap::new(),
            storage_quota_mib: None,
            instance_volume: InstanceVolumeConfig::default(),
            bash_envs: HashMap::new(),
            runtime_caps: HashMap::new(),
        }
    }
}

impl ServiceSpecConfig {
    pub fn mount_checks(&self) -> Vec<MountCheck> {
        let mut checks = Vec::new();
        for (in_zone, mounts) in [
            (true, &self.data_mount_point),
            (false, &self.local_cache_mount_point),
            (true, &self.external_mount_point),
        ] {
            let mut mounts = mounts.iter().collect::<Vec<_>>();
            mounts.sort_by_key(|(container_path, _)| container_path.as_str());
            for (container_path, mount) in mounts {
                checks.push(MountCheck {
                    subject: container_path.clone(),
                    check: "mount_container_path",
                    result: check_mount_container_path(container_path),
                });
                checks.push(MountCheck {
                    subject: mount.target_path.clone(),
                    check: "mount_target_path",
                    result: if in_zone {
                        zone_mount_data_path(&mount.target_path, Path::new("")).map(|_| ())
                    } else {
                        check_local_cache_mount_target(&mount.target_path)
                    },
                });
                checks.push(MountCheck {
                    subject: container_path.clone(),
                    check: "mount_access",
                    result: check_mount_access(&mount.access),
                });
            }
        }
        checks
    }

    pub fn to_service_ports_config(&self) -> HashMap<String, u16> {
        let mut service_ports_config = HashMap::new();
        for (service_name, service_config) in &self.service_config {
            service_ports_config.insert(service_name.clone(), service_config.inner_port);
        }
        service_ports_config
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AppServiceSpec {
    pub app_instance_id: AppInstanceId,
    pub app_did: DID,
    pub deployment: DeploymentIdentity,
    pub app_doc: AppDoc,
    /// scheduler-only projection from `system/app_registry`.
    pub app_name: String,
    /// scheduler-only projection from `system/app_registry`.
    pub app_host_name: String,
    /// scheduler-only projection from `system/app_registry`.
    pub app_index: u16,
    pub owner_user_id: String,
    pub permission: Vec<PermissionItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_components: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<DeploymentPackage>,

    //与调度器相关的关键参数
    pub enable: bool,
    pub expected_instance_count: u32, //期望的instance数量
    pub state: ServiceState,

    //App的active统计数据，应该使用另一个数据保存
    // pub install_time: u64,//安装时间
    // pub last_start_time: u64,//最后一次启动时间
    pub spec_config: ServiceSpecConfig,
    /// Run settings of a `model` App (written by local-models; `local_models.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<crate::ModelSpecSection>,
}

impl AppServiceSpec {
    pub fn is_installed(&self) -> bool {
        self.state != ServiceState::Deleted
    }

    pub fn is_runtime_enabled(&self) -> bool {
        self.enable
            && self.expected_instance_count > 0
            && !matches!(
                self.state,
                ServiceState::Stopped | ServiceState::Stopping | ServiceState::Deleted
            )
    }

    pub fn app_id(&self) -> &AppId {
        self.app_instance_id.app_id()
    }

    pub fn app_instance_id(&self) -> &AppInstanceId {
        &self.app_instance_id
    }

    pub fn to_node_execution_spec(&self) -> Result<NodeExecutionSpec> {
        if self.app_instance_id != self.deployment.app_instance_id
            || self.owner_user_id != self.app_instance_id.owner_user_id()
            || AppId::from_app_did(&self.app_did).as_ref() != Ok(self.app_id())
        {
            return Err(RPCErrors::ReasonError(
                "AppServiceSpec contains inconsistent identity fields".to_string(),
            ));
        }
        let mut packages = BTreeMap::new();
        for package in &self.packages {
            let parsed = PackageId::parse(&package.pkg_id).map_err(|error| {
                RPCErrors::ReasonError(format!(
                    "deployment package `{}` has invalid PackageId: {error}",
                    package.sub_pkg_name
                ))
            })?;
            if parsed.objid.as_deref() != Some(package.package_meta_object_id.to_string().as_str())
            {
                return Err(RPCErrors::ReasonError(format!(
                    "deployment package `{}` does not pin its Package Meta ObjectId",
                    package.sub_pkg_name
                )));
            }
            let previous = packages.insert(
                package.sub_pkg_name.clone(),
                SubPkgDesc {
                    pkg_id: package.pkg_id.clone(),
                    pkg_objid: Some(package.package_meta_object_id.clone()),
                    docker_image_name: package.docker_image_name.clone(),
                    docker_image_digest: package.docker_image_digest.clone(),
                    source_url: None,
                    selector: None,
                    required: Some(true),
                },
            );
            if previous.is_some() {
                return Err(RPCErrors::ReasonError(format!(
                    "duplicate deployment package `{}`",
                    package.sub_pkg_name
                )));
            }
        }
        Ok(NodeExecutionSpec {
            schema_version: if self.spec_config.rdb_upgrade.is_some() { 2 } else { NODE_EXECUTION_SPEC_SCHEMA_VERSION },
            app_instance_id: self.app_instance_id.clone(),
            app_did: self.app_did.clone(),
            app_doc_object_id: self.deployment.app_doc_object_id.clone(),
            spec_generation: self.deployment.spec_generation,
            app_type: self.app_doc.get_app_type(),
            packages,
            permission: self.permission.clone(),
            service_spec_config: self.spec_config.clone(),
            app_name: self.app_name.clone(),
            app_host_name: self.app_host_name.clone(),
            app_index: self.app_index,
        })
    }
}

/// How a node runs an app instance. An Agent's Agent Service runs natively
/// when its owner (the zone owner) chose the node's host-native runtime as
/// its default ([`crate::native_agent_node`]); everything else runs as the
/// scheduler and the node's container support decide.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppRunMode {
    #[default]
    Container,
    Native,
}

impl AppRunMode {
    pub fn is_container(&self) -> bool {
        *self == AppRunMode::Container
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AppServiceInstanceConfig {
    pub target_state: ServiceInstanceState,
    pub node_id: String,
    pub node_execution_spec: NodeExecutionSpec,
    //service_name -> service instance port ,use instance port can access the service
    pub service_ports_config: HashMap<String, u16>,
    pub deployment: DeploymentIdentity,
    #[serde(default, skip_serializing_if = "AppRunMode::is_container")]
    pub run_mode: AppRunMode,
    /// Set by the scheduler when the App is uninstalled: what node_daemon removes once the instance is stopped (M4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removal: Option<crate::AppRemovalRequest>,
    /// Pool reservations of a `model` App instance, written by the scheduler (`local_models.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<crate::ModelInstanceAlloc>,
}
impl AppServiceInstanceConfig {
    pub fn new(node_id: &str, app_config: &AppServiceSpec) -> Result<AppServiceInstanceConfig> {
        let node_execution_spec = app_config.to_node_execution_spec()?;
        node_execution_spec
            .validate_against(&app_config.deployment)
            .map_err(RPCErrors::ReasonError)?;
        Ok(AppServiceInstanceConfig {
            target_state: ServiceInstanceState::Started,
            node_id: node_id.to_string(),
            node_execution_spec,
            service_ports_config: HashMap::new(),
            deployment: app_config.deployment.clone(),
            run_mode: AppRunMode::Container,
            removal: None,
            model: None,
        })
    }

    pub fn to_string(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct KernelServiceSpec {
    pub service_doc: AppDoc,
    pub enable: bool,
    pub app_index: u16,
    //系统服务使用系统的内置的RBAC权限配置，不做个性化配置
    //pub permission: Vec<PermissionItem>,
    pub expected_instance_count: u32,
    pub state: ServiceState,
    pub spec_config: ServiceSpecConfig,
}

impl KernelServiceSpec {
    pub const OPTIONAL_SERVICES: &'static [&'static str] = &[
        crate::AICC_SERVICE_UNIQUE_ID,
        crate::AIWORKSPACE_UNIQUE_ID,
        crate::HOMESTATION_UNIQUE_ID,
        crate::LOCAL_MODELS_UNIQUE_ID,
        crate::MSG_CENTER_SERVICE_UNIQUE_ID,
        crate::REPO_SERVICE_UNIQUE_ID,
    ];

    pub fn is_optional_system_service(service_id: &str) -> bool {
        Self::OPTIONAL_SERVICES.contains(&service_id)
    }
}

#[derive(Serialize, Deserialize)]
pub struct KernelServiceInstanceConfig {
    pub target_state: ServiceInstanceState,
    pub node_id: String,
    pub service_sepc: KernelServiceSpec,
}

impl KernelServiceInstanceConfig {
    pub fn new(service_sepc: KernelServiceSpec, node_id: String) -> Self {
        Self {
            target_state: ServiceInstanceState::Started,
            node_id,
            service_sepc,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct LocalAppInstanceConfig {
    pub target_state: ServiceInstanceState,
    pub enable: bool,

    pub app_doc: AppDoc,
    pub user_id: String,

    pub install_config: ServiceSpecConfig,
}

//frame service是运行在容器中的Service，与app service的不同之处在于frame service允许被其它人依赖
//目前系统里还没有frame service
#[derive(Serialize, Deserialize)]
pub struct FrameServiceInstanceConfig {
    pub target_state: String,
    pub pkg_id: String,
}

impl FrameServiceInstanceConfig {
    pub fn new(_pkg_id: String) -> Result<Self> {
        Err(RPCErrors::ReasonError(
            "NotImplemented: FrameServiceInstanceConfig::new".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RdbBackend;

    #[test]
    fn worker_limits_cannot_grant_mounts_or_change_identity() {
        assert_eq!(
            script_worker_options("--memory 512m --cpus=1.5").unwrap(),
            ["--memory=512m", "--cpus=1.5"]
        );
        for options in [
            "-v /:/mnt", "--mount=type=bind", "--network host", "--privileged",
            "-e BUCKYOS_APP_TOKEN=x", "--cpus=1 --env-file=/etc/passwd", "--memory --privileged",
        ] {
            assert!(script_worker_options(options).is_err());
        }
    }

    #[test]
    fn zone_mounts_exclude_managed_databases_and_parents() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let data = root.join("data");
        for sub in ["home/alice", "home/bob", "home/charlie", "cache/@rdb", "photos/summer"] {
            std::fs::create_dir_all(data.join(sub)).unwrap();
        }
        for target in [
            "cyfs:///cache",
            "cyfs:///cache/%40rdb/bob/app",
            "cyfs:///alice",
            "cyfs:///alice/notes",
            "cyfs:///bob",
            "cyfs:///bob/notes.bob.bns.did/subdir",
            "cyfs:///charlie/notes.example.org",
        ] {
            assert!(zone_mount_data_path(target, &data).is_err(), "{target}");
        }
        for target in ["cyfs:///home/alice", "cyfs:///srv/library", "cyfs:///cache/alice/app", "cyfs:///photos/summer"] {
            assert!(zone_mount_data_path(target, &data).is_ok(), "{target}");
        }
        assert!(check_app_rdb_mount(&data, &root).is_err());
        assert!(check_app_rdb_mount(&data, &data).is_err());
        assert!(check_app_rdb_mount(&data, &root.join("external")).is_ok());
        assert!(zone_mount_data_path("cyfs:///cache/@rdb", Path::new("")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mount_paths_are_linux_inside_and_zone_folders_outside() {
        for path in ["/photos", "/srv/", "/mnt/media/照片", "/opt/app data/in"] {
            assert!(check_mount_container_path(path).is_ok(), "{path}");
        }
        for path in [
            "", "/", "//", "photos", "./photos", "/photos/../etc", "/photos/./x", "/a//b",
            "C:\\photos", "C:/photos", "\\\\nas\\share", "/photos\\x", "/a:b",
        ] {
            assert!(check_mount_container_path(path).is_err(), "{path}");
        }

        let data_root = Path::new("/opt/buckyos/data");
        for (target, host_path) in [
            ("cyfs:///home/alice/photos", "/opt/buckyos/data/home/alice/photos"),
            ("cyfs://_/home/alice/photos/", "/opt/buckyos/data/home/alice/photos"),
            ("cyfs:///home/alice/%E7%85%A7%E7%89%87", "/opt/buckyos/data/home/alice/照片"),
            ("cyfs:///home/alice/照片 2026", "/opt/buckyos/data/home/alice/照片 2026"),
        ] {
            assert_eq!(
                zone_mount_data_path(target, data_root).as_deref(),
                Ok(Path::new(host_path)),
                "{target}"
            );
        }
        for target in [
            "", "cyfs:///", "data/home/alice/photos", "/home/alice/photos", "home/alice/photos",
            "cyfs:///home/alice/../bob", "cyfs:///home/alice/%2E%2E/bob", "cyfs:///home/a%2Fb",
            "cyfs:///home/a%5Cb", "cyfs:///home/a:b", "cyfs://bob.example.com/home/bob",
            "file:///home/alice/photos", "smb://nas/photos", "C:\\photos",
        ] {
            assert!(zone_mount_data_path(target, data_root).is_err(), "{target}");
        }

        for target in ["", "thumbs", "/var/cache/app/", "a/b"] {
            assert!(check_local_cache_mount_target(target).is_ok(), "{target}");
        }
        for target in ["../other", "a/../b", "a//b", "C:\\cache", "a:b"] {
            assert!(check_local_cache_mount_target(target).is_err(), "{target}");
        }

        let mut spec = ServiceSpecConfig::default();
        spec.external_mount_point.insert(
            "/photos".to_string(),
            MountPointConfig {
                target_path: "local/photos".to_string(),
                access: "read_only".to_string(),
            },
        );
        spec.data_mount_point.insert(
            "photos".to_string(),
            MountPointConfig {
                target_path: "cyfs:///home/alice/photos".to_string(),
                access: "everything".to_string(),
            },
        );
        let failed = spec
            .mount_checks()
            .into_iter()
            .filter(|check| check.result.is_err())
            .map(|check| (check.subject, check.check))
            .collect::<Vec<_>>();
        assert_eq!(
            failed,
            vec![
                ("photos".to_string(), "mount_container_path"),
                ("photos".to_string(), "mount_access"),
                ("local/photos".to_string(), "mount_target_path"),
            ]
        );
    }

    #[test]
    fn service_runtime_and_exposure_are_independent() {
        let setting = ServiceSetting {
            enabled: true,
            expose: None,
        };
        let mut spec = ServiceSpecConfig::default();
        spec.service_config.insert(
            "smb".to_string(),
            ServiceEndpointConfig {
                protocol: ServiceProtocol::Tcp,
                inner_port: 445,
            },
        );

        assert!(setting.expose.is_none());
        assert!(spec.service_config.contains_key("smb"));
        assert!(!spec.expose_config.contains_key("smb"));
        assert_eq!(spec.to_service_ports_config().get("smb"), Some(&445));
    }

    #[test]
    fn expose_route_serialization_distinguishes_web_and_port() {
        let web = serde_json::to_value(ServiceExposeRouteConfig::Web {
            sub_hostname: vec!["files".to_string()],
            expose_uri: Some("/kapi/files".to_string()),
        })
        .unwrap();
        let port =
            serde_json::to_value(ServiceExposeRouteConfig::Port { expose_port: 445 }).unwrap();

        assert_eq!(web["type"], "web");
        assert_eq!(web["sub_hostname"][0], "files");
        assert_eq!(
            port,
            serde_json::json!({"type": "port", "expose_port": 445})
        );
    }

    #[test]
    fn service_spec_preserves_full_rdb_config() {
        let rdb = RdbInstanceConfig {
            backend: RdbBackend::Postgres,
            version: 3,
            schema: HashMap::from([(
                RdbBackend::Postgres,
                "create table demo(id int)".to_string(),
            )]),
            connection: "postgres://scheduler-assigned".to_string(),
            partitions: vec![crate::RdbPartition::UserData],
        };
        let mut spec = ServiceSpecConfig::default();
        spec.rdb_instances.insert("main".to_string(), rdb.clone());

        let value = serde_json::to_value(&spec).unwrap();
        let decoded: ServiceSpecConfig = serde_json::from_value(value).unwrap();
        assert_eq!(decoded.rdb_instances.get("main"), Some(&rdb));
    }
}
