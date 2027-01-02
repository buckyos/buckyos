use crate::native_app::{
    exec_error, port_free, NativeProcess, NativeReadiness, ERR_ENTRY, ERR_INTERPRETER,
    ERR_NOT_ADMITTED, ERR_PORT_CONFIG, ERR_PORT_CONFLICT, ERR_SPAWN, NATIVE_APP_STATE_DIR,
};
use crate::paios_images::{self, PaiosDocker, PaiosImageKind, ResolvedImage};
use crate::run_item::{ControlRuntItemErrors, Result};
use crate::service_pkg::new_system_package_env;
use crate::wslc;
use buckyos_api::{
    check_app_runtime_session, generate_service_login_assertion, get_buckyos_api_runtime,
    get_local_app_runtime_key, hide_child_console_async, AdmissionOrigin, AgentSlot, AppAdmission,
    AppDoc, AppRunMode, AppServiceInstanceConfig, AppServiceSpec, AppType, DeploymentError,
    DeploymentHealth, ProductProfile, SystemConfigClient, SystemConfigError, AGENT_SLOT_KEY,
    DeploymentIdentity, LocalAppInstanceConfig, ServiceInstanceState, ServiceSpecConfig,
    SubPkgDesc, BUCKYOS_APP_DID_ENV, BUCKYOS_APP_ID_ENV, BUCKYOS_APP_INSTANCE_ID_ENV,
    BUCKYOS_APP_TOKEN_ENV, BUCKYOS_DATA_DIR_ENV, BUCKYOS_KEVENT_DAEMON_ADDR_ENV,
    BUCKYOS_OWNER_USER_ID_ENV, KEVENT_SERVICE_NATIVE_PORT, APP_PERMISSION_USER_HOME,
    check_local_cache_mount_target, check_mount_container_path, zone_mount_data_path,
};
use buckyos_kit::{buckyos_get_unix_timestamp, get_buckyos_root_dir, get_buckyos_system_etc_dir};
use log::{debug, info, warn};
use ndn_lib::{load_named_object_from_obj_str, NamedObject, ObjId};
use package_lib::{MediaInfo, PackageEnv, PackageId, PackageMeta, PkgError};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use shlex::Shlex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::process::Command;

const DEFAULT_OPENDAN_SERVICE_PORT: u16 = 4060;
const OPENDAN_SERVICE_PORT_FALLBACK_KEYS: [&str; 4] = ["www", "http", "https", "main"];
const AGENT_RUNTIME_HOST_GATEWAY: &str = "host.docker.internal";
/// Read-only source mount inside the container. The image entrypoint
/// file-syncs this into the instance volume's working copy, replacing the
/// old overlayfs / fuse-overlayfs bootstrap.
const WORKER_CONTAINER_PKG_SOURCE_ROOT: &str = "/mnt/buckyos/pkg";
/// Base mount point of the per-instance private Docker volume. Contains the
/// working copy, dep caches (deno/uv/npm/pip) and sync metadata.
const WORKER_CONTAINER_INSTANCE_VOLUME_ROOT: &str = "/opt/buckyos/instance";
/// App-visible package root. The worker image rewires this path to the
/// instance-volume working copy so apps keep seeing the historical
/// `/opt/buckyos/bin/$APP_ID` contract while all writes land in the private
/// instance volume.
const WORKER_CONTAINER_BIN_ROOT: &str = "/opt/buckyos/bin";
const WORKER_CONTAINER_LOG_ROOT: &str = "/opt/buckyos/logs";
const WORKER_CONTAINER_STORAGE_ROOT: &str = "/opt/buckyos/storage";
/// ExtTool Volume mount point inside the container (§6.1, §9 of
/// paios容器需求.md). The Worker image bakes a default layout here; a shared
/// named volume overlays it so multiple containers see the same tool set.
const WORKER_CONTAINER_EXTTOOL_ROOT: &str = "/opt/buckyos/tools";
/// Host BuckyOS Tool distribution (`$BUCKYOS_ROOT/libexec/buckyos-tool`).
/// Agent containers get its scripts and manifests read-only and run them with
/// the image's own Deno, so `runtime/` (a host binary) is never mounted.
const BUCKYOS_TOOL_RELATIVE_DIR: &str = "libexec/buckyos-tool";
const WORKER_CONTAINER_BUCKYOS_TOOL_ROOT: &str = "/opt/buckyos/libexec/buckyos-tool";
const BUCKYOS_TOOL_MOUNT_ENTRIES: [&str; 5] = ["cli", "dist", "src", "package.json", "distribution.json"];
/// Read-only view of the agent's installed `pkg_list.agent_skills` sub package.
const WORKER_CONTAINER_AGENT_SKILLS_ROOT: &str = "/mnt/buckyos/agent_skills";
const NODE_GATEWAY_PORT: u16 = 3180;
/// The name a native Agent Service's port is recorded under.
const AGENT_SERVICE_NAME: &str = "agent";
/// Tells OpenDAN its Agent Service runs natively on the node (there is no
/// Agent container to offer as a session-runtime).
const OPENDAN_SERVICE_MODE_ENV: &str = "OPENDAN_SERVICE_MODE";
/// The service whose port a script app gets as `BUCKYOS_SERVICE_PORT` (the
/// contract Agents already use): `www`, or the app's only service.
pub(crate) fn primary_service_port<'a>(ports: impl IntoIterator<Item = (&'a str, u16)>) -> Option<u16> {
    let ports: Vec<(&str, u16)> = ports.into_iter().collect();
    ports
        .iter()
        .find(|(name, _)| *name == "www")
        .or_else(|| (ports.len() == 1).then(|| &ports[0]))
        .map(|(_, port)| *port)
}

/// The node's private Deno (`$BUCKYOS_ROOT/<this>/deno[.exe]`) that runs
/// natively run script apps.
const NATIVE_DENO_RELATIVE_DIR: [&str; 3] = ["libexec", "buckyos-tool", "runtime"];
const IMAGE_REPO_DIGEST_CACHE_TTL: Duration = Duration::from_secs(300);
const IMAGE_REPO_DIGEST_CACHE_LIMIT: usize = 256;
static IMAGE_REPO_DIGESTS: OnceLock<std::sync::Mutex<HashMap<String, (Instant, Vec<String>)>>> =
    OnceLock::new();

pub(crate) struct DockerExecOutcome {
    pub(crate) ok: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

pub(crate) type DockerCommandRunner = std::sync::Arc<
    dyn Fn(
            Vec<String>,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = DockerExecOutcome> + Send>>
        + Send
        + Sync,
>;

pub(crate) const DOCKER_LABEL_APP_ID: &str = "buckyos.app_id";
pub(crate) const DOCKER_LABEL_APP_DID: &str = "buckyos.app_did";
pub(crate) const DOCKER_LABEL_APP_INSTANCE_ID: &str = "buckyos.app_instance_id";
pub(crate) const DOCKER_LABEL_OWNER_USER_ID: &str = "buckyos.owner_user_id";
pub(crate) const DOCKER_LABEL_RUNTIME_KEY: &str = "buckyos.runtime_key";
pub(crate) const DOCKER_LABEL_PKG_ID: &str = "buckyos.pkg_id";
pub(crate) const DOCKER_LABEL_PKG_OBJID: &str = "buckyos.pkg_objid";
pub(crate) const DOCKER_LABEL_IMAGE_DIGEST: &str = "buckyos.image_digest";
/// ExtTool volume a worker container mounts ("" when it runs without one).
pub(crate) const DOCKER_LABEL_EXTTOOL_VOLUME: &str = "buckyos.exttool_volume";
pub(crate) const DOCKER_LABEL_APP_DOC_OBJECT_ID: &str = "buckyos.app_doc_object_id";
pub(crate) const DOCKER_LABEL_SPEC_GENERATION: &str = "buckyos.spec_generation";

/// What a natively run script app runs by.
#[derive(Clone, Debug)]
enum NativeScript {
    /// The product manifest of a preinstalled one.
    Preinstalled(buckyos_api::PreinstalledScriptApp),
    /// The package of a user's own one.
    Own,
}

#[derive(Clone)]
enum LoaderConfig {
    Service(AppServiceInstanceConfig),
    Local(LocalAppInstanceConfig),
}

pub(crate) fn process_node_session_id() -> &'static str {
    static SESSION_ID: OnceLock<String> = OnceLock::new();
    SESSION_ID
        .get_or_init(|| {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            format!("node-session-{}-{nanos}", std::process::id())
        })
        .as_str()
}

pub(crate) fn validate_app_launch_config(
    config: &AppServiceInstanceConfig,
    current_spec: &AppServiceSpec,
    node_name: &str,
) -> Result<()> {
    let current_execution = current_spec.to_node_execution_spec().map_err(|error| {
        ControlRuntItemErrors::ExecuteError(
            "authorize_start".to_string(),
            format!("current app execution spec is invalid: {error}"),
        )
    })?;
    if config.node_id != node_name
        || config.target_state != ServiceInstanceState::Started
        || config.deployment != current_spec.deployment
        || config.node_execution_spec != current_execution
    {
        return Err(ControlRuntItemErrors::ExecuteError(
            "authorize_start".to_string(),
            "app launch configuration is stale or does not authorize this node".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_app_rdb_config(
    config: &AppServiceInstanceConfig,
    current_spec: &AppServiceSpec,
    node_name: &str,
) -> Result<()> {
    if current_spec.spec_config.rdb_upgrade.as_ref().is_some_and(|plan| {
        plan.previous_deployment.as_ref() == Some(&config.deployment)
            && current_spec.deployment != config.deployment
            && current_spec.app_instance_id == config.node_execution_spec.app_instance_id
            && config.node_id == node_name
            && config.target_state == ServiceInstanceState::Started
            && current_spec.is_runtime_enabled()
    }) {
        let state = buckyos_api::read_app_upgrade_status(
            &get_buckyos_root_dir(), &current_spec.app_instance_id,
        );
        if matches!(state, Ok(None)) || state.is_ok_and(|value| value.is_some_and(|status| {
            status.phase != "preparing" && status.active_deployment.as_ref() == Some(&config.deployment)
        })) {
            return Ok(());
        }
    }
    validate_app_launch_config(config, current_spec, node_name)
}

fn new_instance_epoch() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("instance-{}-{nanos}", std::process::id())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RuntimeType {
    Docker,
    HostScript,
    Agent,
    /// An Agent whose Agent Service runs as a process of this node (the
    /// zone owner's Agent on its host-native runtime, `AppRunMode::Native`):
    /// the node's own `bin/opendan/opendan`, no worker image.
    NativeAgent,
    /// A script app run by the node's own Deno (`AppRunMode::Native`,
    /// BuckyOS Desktop Lite): one of the product's preinstalled ones or a
    /// user's own.
    NativeScript,
    /// A `model` App: an inference engine process of this node
    /// (`model_runtime`).
    Model,
    Vm,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlatformOs {
    Linux,
    Macos,
    Windows,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlatformArch {
    Amd64,
    Aarch64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PlatformTarget {
    pub os: PlatformOs,
    pub arch: PlatformArch,
}

impl PlatformTarget {
    #[cfg(test)]
    pub(crate) const fn new(os: PlatformOs, arch: PlatformArch) -> Self {
        Self { os, arch }
    }

    pub(crate) fn current() -> Self {
        let os = match std::env::consts::OS {
            "windows" => PlatformOs::Windows,
            "macos" => PlatformOs::Macos,
            _ => PlatformOs::Linux,
        };
        let arch = match std::env::consts::ARCH {
            "aarch64" | "arm64" => PlatformArch::Aarch64,
            _ => PlatformArch::Amd64,
        };
        Self { os, arch }
    }

}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg(test)]
pub(crate) enum ControlOperation {
    Deploy,
    Start,
    Stop,
    Status,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg(test)]
pub(crate) struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

#[cfg(test)]
impl CommandSpec {
    fn new(program: impl Into<String>, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg(test)]
pub(crate) struct ControlCommandPreview {
    pub runtime: RuntimeType,
    pub commands: Vec<CommandSpec>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct DockerRuntimeIdentity {
    pub image_id: Option<String>,
    pub repo_digests: Vec<String>,
    pub labels: HashMap<String, String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DockerContainerRuntime {
    container_id: Option<String>,
    running: bool,
    health: DeploymentHealth,
    identity: DockerRuntimeIdentity,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AppDeploymentObservation {
    pub state: ServiceInstanceState,
    pub health: DeploymentHealth,
    pub container_id: Option<String>,
    pub identity: Option<DockerRuntimeIdentity>,
    /// Why the instance does not run (a native start failure or crash).
    pub deployment_error: Option<DeploymentError>,
}

impl AppDeploymentObservation {
    pub(crate) fn without_container(state: ServiceInstanceState) -> Self {
        Self {
            state,
            health: DeploymentHealth::Unknown,
            container_id: None,
            identity: None,
            deployment_error: None,
        }
    }

    pub(crate) fn native(
        state: ServiceInstanceState,
        health: DeploymentHealth,
        deployment_error: Option<DeploymentError>,
    ) -> Self {
        Self {
            state,
            health,
            container_id: None,
            identity: None,
            deployment_error,
        }
    }
}

const OCI_INDEX_MAX_DEPTH: usize = 4;
const DOCKER_LAYOUT_JSON_MAX_SIZE: u64 = 4 * 1024 * 1024;

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct DockerImageLayout {
    pub(crate) config_digest: String,
    pub(crate) image_digests: Vec<String>,
    pub(crate) load_references: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct DockerArchiveManifestEntry {
    #[serde(rename = "Config")]
    config: String,
    #[serde(rename = "RepoTags", default)]
    repo_tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct OciImageIndex {
    manifests: Vec<OciDescriptor>,
}

#[derive(Debug, Deserialize)]
struct OciDescriptor {
    digest: String,
    #[serde(default)]
    platform: Option<OciPlatform>,
}

#[derive(Debug, Deserialize)]
struct OciPlatform {
    #[serde(default)]
    architecture: String,
    #[serde(default)]
    os: String,
}

#[derive(Debug, Deserialize)]
struct OciIndexEntry {
    #[serde(default)]
    manifests: Option<Vec<OciDescriptor>>,
    #[serde(default)]
    config: Option<OciDescriptor>,
}

struct OciImageSearch<'a> {
    root: &'a Path,
    config_digest: &'a str,
    architecture: &'static str,
    chain: Option<Vec<String>>,
    chain_is_native: bool,
    other_native_image: bool,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DockerInspectState {
    #[serde(rename = "Running", default)]
    pub(crate) running: bool,
    #[serde(rename = "Health", default)]
    pub(crate) health: Option<DockerInspectHealth>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DockerInspectHealth {
    #[serde(rename = "Status", default)]
    pub(crate) status: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DockerInspectConfig {
    #[serde(rename = "Labels", default)]
    pub(crate) labels: Option<HashMap<String, String>>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DockerContainerInspectDoc {
    #[serde(rename = "Id", default)]
    pub(crate) id: Option<String>,
    #[serde(rename = "State", default)]
    pub(crate) state: DockerInspectState,
    #[serde(rename = "Config", default)]
    pub(crate) config: DockerInspectConfig,
    #[serde(rename = "Image", default)]
    pub(crate) image: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PackageRole {
    DockerImage,
    HostApp,
    AgentPkg,
}

pub struct AppLoader {
    app_id: String,
    owner_user_id: String,
    config: LoaderConfig,
    platform: PlatformTarget,
    support_container_override: Option<bool>,
    worker_image_repo_override: Option<String>,
    paios_root_override: Option<PathBuf>,
    docker_command_runner: Option<DockerCommandRunner>,
    safe_mode: bool,
    /// Tests: the program a native Agent Service runs and where its process
    /// record is kept.
    native_program_override: Option<PathBuf>,
    native_state_root_override: Option<PathBuf>,
    /// Tests: the Deno that runs native script apps.
    native_deno_override: Option<PathBuf>,
    /// Tests: the product profile (else the installed one).
    product_override: Option<ProductProfile>,
    /// Tests: the model runtime (else the node's).
    model_env_override: Option<Arc<crate::model_runtime::ModelEnv>>,
}

impl AppLoader {
    pub fn new_for_service(app_instance_id: &str, config: AppServiceInstanceConfig) -> Self {
        let identity = config.node_execution_spec.app_instance_id.clone();
        debug_assert_eq!(app_instance_id, identity.to_string());
        let app_id = identity.app_id().to_string();
        let owner_user_id = config
            .node_execution_spec
            .app_instance_id
            .owner_user_id()
            .to_string();
        Self {
            app_id,
            owner_user_id,
            config: LoaderConfig::Service(config),
            platform: PlatformTarget::current(),
            support_container_override: None,
            worker_image_repo_override: None,
            paios_root_override: None,
            docker_command_runner: None,
            safe_mode: false,
            native_program_override: None,
            native_state_root_override: None,
            native_deno_override: None,
            product_override: None,
            model_env_override: None,
        }
    }

    pub fn new_for_local(app_id: &str, config: LocalAppInstanceConfig) -> Self {
        Self {
            app_id: app_id.to_string(),
            owner_user_id: config.user_id.clone(),
            config: LoaderConfig::Local(config),
            platform: PlatformTarget::current(),
            support_container_override: None,
            worker_image_repo_override: None,
            paios_root_override: None,
            docker_command_runner: None,
            safe_mode: false,
            native_program_override: None,
            native_state_root_override: None,
            native_deno_override: None,
            product_override: None,
            model_env_override: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_platform(mut self, platform: PlatformTarget) -> Self {
        self.platform = platform;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_container_support_override(mut self, support_container: bool) -> Self {
        self.support_container_override = Some(support_container);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_worker_image_repo_override(mut self, image_repo: impl Into<String>) -> Self {
        self.worker_image_repo_override = Some(image_repo.into());
        self
    }

    /// BuckyOS root whose `bin/paios-images/` and `etc/devenv.json` choose the
    /// paios images (tests).
    #[cfg(test)]
    pub(crate) fn with_paios_images_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.paios_root_override = Some(root.into());
        self
    }

    /// The program and process-record directory of a native Agent Service
    /// (tests).
    #[cfg(test)]
    pub(crate) fn with_native_agent(mut self, program: impl Into<PathBuf>, state_root: impl Into<PathBuf>) -> Self {
        self.native_program_override = Some(program.into());
        self.native_state_root_override = Some(state_root.into());
        self
    }

    /// The Deno and process-record directory of native script apps (tests).
    #[cfg(test)]
    pub(crate) fn with_native_script(mut self, deno: impl Into<PathBuf>, state_root: impl Into<PathBuf>) -> Self {
        self.native_deno_override = Some(deno.into());
        self.native_state_root_override = Some(state_root.into());
        self
    }

    #[cfg(test)]
    pub(crate) fn with_model_env(mut self, env: Arc<crate::model_runtime::ModelEnv>) -> Self {
        self.model_env_override = Some(env);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_product(mut self, product: ProductProfile) -> Self {
        self.product_override = Some(product);
        self
    }

    /// Start the app with an empty instance volume (§7.5 Safe Mode).
    /// The instance volume is isolated per safe-mode session so the real
    /// instance volume is preserved for later diagnosis.
    #[expect(
        dead_code,
        reason = "design/app_service/paios容器需求.md §5.8/§7.5: nothing enables Safe Mode yet"
    )]
    pub(crate) fn with_safe_mode(mut self, safe_mode: bool) -> Self {
        self.safe_mode = safe_mode;
        self
    }

    pub async fn deploy(&self) -> Result<()> {
        let runtime = self.resolve_runtime()?;
        info!(
            "app_loader deploy app={} user={} runtime={:?}",
            self.app_id, self.owner_user_id, runtime
        );

        match runtime {
            RuntimeType::Docker => {
                self.prepare_docker_image().await?;
            }
            RuntimeType::HostScript => {
                let pkg_id = self
                    .host_script_pkg_id()
                    .ok_or_else(|| self.pkg_not_found("script or host app package"))?;
                self.ensure_pkg_installed(pkg_id.as_str()).await?;
                self.prepare_worker_image().await?;
                self.prepare_exttool_volume().await?;
            }
            RuntimeType::NativeScript => {
                // The node's Deno runs the package as installed: no image.
                let pkg_id = self
                    .script_pkg_id()
                    .ok_or_else(|| self.pkg_not_found("script package"))?;
                self.ensure_pkg_installed(pkg_id.as_str()).await?;
            }
            RuntimeType::Agent | RuntimeType::NativeAgent => {
                let pkg_id = self
                    .agent_pkg_id()
                    .ok_or_else(|| self.pkg_not_found("agent package"))?;
                self.ensure_pkg_installed(pkg_id.as_str()).await?;
                if let Some(skills_pkg_id) = self.agent_skills_pkg_id() {
                    self.ensure_pkg_installed(skills_pkg_id.as_str()).await?;
                }
                if runtime == RuntimeType::Agent {
                    self.prepare_worker_image().await?;
                    self.prepare_exttool_volume().await?;
                }
            }
            RuntimeType::Model => {
                // Returns at once: the engine build and the weights are looked for in the background.
                let env = self.model_env();
                crate::model_runtime::ModelInstance::new(&env, self.model_config()?)
                    .deploy()
                    .await?;
            }
            RuntimeType::Vm => {
                return Err(ControlRuntItemErrors::NotSupport(
                    "vm runtime is reserved but not implemented".to_string(),
                ));
            }
        }

        Ok(())
    }

    pub async fn start(&self) -> Result<()> {
        if let Some(doc) = self.local_app_doc() {
            buckyos_api::check_app_sdk(doc.sdk_version.as_deref(), buckyos_api::MINIMUM_APP_SDK)
                .map_err(ControlRuntItemErrors::NotSupport)?;
        }
        let runtime = self.resolve_runtime()?;
        info!(
            "app_loader start app={} user={} runtime={:?}",
            self.app_id, self.owner_user_id, runtime
        );

        let result = match runtime {
            RuntimeType::Docker => self.start_docker().await,
            RuntimeType::HostScript => self.start_host_script().await,
            RuntimeType::Agent => self.start_agent().await,
            RuntimeType::NativeAgent => self.start_native_agent().await,
            RuntimeType::NativeScript => self.start_native_script().await,
            RuntimeType::Model => {
                let env = self.model_env();
                crate::model_runtime::ModelInstance::new(&env, self.model_config()?)
                    .start()
                    .await
            }
            RuntimeType::Vm => Err(ControlRuntItemErrors::NotSupport(
                "vm runtime is reserved but not implemented".to_string(),
            )),
        };
        if result.is_err() {
            if let LoaderConfig::Service(config) = &self.config {
                if config.node_execution_spec.service_spec_config.rdb_upgrade.is_none()
                    || crate::app_rdb::registered(config).await
                {
                    self.revoke_rdb().await;
                }
            }
        }
        result
    }

    pub async fn stop(&self) -> Result<()> {
        self.revoke_rdb().await;
        let runtime = self.resolve_runtime()?;
        info!(
            "app_loader stop app={} user={} runtime={:?}",
            self.app_id, self.owner_user_id, runtime
        );

        match runtime {
            RuntimeType::Docker => self.stop_docker().await,
            RuntimeType::HostScript => self.stop_host_script().await,
            RuntimeType::Agent => self.stop_agent().await,
            RuntimeType::NativeAgent | RuntimeType::NativeScript => {
                // Stopped on purpose: no failure to report any more.
                let process = self.native_process();
                process.stop().await?;
                process.clear_failure();
                Ok(())
            }
            RuntimeType::Model => {
                let env = self.model_env();
                crate::model_runtime::ModelInstance::new(&env, self.model_config()?)
                    .stop()
                    .await
            }
            RuntimeType::Vm => Err(ControlRuntItemErrors::NotSupport(
                "vm runtime is reserved but not implemented".to_string(),
            )),
        }
    }

    pub async fn status(&self) -> Result<ServiceInstanceState> {
        Ok(self.observe_deployment().await?.state)
    }

    pub(crate) async fn observe_deployment(&self) -> Result<AppDeploymentObservation> {
        let mut observation = self.observe_process().await?;
        if let LoaderConfig::Service(config) = &self.config {
            let upgrade = config.node_execution_spec.service_spec_config.rdb_upgrade.is_some();
            if observation.state != ServiceInstanceState::Started {
                if !upgrade || config.target_state != ServiceInstanceState::Started
                    || crate::app_rdb::registered(config).await
                {
                    self.revoke_rdb().await;
                }
            } else if config.target_state == ServiceInstanceState::Started
                && !self.install_config().rdb_instances.is_empty()
                && matches!(
                    self.resolve_runtime()?,
                    RuntimeType::HostScript | RuntimeType::NativeScript
                )
                && !crate::app_rdb::registered(config).await
            {
                observation.state = ServiceInstanceState::Stopped;
                observation.health = DeploymentHealth::Unknown;
            } else if upgrade {
                let status = buckyos_api::read_app_upgrade_status(
                    &get_buckyos_root_dir(), &config.node_execution_spec.app_instance_id,
                );
                match status {
                    Ok(Some(s)) if s.active_deployment.as_ref() == Some(&config.deployment)
                        && s.phase != "preparing" => {}
                    Ok(Some(s)) if s.phase == "preparing" && s.target_deployment == config.deployment => {
                        observation.health = DeploymentHealth::Unknown;
                        observation.deployment_error = None;
                    }
                    _ => {
                        observation.health = DeploymentHealth::Unhealthy;
                        observation.deployment_error = Some(DeploymentError {
                            code: "upgrade_inactive".into(),
                            message: "No verified RDB activation for this deployment".into(),
                            detail: None,
                        });
                    }
                }
            }
        }
        Ok(observation)
    }

    async fn observe_process(&self) -> Result<AppDeploymentObservation> {
        let runtime = match self.resolve_runtime() {
            Ok(runtime) => runtime,
            // Nothing of a runtime this node cannot run exists here: a stopped
            // instance needs nothing, a started one fails at deploy with the
            // same reason, which the report carries meanwhile. The process it
            // ran natively before (an Agent whose host runtime was closed)
            // does not run on beside that.
            Err(ControlRuntItemErrors::NotSupport(message)) => {
                let process = self.native_process();
                if let Some(record) = process.running() {
                    warn!(
                        "app {} no longer runs natively here ({message}): stopping pid {}",
                        self.app_id, record.pid
                    );
                    process.stop().await?;
                }
                return Ok(AppDeploymentObservation::native(
                    ServiceInstanceState::NotExist,
                    DeploymentHealth::Unhealthy,
                    Some(DeploymentError {
                        code: "not_supported".to_string(),
                        message,
                        detail: None,
                    }),
                ))
            }
            Err(error) => return Err(error),
        };
        debug!(
            "app_loader status app={} user={} runtime={:?}",
            self.app_id, self.owner_user_id, runtime
        );

        match runtime {
            RuntimeType::NativeAgent => {
                return self.observe_native(self.agent_pkg_id()).await;
            }
            RuntimeType::NativeScript => {
                return self.observe_native(self.script_pkg_id()).await;
            }
            RuntimeType::Model => {
                let env = self.model_env();
                return crate::model_runtime::ModelInstance::new(&env, self.model_config()?)
                    .observe()
                    .await;
            }
            RuntimeType::Docker | RuntimeType::HostScript | RuntimeType::Agent | RuntimeType::Vm => {}
        }
        let mut worker = None;
        let desc = match runtime {
            RuntimeType::Docker => self
                .docker_image_desc()
                .ok_or_else(|| self.pkg_not_found("docker image"))?,
            RuntimeType::HostScript | RuntimeType::Agent => {
                let (desc, pkg_id) = if runtime == RuntimeType::Agent {
                    (self.agent_desc(), self.agent_pkg_id())
                } else {
                    (self.host_script_desc(), self.host_script_pkg_id())
                };
                let (Some(desc), Some(pkg_id)) = (desc, pkg_id) else {
                    return Ok(AppDeploymentObservation::without_container(
                        ServiceInstanceState::NotExist,
                    ));
                };
                if self.try_load_pkg(&pkg_id).await.is_none() {
                    return Ok(AppDeploymentObservation::without_container(
                        ServiceInstanceState::NotExist,
                    ));
                }
                // A worker container matches only the current worker image and
                // ExtTool volume, so an image upgrade (new release package or
                // a rebuilt local image) recreates it.
                let image = self.worker_image()?;
                let exttool = self.paios_image(PaiosImageKind::Exttool)?;
                let expectation = self
                    .paios_docker()
                    .worker_expectation(&image, exttool.as_ref())
                    .await?;
                let Some(image_id) = expectation.image_id else {
                    return Ok(AppDeploymentObservation::without_container(
                        ServiceInstanceState::NotExist,
                    ));
                };
                worker = Some((
                    Self::worker_desc_with_image(desc, image_id.as_str()),
                    expectation.exttool_volume.unwrap_or_default(),
                ));
                desc
            }
            RuntimeType::NativeAgent | RuntimeType::NativeScript | RuntimeType::Model | RuntimeType::Vm => {
                return Err(ControlRuntItemErrors::NotSupport(
                    "vm runtime is reserved but not implemented".to_string(),
                ));
            }
        };

        let desc = worker.as_ref().map(|(desc, _)| desc).unwrap_or(desc);
        let container = if let Some(mut container) = self.inspect_current_docker_container().await?
        {
            let exttool_matches = worker.as_ref().map_or(true, |(_, volume)| {
                container
                    .identity
                    .labels
                    .get(DOCKER_LABEL_EXTTOOL_VOLUME)
                    .map(String::as_str)
                    == Some(volume.as_str())
            });
            if exttool_matches
                && self
                    .resolve_runtime_identity(&mut container.identity, desc)
                    .await?
            {
                let state = if container.running {
                    ServiceInstanceState::Started
                } else {
                    ServiceInstanceState::Exited
                };
                let health = if runtime == RuntimeType::Docker {
                    container.health
                } else if container.running {
                    DeploymentHealth::Healthy
                } else {
                    DeploymentHealth::Unhealthy
                };
                return Ok(AppDeploymentObservation {
                    state,
                    health,
                    container_id: container.container_id,
                    identity: Some(container.identity),
                    deployment_error: None,
                });
            }
            Some(container)
        } else {
            None
        };

        let state = if worker.is_some() {
            ServiceInstanceState::Stopped
        } else {
            let image_name = desc.docker_image_name.clone().ok_or_else(|| {
                ControlRuntItemErrors::ParserConfigError(format!(
                    "docker_image_name is missing for app {}",
                    self.app_id
                ))
            })?;
            if self
                .check_docker_image_exists(&image_name, desc.docker_image_digest.as_deref())
                .await?
                || self
                    .docker_image_loaded_from_pkg(&image_name, desc)
                    .await?
            {
                ServiceInstanceState::Stopped
            } else {
                ServiceInstanceState::NotExist
            }
        };
        Ok(AppDeploymentObservation {
            state,
            health: DeploymentHealth::Unknown,
            container_id: container
                .as_ref()
                .and_then(|value| value.container_id.clone()),
            identity: container.map(|value| value.identity),
            deployment_error: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn preview_operation(
        &self,
        operation: ControlOperation,
    ) -> Result<ControlCommandPreview> {
        let runtime = self.resolve_runtime()?;
        let commands = match (runtime, operation) {
            (RuntimeType::Docker, ControlOperation::Deploy) => self.preview_docker_deploy()?,
            (RuntimeType::Docker, ControlOperation::Start) => self.preview_docker_start()?,
            (RuntimeType::Docker, ControlOperation::Stop) => {
                vec![CommandSpec::new(
                    "docker",
                    ["rm", "-f", self.container_name().as_str()],
                )]
            }
            (RuntimeType::Docker, ControlOperation::Status) => self.preview_docker_status(),
            (RuntimeType::HostScript, ControlOperation::Deploy) => {
                self.preview_host_script_deploy()?
            }
            (RuntimeType::HostScript, ControlOperation::Start) => {
                self.preview_host_script_start()?
            }
            (RuntimeType::HostScript, ControlOperation::Stop) => {
                vec![CommandSpec::new(
                    "docker",
                    ["rm", "-f", self.container_name().as_str()],
                )]
            }
            (RuntimeType::HostScript, ControlOperation::Status) => {
                self.preview_host_script_status()?
            }
            (RuntimeType::Agent, ControlOperation::Deploy) => self.preview_agent_deploy()?,
            (RuntimeType::Agent, ControlOperation::Start) => self.preview_agent_start()?,
            (RuntimeType::Agent, ControlOperation::Stop) => vec![self.preview_agent_stop()],
            (RuntimeType::Agent, ControlOperation::Status) => self.preview_agent_status()?,
            (RuntimeType::NativeAgent, ControlOperation::Deploy) => {
                let mut commands = self.preview_agent_deploy()?;
                commands.retain(|c| c.program == "pkg-install");
                commands
            }
            (RuntimeType::NativeAgent, ControlOperation::Start) => {
                vec![CommandSpec::new(
                    self.native_agent_program().to_string_lossy(),
                    self.native_agent_args(Path::new("<agent package>"), self.select_agent_service_port()),
                )]
            }
            (RuntimeType::NativeAgent, ControlOperation::Stop) => {
                vec![CommandSpec::new("kill", ["<recorded process group>"])]
            }
            (RuntimeType::NativeAgent, ControlOperation::Status) => Vec::new(),
            (RuntimeType::NativeScript, ControlOperation::Deploy) => {
                let pkg_id = self
                    .script_pkg_id()
                    .ok_or_else(|| self.pkg_not_found("script package"))?;
                vec![CommandSpec::new("pkg-install", [pkg_id])]
            }
            (RuntimeType::NativeScript, ControlOperation::Start) => {
                let script = self.native_script().map_err(|(_, message)| {
                    ControlRuntItemErrors::NotSupport(message)
                })?;
                let package_root = Path::new("<script package>");
                let (entry, permissions) = match &script {
                    NativeScript::Preinstalled(manifest) => {
                        (manifest.entry.clone(), manifest.permissions.clone())
                    }
                    NativeScript::Own => ("<entry>".to_string(), self.own_script_permissions(package_root)),
                };
                vec![CommandSpec::new(
                    self.native_deno().to_string_lossy(),
                    native_script_args(&permissions, &package_root.join(entry)),
                )]
            }
            (RuntimeType::NativeScript, ControlOperation::Stop) => {
                vec![CommandSpec::new("kill", ["<recorded process group>"])]
            }
            (RuntimeType::NativeScript, ControlOperation::Status) => Vec::new(),
            (RuntimeType::Model, ControlOperation::Stop) => {
                vec![CommandSpec::new("kill", ["<recorded engine process group>"])]
            }
            (RuntimeType::Model, _) => Vec::new(),
            (RuntimeType::Vm, _) => {
                return Err(ControlRuntItemErrors::NotSupport(
                    "vm runtime is reserved but not implemented".to_string(),
                ));
            }
        };

        Ok(ControlCommandPreview { runtime, commands })
    }

    fn runtime_key(&self) -> String {
        match &self.config {
            LoaderConfig::Service(config) => {
                config.node_execution_spec.app_instance_id.runtime_key()
            }
            LoaderConfig::Local(_) => get_local_app_runtime_key(&self.app_id, &self.owner_user_id),
        }
    }

    fn container_name(&self) -> String {
        let app_host_name = match &self.config {
            LoaderConfig::Service(config) => &config.node_execution_spec.app_host_name,
            LoaderConfig::Local(_) => &self.app_id,
        };
        format!("buckyos-app-{app_host_name}")
    }

    fn app_instance_id(&self) -> String {
        match &self.config {
            LoaderConfig::Service(config) => config.node_execution_spec.app_instance_id.to_string(),
            LoaderConfig::Local(_) => format!("{}@{}", self.app_id, self.owner_user_id),
        }
    }

    fn app_did_string(&self) -> String {
        match &self.config {
            LoaderConfig::Service(config) => config.node_execution_spec.app_did.to_string(),
            LoaderConfig::Local(config) => config.app_doc.app_did().to_string(),
        }
    }

    fn local_app_doc(&self) -> Option<&AppDoc> {
        match &self.config {
            LoaderConfig::Service(_) => None,
            LoaderConfig::Local(config) => Some(&config.app_doc),
        }
    }

    fn execution_package(&self, key: &str) -> Option<&SubPkgDesc> {
        match &self.config {
            LoaderConfig::Service(config) => config.node_execution_spec.packages.get(key),
            LoaderConfig::Local(config) => config.app_doc.pkg_list.get(key),
        }
    }

    fn deployment(&self) -> Option<&DeploymentIdentity> {
        match &self.config {
            LoaderConfig::Service(config) => Some(&config.deployment),
            LoaderConfig::Local(_) => None,
        }
    }

    fn runtime_matches_target(&self, identity: &DockerRuntimeIdentity, desc: &SubPkgDesc) -> bool {
        docker_runtime_matches_target(identity, desc)
            && docker_runtime_matches_deployment(identity, self.deployment())
    }

    async fn resolve_runtime_identity(
        &self,
        identity: &mut DockerRuntimeIdentity,
        desc: &SubPkgDesc,
    ) -> Result<bool> {
        if self.runtime_matches_target(identity, desc) {
            return Ok(true);
        }
        let Some(expected_digest) = normalize_digest(desc.docker_image_digest.as_deref()) else {
            return Ok(false);
        };
        if !docker_runtime_package_matches(identity, desc)
            || !docker_runtime_matches_deployment(identity, self.deployment())
        {
            return Ok(false);
        }
        let Some(image_id) = identity.image_id.as_deref() else {
            return Ok(false);
        };
        let cache = IMAGE_REPO_DIGESTS.get_or_init(Default::default);
        let cached = cache
            .lock()
            .unwrap()
            .get(image_id)
            .filter(|(observed_at, _)| observed_at.elapsed() < IMAGE_REPO_DIGEST_CACHE_TTL)
            .map(|(_, digests)| digests.clone());
        if let Some(repo_digests) = cached {
            identity.repo_digests = repo_digests;
            if self.runtime_matches_target(identity, desc) {
                return Ok(true);
            }
        }
        identity.repo_digests = self.inspect_docker_image_repo_digests(image_id).await?;
        if identity.repo_digests.is_empty() {
            cache.lock().unwrap().remove(image_id);
        } else {
            let mut cache = cache.lock().unwrap();
            cache.retain(|_, (observed_at, _)| observed_at.elapsed() < IMAGE_REPO_DIGEST_CACHE_TTL);
            if cache.len() >= IMAGE_REPO_DIGEST_CACHE_LIMIT && !cache.contains_key(image_id) {
                let oldest = cache
                    .iter()
                    .min_by_key(|(_, (observed_at, _))| *observed_at)
                    .map(|(key, _)| key.clone());
                if let Some(oldest) = oldest {
                    cache.remove(&oldest);
                }
            }
            cache.insert(
                image_id.to_string(),
                (Instant::now(), identity.repo_digests.clone()),
            );
        }
        debug!(
            "resolved docker image {} for digest {}",
            image_id, expected_digest
        );
        Ok(self.runtime_matches_target(identity, desc))
    }

    fn install_config(&self) -> &ServiceSpecConfig {
        match &self.config {
            LoaderConfig::Service(config) => &config.node_execution_spec.service_spec_config,
            LoaderConfig::Local(config) => &config.install_config,
        }
    }

    fn service_ports_config(&self) -> HashMap<String, u16> {
        match &self.config {
            LoaderConfig::Service(config) => config.service_ports_config.clone(),
            LoaderConfig::Local(_) => HashMap::new(),
        }
    }

    /// The port a script app listens on inside its container (the AppDoc
    /// inner port of its primary service), handed over as `BUCKYOS_SERVICE_PORT`.
    fn script_inner_port(&self) -> Option<u16> {
        let services = &self.install_config().service_config;
        let ports = self.service_ports_config();
        primary_service_port(
            ports
                .keys()
                .filter_map(|name| services.get(name).map(|config| (name.as_str(), config.inner_port))),
        )
    }

    fn is_local_app(&self) -> bool {
        matches!(self.config, LoaderConfig::Local(_))
    }

    fn effective_app_type(&self) -> AppType {
        if let LoaderConfig::Service(config) = &self.config {
            return config.node_execution_spec.app_type;
        }
        let doc = self
            .local_app_doc()
            .expect("service app type is carried by NodeExecutionSpec");

        if doc.pkg_list.agent.is_some() {
            return AppType::Agent;
        }
        if doc.pkg_list.web.is_some() {
            return AppType::Web;
        }
        if self.docker_image_desc().is_some() {
            return AppType::AppService;
        }

        AppType::Service
    }

    fn resolve_runtime(&self) -> Result<RuntimeType> {
        let app_type = self.effective_app_type();
        if self.install_config().rdb_upgrade.is_some()
            && (app_type != AppType::AppService
                || self.script_pkg_id().is_none()
                || self.agent_pkg_id().is_some()
                || self.docker_image_desc().is_some())
        {
            return Err(ControlRuntItemErrors::NotSupport(
                "Managed RDB upgrades require a script Worker".into(),
            ));
        }
        if app_type == AppType::Model {
            return Ok(RuntimeType::Model);
        }
        let has_docker = self.docker_image_desc().is_some();
        let has_host_script = self.host_script_pkg_id().is_some();
        let has_agent_pkg = self.agent_pkg_id().is_some();
        let containers = self.product()?.container_enabled();

        if app_type == AppType::Agent || has_agent_pkg {
            if !has_agent_pkg {
                return Err(self.pkg_not_found("agent package"));
            }
            if self.run_mode() == AppRunMode::Native {
                return Ok(RuntimeType::NativeAgent);
            }
            if !containers {
                return Err(ControlRuntItemErrors::NotSupport(format!(
                    "agent app {} would run in a container, which this BuckyOS edition does not have; its Agent Service runs natively on its host runtime",
                    self.app_id
                )));
            }
            if !self.device_supports_container()? {
                return Err(ControlRuntItemErrors::NotSupport(format!(
                    "agent app {} requires container runtime but current device does not support containers",
                    self.app_id
                )));
            }
            return Ok(RuntimeType::Agent);
        }

        if self.is_local_app() {
            if !containers {
                return Err(ControlRuntItemErrors::NotSupport(format!(
                    "local app {} runs in a worker container, which this BuckyOS edition does not have",
                    self.app_id
                )));
            }
            if has_host_script {
                return Ok(RuntimeType::HostScript);
            }
            return Err(ControlRuntItemErrors::NotSupport(format!(
                "local app {} has no script or native host package for current platform",
                self.app_id
            )));
        }

        if self.run_mode() == AppRunMode::Native {
            if self.script_pkg_id().is_some() {
                return Ok(RuntimeType::NativeScript);
            }
            return Err(self.pkg_not_found("script package"));
        }

        if !containers {
            return Err(ControlRuntItemErrors::NotSupport(format!(
                "app {} needs a container runtime, which this BuckyOS edition does not have",
                self.app_id
            )));
        }

        if has_docker && self.device_supports_container()? {
            return Ok(RuntimeType::Docker);
        }

        if has_host_script {
            return Ok(RuntimeType::HostScript);
        }

        if has_docker {
            return Err(ControlRuntItemErrors::NotSupport(format!(
                "app {} only provides docker runtime but current device does not support containers",
                self.app_id
            )));
        }

        Ok(RuntimeType::Vm)
    }

    /// The product profile this node runs under. Tests use the full edition
    /// unless they set one, whatever is installed on the machine.
    fn product(&self) -> Result<ProductProfile> {
        if let Some(product) = &self.product_override {
            return Ok(product.clone());
        }
        if cfg!(test) {
            return Ok(ProductProfile::full());
        }
        crate::product::installed()
            .cloned()
            .map_err(|error| ControlRuntItemErrors::ParserConfigError(format!("product profile: {error}")))
    }

    fn device_supports_container(&self) -> Result<bool> {
        if !self.product()?.container_enabled() {
            return Ok(false);
        }
        if let Some(support_container) = self.support_container_override {
            return Ok(support_container);
        }
        let runtime = get_buckyos_api_runtime().map_err(|error| {
            ControlRuntItemErrors::ParserConfigError(format!(
                "load buckyos runtime for container support failed: {}",
                error
            ))
        })?;
        let device_config = runtime.device_config.as_ref().ok_or_else(|| {
            ControlRuntItemErrors::ParserConfigError(
                "buckyos runtime missing device_config for container support".to_string(),
            )
        })?;
        Ok(device_config.support_container)
    }

    fn docker_image_desc(&self) -> Option<&SubPkgDesc> {
        if let LoaderConfig::Service(config) = &self.config {
            return config
                .node_execution_spec
                .packages
                .values()
                .find(|package| package.docker_image_name.is_some());
        }
        let pkg_list = &self.local_app_doc()?.pkg_list;
        if self.platform.arch == PlatformArch::Aarch64 {
            pkg_list
                .aarch64_docker_image
                .as_ref()
                .or(pkg_list.amd64_docker_image.as_ref())
        } else {
            pkg_list
                .amd64_docker_image
                .as_ref()
                .or(pkg_list.aarch64_docker_image.as_ref())
        }
    }

    fn agent_desc(&self) -> Option<&SubPkgDesc> {
        self.execution_package("agent")
    }

    fn host_app_desc(&self) -> Option<&SubPkgDesc> {
        if let LoaderConfig::Service(config) = &self.config {
            return config
                .node_execution_spec
                .packages
                .iter()
                .find_map(|(key, package)| key.ends_with("_app").then_some(package));
        }
        let pkg_list = &self.local_app_doc()?.pkg_list;
        match (self.platform.os, self.platform.arch) {
            (PlatformOs::Linux, PlatformArch::Aarch64) => pkg_list
                .aarch64_linux_app
                .as_ref()
                .or(pkg_list.amd64_linux_app.as_ref()),
            (PlatformOs::Linux, PlatformArch::Amd64) => pkg_list
                .amd64_linux_app
                .as_ref()
                .or(pkg_list.aarch64_linux_app.as_ref()),
            (PlatformOs::Macos, PlatformArch::Aarch64) => pkg_list
                .aarch64_apple_app
                .as_ref()
                .or(pkg_list.amd64_apple_app.as_ref()),
            (PlatformOs::Macos, PlatformArch::Amd64) => pkg_list
                .amd64_apple_app
                .as_ref()
                .or(pkg_list.aarch64_apple_app.as_ref()),
            (PlatformOs::Windows, PlatformArch::Aarch64) => pkg_list
                .aarch64_win_app
                .as_ref()
                .or(pkg_list.amd64_win_app.as_ref()),
            (PlatformOs::Windows, PlatformArch::Amd64) => pkg_list
                .amd64_win_app
                .as_ref()
                .or(pkg_list.aarch64_win_app.as_ref()),
        }
    }

    fn host_app_pkg_id(&self) -> Option<String> {
        self.host_app_desc()
            .and_then(SubPkgDesc::get_pkg_id_with_objid)
    }

    fn script_desc(&self) -> Option<&SubPkgDesc> {
        self.execution_package("script")
    }

    fn script_pkg_id(&self) -> Option<String> {
        self.script_desc()
            .and_then(SubPkgDesc::get_pkg_id_with_objid)
    }

    /// Returns the package ID for the HostScript runtime.
    /// Prefers the platform-independent `script` field; falls back to
    /// platform-specific host app fields for native binaries.
    fn host_script_pkg_id(&self) -> Option<String> {
        self.script_pkg_id().or_else(|| self.host_app_pkg_id())
    }

    /// Returns the SubPkgDesc used for HostScript labels.
    fn host_script_desc(&self) -> Option<&SubPkgDesc> {
        self.script_desc().or_else(|| self.host_app_desc())
    }

    fn agent_pkg_id(&self) -> Option<String> {
        self.execution_package("agent")
            .and_then(SubPkgDesc::get_pkg_id_with_objid)
    }

    fn agent_skills_pkg_id(&self) -> Option<String> {
        self.execution_package("agent_skills")
            .and_then(SubPkgDesc::get_pkg_id_with_objid)
    }

    fn pkg_not_found(&self, role: &str) -> ControlRuntItemErrors {
        ControlRuntItemErrors::PkgNotExist(format!(
            "app {} {} not found for current platform",
            self.app_id, role
        ))
    }

    async fn ensure_pkg_installed(&self, pkg_id: &str) -> Result<MediaInfo> {
        let mut env = new_system_package_env();
        self.ensure_pkg_meta_indexed(&env, pkg_id).await?;
        match env.install_pkg(pkg_id, true, false).await {
            Ok(_) => info!("installed pkg {} for app {}", pkg_id, self.app_id),
            Err(PkgError::PackageAlreadyInstalled(_)) => {
                info!("pkg {} already installed for app {}", pkg_id, self.app_id)
            }
            Err(error) => {
                warn!(
                    "install pkg {} for app {} failed, will continue to load installed media if present: {}",
                    pkg_id, self.app_id, error
                );
            }
        }

        env.load(pkg_id).await.map_err(|error| {
            ControlRuntItemErrors::ExecuteError(
                "load_pkg".to_string(),
                format!("load pkg {} failed: {}", pkg_id, error),
            )
        })
    }

    async fn try_load_pkg(&self, pkg_id: &str) -> Option<MediaInfo> {
        let env = new_system_package_env();
        env.load(pkg_id).await.ok()
    }

    async fn prepare_docker_image(&self) -> Result<()> {
        let desc = self
            .docker_image_desc()
            .ok_or_else(|| self.pkg_not_found("docker image"))?;
        let image_name = desc.docker_image_name.clone().ok_or_else(|| {
            ControlRuntItemErrors::ParserConfigError(format!(
                "docker_image_name is missing for app {}",
                self.app_id
            ))
        })?;
        let digest = desc.docker_image_digest.clone();

        if self
            .check_docker_image_exists(image_name.as_str(), digest.as_deref())
            .await?
        {
            return Ok(());
        }

        if let Some(pkg_id) = desc.get_pkg_id_with_objid() {
            if let Ok(media_info) = self.ensure_pkg_installed(pkg_id.as_str()).await {
                if let Some(tar_path) = self.find_docker_image_tar(&media_info) {
                    info!(
                        "load docker image for app {} from {}",
                        self.app_id,
                        tar_path.display()
                    );
                    self.load_docker_image_from_tar(tar_path.as_path()).await?;
                    if self
                        .check_docker_image_exists(image_name.as_str(), digest.as_deref())
                        .await?
                    {
                        return Ok(());
                    }
                } else if let Some(layout) =
                    inspect_docker_image_layout(&media_info.full_path, self.platform.arch)?
                {
                    let expected_digest = normalize_digest(digest.as_deref());
                    if expected_digest
                        .map(|expected| !layout.image_digests.iter().any(|digest| digest == expected))
                        .unwrap_or(false)
                    {
                        return Err(ControlRuntItemErrors::ExecuteError(
                            "docker image layout".to_string(),
                            format!(
                                "docker image digest mismatch for app {}: expected {}, got {}",
                                self.app_id,
                                expected_digest.unwrap_or_default(),
                                layout.image_digests.join(", ")
                            ),
                        ));
                    }
                    if self
                        .docker_image_is_layout_image(image_name.as_str(), &layout)
                        .await?
                    {
                        return Ok(());
                    }
                    info!(
                        "load docker image layout for app {} from {}",
                        self.app_id,
                        media_info.full_path.display()
                    );
                    self.load_docker_image_from_layout(
                        media_info.full_path.as_path(),
                        &layout,
                        image_name.as_str(),
                    )
                    .await?;
                    return Ok(());
                }
            }
        }

        self.pull_docker_image(image_name.as_str(), digest.as_deref())
            .await?;

        if !self
            .check_docker_image_exists(image_name.as_str(), digest.as_deref())
            .await?
        {
            return Err(ControlRuntItemErrors::ExecuteError(
                "deploy".to_string(),
                format!("docker image {} prepared but validation failed", image_name),
            ));
        }

        Ok(())
    }

    async fn start_docker(&self) -> Result<()> {
        self.prepare_docker_image().await?;

        let desc = self
            .docker_image_desc()
            .ok_or_else(|| self.pkg_not_found("docker image"))?;
        let image_name = desc.docker_image_name.clone().ok_or_else(|| {
            ControlRuntItemErrors::ParserConfigError(format!(
                "docker_image_name is missing for app {}",
                self.app_id
            ))
        })?;
        let container_name = self.container_name();

        self.stop_docker().await?;

        let env_vars = self.build_runtime_env(PackageRole::DockerImage).await?;
        let mut args: Vec<String> = vec![
            "run".to_string(),
            //"--rm".to_string(),
            "-d".to_string(),
            "--name".to_string(),
            container_name.clone(),
        ];
        append_host_gateway_run_args(&mut args);

        for (service_name, instance_port) in self.service_ports_config() {
            let container_port = self
                .install_config()
                .service_config
                .get(service_name.as_str())
                .map(|config| config.inner_port)
                .ok_or_else(|| {
                    ControlRuntItemErrors::ParserConfigError(format!(
                        "service {} port mapping missing in app_doc for {}",
                        service_name, self.app_id
                    ))
                })?;
            args.push("-p".to_string());
            args.push(format!("{instance_port}:{container_port}"));
        }

        for volume in self.bind_volumes(&self.build_volume_mounts()?, host_selinux_enabled())? {
            args.push("-v".to_string());
            args.push(volume);
        }

        for (key, value) in env_vars.iter() {
            args.push("-e".to_string());
            args.push(format!("{key}={value}"));
        }

        for (key, value) in self.docker_runtime_labels(desc) {
            args.push("--label".to_string());
            args.push(format!("{key}={value}"));
        }

        if let Some(container_param) = &self.install_config().container_param {
            args.extend(split_shell_words(container_param.as_str())?);
        }

        args.push(image_name.clone());
        let output = run_command("docker", &args, None, None).await?;
        ensure_run_success("docker run", &output)?;
        info!(
            "docker container {} started for app {} with image {}",
            container_name, self.app_id, image_name
        );
        Ok(())
    }

    async fn stop_docker(&self) -> Result<()> {
        self.remove_current_docker_container().await
    }

    async fn start_host_script(&self) -> Result<()> {
        // Mirror start_agent: re-run deploy so the worker image, pkg install
        // and the shared buckyos-tools volume are all guaranteed before
        // we hand off to run_worker_container. Without this, a host-script
        // app whose very first start happened before the exttool volume was
        // seeded (e.g. the image pull lost the race with another app's
        // deploy) would stay running forever without the ExtTool mount,
        // because the ensure loop sees the container as Started and never
        // restarts it.
        let _ = self.deploy().await?;

        let pkg_id = self
            .host_script_pkg_id()
            .ok_or_else(|| self.pkg_not_found("script or host app package"))?;
        let media_info = self.ensure_pkg_installed(pkg_id.as_str()).await?;
        let package_root = media_info.full_path.clone();
        if !package_root.exists() {
            return Err(ControlRuntItemErrors::ExecuteError(
                "start".to_string(),
                format!(
                    "host script package root {} not found",
                    package_root.display()
                ),
            ));
        }

        self.stop_host_script().await?;

        self.run_worker_container(
            PackageRole::HostApp,
            "script",
            package_root.as_path(),
            None,
            self.script_inner_port(),
            self.host_script_desc(),
        )
        .await
    }

    async fn stop_host_script(&self) -> Result<()> {
        self.revoke_rdb().await;
        self.remove_current_docker_container().await
    }

    async fn start_agent(&self) -> Result<()> {
        let _ = self.deploy().await?;

        let desc = self
            .agent_desc()
            .ok_or_else(|| self.pkg_not_found("agent package"))?;
        let media_info = self
            .package_media_info(PackageRole::AgentPkg)
            .await?
            .ok_or_else(|| self.pkg_not_found("agent package"))?;
        let agent_root = media_info.full_path.clone();
        if !agent_root.exists() {
            return Err(ControlRuntItemErrors::ExecuteError(
                "start".to_string(),
                format!("agent package root {} not found", agent_root.display()),
            ));
        }
        let agent_skills_root = match self.agent_skills_pkg_id() {
            Some(pkg_id) => {
                let media_info = self
                    .try_load_pkg(pkg_id.as_str())
                    .await
                    .ok_or_else(|| self.pkg_not_found("agent skills package"))?;
                if !media_info.full_path.exists() {
                    return Err(ControlRuntItemErrors::ExecuteError(
                        "start".to_string(),
                        format!(
                            "agent skills package root {} not found",
                            media_info.full_path.display()
                        ),
                    ));
                }
                Some(media_info.full_path)
            }
            None => None,
        };

        self.stop_agent().await?;

        let service_port = self.select_agent_service_port();
        self.run_worker_container(
            PackageRole::AgentPkg,
            "agent",
            agent_root.as_path(),
            agent_skills_root.as_deref(),
            Some(service_port),
            Some(desc),
        )
        .await
    }

    async fn stop_agent(&self) -> Result<()> {
        // Switched from running natively: that process goes first.
        self.native_process().stop().await?;
        self.remove_current_docker_container().await
    }

    fn run_mode(&self) -> AppRunMode {
        match &self.config {
            LoaderConfig::Service(config) => config.run_mode,
            LoaderConfig::Local(_) => AppRunMode::Container,
        }
    }

    fn native_agent_program(&self) -> PathBuf {
        self.native_program_override.clone().unwrap_or_else(|| {
            get_buckyos_root_dir()
                .join("bin")
                .join("opendan")
                .join(if cfg!(windows) { "opendan.exe" } else { "opendan" })
        })
    }

    /// Why this deployment's native process last failed to run, while that
    /// still holds (cleared once it runs and listens, or is stopped).
    pub(crate) fn native_failure(&self) -> Option<DeploymentError> {
        match self.resolve_runtime() {
            Ok(RuntimeType::NativeAgent | RuntimeType::NativeScript) => {
                self.native_process().failure(&self.deployment_key()).map(|failure| failure.error)
            }
            Ok(RuntimeType::Model) => match &self.config {
                LoaderConfig::Service(config) => {
                    crate::model_runtime::ModelInstance::new(&self.model_env(), config).failure()
                }
                LoaderConfig::Local(_) => None,
            },
            Ok(RuntimeType::Docker | RuntimeType::HostScript | RuntimeType::Agent | RuntimeType::Vm)
            | Err(_) => None,
        }
    }

    fn model_env(&self) -> Arc<crate::model_runtime::ModelEnv> {
        self.model_env_override
            .clone()
            .unwrap_or_else(crate::model_runtime::ModelEnv::production)
    }

    fn model_config(&self) -> Result<&AppServiceInstanceConfig> {
        match &self.config {
            LoaderConfig::Service(config) => Ok(config),
            LoaderConfig::Local(_) => Err(ControlRuntItemErrors::NotSupport(format!(
                "model app {} runs only as a service instance",
                self.app_id
            ))),
        }
    }

    /// Where this instance's native process is recorded.
    fn native_process(&self) -> NativeProcess {
        let dir = self
            .native_state_root_override
            .clone()
            .unwrap_or_else(|| get_buckyos_root_dir().join("local").join(NATIVE_APP_STATE_DIR));
        NativeProcess::new(dir, self.runtime_key())
    }

    /// The deployment a native process runs (`<app doc>#<spec generation>`):
    /// another one restarts it.
    fn deployment_key(&self) -> String {
        match &self.config {
            LoaderConfig::Service(config) => crate::native_app::deployment_key(&config.deployment),
            LoaderConfig::Local(config) => config.app_doc.app_did().to_string(),
        }
    }

    fn native_agent_args(&self, agent_root: &Path, service_port: u16) -> Vec<String> {
        vec![
            "--appid".to_string(),
            self.app_id.clone(),
            "--agent-bin".to_string(),
            agent_root.to_string_lossy().to_string(),
            "--service-port".to_string(),
            service_port.to_string(),
        ]
    }

    /// A native process is ready when its service ports answer, not when its
    /// pid lives. A process gone without `stop` crashed: the next start
    /// waits out the backoff, and the error stays visible meanwhile. That is
    /// for the deployment that failed: another one starts at once.
    async fn observe_native(&self, pkg_id: Option<String>) -> Result<AppDeploymentObservation> {
        let process = self.native_process();
        if self.wanted_stopped() && process.running().is_none() {
            // Nobody calls `stop` when nothing runs: stopping an instance
            // that crashed or never started forgets why, so that the next
            // start is a fresh one.
            process.stop().await?;
            process.clear_failure();
        }
        let installed = match pkg_id {
            Some(pkg_id) => self.try_load_pkg(&pkg_id).await.is_some(),
            None => false,
        };
        if !installed {
            return Ok(AppDeploymentObservation::without_container(ServiceInstanceState::NotExist));
        }
        let deployment = self.deployment_key();
        if let Some(record) = process.running() {
            if record.deployment != deployment {
                // Another deployment (an update): start replaces it.
                return Ok(AppDeploymentObservation::without_container(ServiceInstanceState::Stopped));
            }
            return Ok(match process.readiness(&record, buckyos_get_unix_timestamp()) {
                NativeReadiness::Ready => {
                    process.clear_failure();
                    AppDeploymentObservation::native(
                        ServiceInstanceState::Started,
                        DeploymentHealth::Healthy,
                        None,
                    )
                }
                NativeReadiness::Starting => AppDeploymentObservation::native(
                    ServiceInstanceState::Started,
                    DeploymentHealth::Unknown,
                    None,
                ),
                NativeReadiness::NotListening(error) => AppDeploymentObservation::native(
                    ServiceInstanceState::Started,
                    DeploymentHealth::Unhealthy,
                    Some(error),
                ),
            });
        }
        let crash = process.reap_crash().filter(|failure| failure.deployment == deployment);
        if let Some(failure) = crash.or_else(|| process.failure(&deployment)) {
            return Ok(AppDeploymentObservation::native(
                ServiceInstanceState::Exited,
                DeploymentHealth::Unhealthy,
                Some(failure.error),
            ));
        }
        Ok(AppDeploymentObservation::without_container(ServiceInstanceState::Stopped))
    }

    /// Whether this instance is to be stopped (what `run_item` takes as such).
    fn wanted_stopped(&self) -> bool {
        match &self.config {
            LoaderConfig::Service(config) => !matches!(
                config.target_state,
                ServiceInstanceState::Started | ServiceInstanceState::Exited
            ),
            LoaderConfig::Local(_) => false,
        }
    }

    /// Runs `attempt` unless the last failure of this deployment still backs
    /// off; a failed attempt is recorded for the next observation and backoff.
    async fn start_native<F>(&self, attempt: F) -> Result<()>
    where
        F: std::future::Future<Output = std::result::Result<(), (&'static str, String)>>,
    {
        let process = self.native_process();
        let deployment = self.deployment_key();
        if let Some((wait, failure)) = process.backoff(&deployment, buckyos_get_unix_timestamp()) {
            return Err(exec_error(
                "start",
                format!(
                    "{} starts again in {wait}s; last failure: {} ({})",
                    self.app_id, failure.error.message, failure.error.code
                ),
            ));
        }
        match attempt.await {
            Ok(()) => Ok(()),
            Err((code, message)) => {
                process.record_failure(&deployment, code, message.clone());
                Err(exec_error("start", message))
            }
        }
    }

    /// Every service port of the instance must be free on loopback before
    /// the process starts: a port another program holds fails the start
    /// with the app, service and address, it is never taken over.
    fn check_native_ports(&self, ports: &BTreeMap<String, u16>) -> std::result::Result<(), (&'static str, String)> {
        for (service, port) in ports {
            if !port_free(*port) {
                return Err((
                    ERR_PORT_CONFLICT,
                    format!(
                        "app {} service {service} cannot listen on port {port}: the port is in use by another program",
                        self.app_id
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Identity env plus host paths for a process of this node: the same
    /// contract as the worker container, with host values and the node's own
    /// gateway on loopback.
    async fn native_runtime_env(
        &self,
        role: PackageRole,
        package_root: &Path,
        app_type_label: &str,
    ) -> std::result::Result<HashMap<String, String>, (&'static str, String)> {
        let data_dir = self.app_data_dir();
        for dir in [data_dir.clone(), self.worker_log_dir(), self.worker_storage_dir()] {
            validate_app_private_mount(&dir).map_err(|error| (ERR_SPAWN, error.to_string()))?;
            ensure_directory(&dir, false).map_err(|error| (ERR_SPAWN, error.to_string()))?;
        }
        let mut env = self.build_runtime_env(role).await.map_err(|error| match error {
            ControlRuntItemErrors::NotSupport(message) => (ERR_NOT_ADMITTED, message),
            other => (ERR_SPAWN, other.to_string()),
        })?;
        let gateway = "127.0.0.1";
        env.insert("BUCKYOS_ROOT".to_string(), get_buckyos_root_dir().to_string_lossy().to_string());
        env.insert("BUCKYOS_HOST_GATEWAY".to_string(), gateway.to_string());
        env.insert(
            BUCKYOS_KEVENT_DAEMON_ADDR_ENV.to_string(),
            format!("{gateway}:{KEVENT_SERVICE_NATIVE_PORT}"),
        );
        env.insert("BUCKYOS_TOOL_ENDPOINT".to_string(), format!("http://{gateway}:{NODE_GATEWAY_PORT}"));
        env.insert(BUCKYOS_DATA_DIR_ENV.to_string(), data_dir.to_string_lossy().to_string());
        env.insert("BUCKYOS_LOG_DIR".to_string(), self.worker_log_dir().to_string_lossy().to_string());
        env.insert("BUCKYOS_STORAGE_DIR".to_string(), self.worker_storage_dir().to_string_lossy().to_string());
        env.insert("BUCKYOS_PKG_DIR".to_string(), package_root.to_string_lossy().to_string());
        env.insert("BUCKYOS_APP_TYPE".to_string(), app_type_label.to_string());
        Ok(env)
    }

    /// Start the Agent Service as a detached process of this node with the
    /// same identity contract as the worker container (device-signed
    /// `BUCKYOS_APP_TOKEN`, app identity env), host paths and the node's
    /// own gateway.
    async fn start_native_agent(&self) -> Result<()> {
        self.start_native(self.try_start_native_agent()).await
    }

    async fn try_start_native_agent(&self) -> std::result::Result<(), (&'static str, String)> {
        let _ = self.deploy().await.map_err(|error| (ERR_SPAWN, error.to_string()))?;
        let agent_root = self
            .package_media_info(PackageRole::AgentPkg)
            .await
            .map_err(|error| (ERR_SPAWN, error.to_string()))?
            .map(|m| m.full_path)
            .filter(|p| p.exists())
            .ok_or_else(|| (ERR_ENTRY, self.pkg_not_found("agent package").to_string()))?;
        let skills_root = match self.agent_skills_pkg_id() {
            Some(pkg_id) => Some(
                self.try_load_pkg(pkg_id.as_str())
                    .await
                    .map(|m| m.full_path)
                    .filter(|p| p.exists())
                    .ok_or_else(|| (ERR_ENTRY, self.pkg_not_found("agent skills package").to_string()))?,
            ),
            None => None,
        };
        // Switched from the container: it goes first (only where containers run).
        if self.device_supports_container().unwrap_or(false) {
            if let Err(error) = self.remove_current_docker_container().await {
                warn!("native agent {}: leftover container not removed: {error}", self.app_id);
            }
        }
        let process = self.native_process();
        process.stop().await.map_err(|error| (ERR_SPAWN, error.to_string()))?;

        let service_port = self.select_agent_service_port();
        let ports = BTreeMap::from([(AGENT_SERVICE_NAME.to_string(), service_port)]);
        self.check_native_ports(&ports)?;
        let mut env = self
            .native_runtime_env(PackageRole::AgentPkg, &agent_root, "agent")
            .await?;
        env.insert("BUCKYOS_SERVICE_PORT".to_string(), service_port.to_string());
        if let Some(skills) = &skills_root {
            env.insert("BUCKYOS_AGENT_SKILLS_PKG_DIR".to_string(), skills.to_string_lossy().to_string());
        }
        env.insert(OPENDAN_SERVICE_MODE_ENV.to_string(), "native".to_string());
        if cfg!(windows) || crate::node_executor_host::desktop_mode(cfg!(target_os = "macos"))
            || crate::host_account::runs_as_node_daemon(crate::host_account::load().as_ref()) {
            let runtime = get_buckyos_api_runtime().map_err(|e| (ERR_SPAWN, e.to_string()))?;
            if let Some(device) = runtime.device_config.as_ref() {
                env.insert("OPENDAN_NATIVE_NODE_DID".into(), device.id.to_string());
                env.insert("OPENDAN_COMPUTER_IPC".into(), buckyos_api::node_executor_ipc::local_executor_endpoint(&get_buckyos_root_dir()));
            }
        }

        let program = self.native_agent_program();
        let args = self.native_agent_args(&agent_root, service_port);
        // OpenDAN keeps its own log under logs/opendan; this one catches
        // what it prints before that (and panics).
        let log = self.worker_log_dir().join("native.log");
        process
            .spawn(&program, &args, &env, &agent_root, &log, &self.deployment_key(), ports)
            .map(|_| ())
            .map_err(|error| (ERR_SPAWN, error.to_string()))
    }

    /// What this script app runs by natively: its product manifest entry,
    /// or, where the product admits a user's own script apps, its package
    /// (whose owner `check_product_admission` checks before it starts).
    fn native_script(&self) -> std::result::Result<NativeScript, (&'static str, String)> {
        let product = self.product().map_err(|error| (ERR_NOT_ADMITTED, error.to_string()))?;
        if let Some(manifest) = product.preinstalled_script_app(&self.app_did_string()) {
            return Ok(NativeScript::Preinstalled(manifest.clone()));
        }
        if !product.capabilities.user_service_apps {
            return Ok(NativeScript::Own);
        }
        Err((
            ERR_NOT_ADMITTED,
            format!(
                "app {} is not a preinstalled script app of this BuckyOS edition",
                self.app_id
            ),
        ))
    }

    /// The entry of a user's own script app in its installed package; one
    /// Deno does not run (Python included) is refused.
    fn own_script_entry(&self, package_root: &Path) -> std::result::Result<String, (&'static str, String)> {
        let config = fs::read_to_string(package_root.join(buckyos_api::SCRIPT_CONFIG_FILE)).ok();
        let entry = buckyos_api::script_package_entry(config.as_deref(), |name| {
            package_root.join(name).is_file()
        })
        .ok_or_else(|| {
            (
                ERR_ENTRY,
                format!(
                    "app {} has no entry: name it in {} or add main.ts",
                    self.app_id,
                    buckyos_api::SCRIPT_CONFIG_FILE
                ),
            )
        })?;
        if buckyos_api::script_entry_interpreter(&entry).is_none() {
            let denied = buckyos_api::AdmissionDenied::ScriptNotDeno { entry };
            return Err((ERR_NOT_ADMITTED, format!("app {}: {denied} ({})", self.app_id, denied.code())));
        }
        Ok(entry)
    }

    /// Deno permissions of a user's own script app: the network, its env,
    /// its package to read and its data, cache and log directories to read
    /// and write. Nothing else of the node (other users, the named stores,
    /// keys) and no subprocesses.
    pub(crate) fn own_script_permissions(&self, package_root: &Path) -> Vec<String> {
        // A directory reached through a symlink is granted as both paths.
        let join = |dirs: &[PathBuf]| {
            let mut paths: Vec<String> = Vec::new();
            for dir in dirs {
                let canonical = if cfg!(windows) { None } else { fs::canonicalize(dir).ok() };
                for path in std::iter::once(dir.clone()).chain(canonical) {
                    let path = path.to_string_lossy().to_string();
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
            }
            paths.join(",")
        };
        let writable = [
            self.app_data_dir(),
            self.app_cache_dir(),
            self.worker_log_dir(),
            self.worker_storage_dir(),
        ];
        let mut readable = vec![package_root.to_path_buf()];
        readable.extend(writable.iter().cloned());
        vec![
            "--allow-net".to_string(),
            "--allow-env".to_string(),
            format!("--allow-read={}", join(&readable)),
            format!("--allow-write={}", join(&writable)),
        ]
    }

    fn native_deno(&self) -> PathBuf {
        self.native_deno_override.clone().unwrap_or_else(|| {
            NATIVE_DENO_RELATIVE_DIR
                .iter()
                .fold(get_buckyos_root_dir(), |dir, part| dir.join(part))
                .join(if cfg!(windows) { "deno.exe" } else { "deno" })
        })
    }

    /// Runs a script app with the node's own Deno, from its installed
    /// package (cwd), on the instance ports of its run config
    /// (`app_instance_config.service_ports_config`, which the app reads and
    /// binds on loopback itself).
    async fn start_native_script(&self) -> Result<()> {
        self.start_native(self.try_start_native_script()).await
    }

    async fn try_start_native_script(&self) -> std::result::Result<(), (&'static str, String)> {
        let script = self.native_script()?;
        let pkg_id = self
            .script_pkg_id()
            .ok_or_else(|| (ERR_ENTRY, self.pkg_not_found("script package").to_string()))?;
        let package_root = self
            .ensure_pkg_installed(pkg_id.as_str())
            .await
            .map_err(|error| (ERR_SPAWN, error.to_string()))?
            .full_path;
        let deno = self.native_deno();
        if !deno.is_file() {
            return Err((
                ERR_INTERPRETER,
                format!("the node's Deno is missing at {}", deno.display()),
            ));
        }
        let configured = self.service_ports_config();
        let (entry, services) = match &script {
            NativeScript::Preinstalled(manifest) => (manifest.entry.clone(), manifest.services.clone()),
            NativeScript::Own => {
                let entry = self.own_script_entry(&package_root)?;
                let mut services: Vec<String> = configured.keys().cloned().collect();
                services.sort();
                if services.is_empty() {
                    return Err((
                        ERR_PORT_CONFIG,
                        format!("app {} has no service port in its run config", self.app_id),
                    ));
                }
                (entry, services)
            }
        };
        let entry = package_root.join(&entry);
        if !entry.is_file() {
            return Err((
                ERR_ENTRY,
                format!("entry {} of app {} is missing", entry.display(), self.app_id),
            ));
        }
        let mut ports = BTreeMap::new();
        for service in &services {
            let port = configured.get(service).copied().ok_or_else(|| {
                (
                    ERR_PORT_CONFIG,
                    format!(
                        "app {} service {service} has no instance port in its run config",
                        self.app_id
                    ),
                )
            })?;
            ports.insert(service.clone(), port);
        }
        // An older process of this app (an update) holds its ports: it stops first.
        let process = self.native_process();
        self.revoke_rdb().await;
        process.stop().await.map_err(|error| (ERR_SPAWN, error.to_string()))?;
        self.check_native_ports(&ports)?;

        let mut env = self
            .native_runtime_env(PackageRole::HostApp, &package_root, "script")
            .await?;
        if let Some(port) = primary_service_port(ports.iter().map(|(name, port)| (name.as_str(), *port))) {
            env.insert("BUCKYOS_SERVICE_PORT".to_string(), port.to_string());
        }
        let deno_dir = self.app_cache_dir().join("deno");
        validate_app_private_mount(&deno_dir).map_err(|error| (ERR_SPAWN, error.to_string()))?;
        ensure_directory(&deno_dir, false).map_err(|error| (ERR_SPAWN, error.to_string()))?;
        env.insert("DENO_DIR".to_string(), deno_dir.to_string_lossy().to_string());
        env.insert("DENO_NO_UPDATE_CHECK".to_string(), "1".to_string());
        if cfg!(windows) {
            // Deno mirrors each module's absolute path under DENO_DIR/gen/file:
            // past MAX_PATH there, and then most tools cannot remove the cache.
            env.insert("DENO_EMIT_CACHE_MODE".to_string(), "disable".to_string());
        }
        env.insert("SCRIPT_APP_ID".to_string(), self.app_id.clone());
        env.insert("SCRIPT_PACKAGE_ROOT".to_string(), package_root.to_string_lossy().to_string());
        env.insert("SCRIPT_DATA_ROOT".to_string(), self.app_data_dir().to_string_lossy().to_string());

        // After its directories exist, so they are granted as Deno resolves them.
        let permissions = match &script {
            NativeScript::Preinstalled(manifest) => manifest.permissions.clone(),
            NativeScript::Own => self.own_script_permissions(&package_root),
        };
        let args = native_script_args(&permissions, &entry);
        self.inject_rdb(&mut env)
            .await
            .map_err(|error| (ERR_SPAWN, error.to_string()))?;
        let log = self.worker_log_dir().join("native.log");
        process
            .spawn(&deno, &args, &env, &package_root, &log, &self.deployment_key(), ports)
            .map_err(|error| (ERR_SPAWN, error.to_string()))?;
        // An app that dies at once (bad entry, missing module) fails this
        // start instead of looking started.
        tokio::time::sleep(Duration::from_millis(500)).await;
        if process.running().is_none() {
            let tail = crate::native_app::log_tail(&log);
            let _ = process.stop().await;
            return Err((
                crate::native_app::ERR_EXITED,
                format!("app {} exited right after it started: {tail}", self.app_id),
            ));
        }
        Ok(())
    }

    /// Build + launch a worker container (paios/aios) with the unified
    /// instance-volume layout. Called by both start_agent and start_host_script.
    async fn run_worker_container(
        &self,
        role: PackageRole,
        app_type_label: &str,
        pkg_source_root: &Path,
        agent_skills_root: Option<&Path>,
        service_port: Option<u16>,
        desc: Option<&SubPkgDesc>,
    ) -> Result<()> {
        let (image, image_id, exttool_volume) = self.worker_runtime().await?;
        let image_name = image.reference;
        let container_name = self.container_name();
        let instance_volume = self.instance_volume_name();
        let mut env_vars = self
            .build_worker_runtime_env(
                role,
                app_type_label,
                service_port,
                agent_skills_root.is_some(),
            )
            .await?;
        let mounts = self.build_worker_volume_mounts(pkg_source_root, role, agent_skills_root)?;
        if role == PackageRole::HostApp {
            self.inject_rdb(&mut env_vars).await?;
        }

        info!(
            "starting worker app_type={} id={} image={} pkg_source={} instance_volume={} safe_mode={}",
            app_type_label,
            container_name,
            image_name,
            pkg_source_root.display(),
            instance_volume,
            self.safe_mode,
        );

        let mut args: Vec<String> = vec![
            "run".to_string(),
            "--rm".to_string(),
            "-d".to_string(),
            "--name".to_string(),
            container_name.clone(),
        ];
        append_host_gateway_run_args(&mut args);

        // Named instance volume (private per-app).
        args.push("-v".to_string());
        args.push(format!(
            "{}:{}:rw",
            instance_volume, WORKER_CONTAINER_INSTANCE_VOLUME_ROOT
        ));

        // The node's tools volume (buckyos-tools; on Linux a bind of
        // $BUCKYOS_ROOT/tools), seeded once from paios/exttool when it is
        // created and mounted read-only per the §9 permission matrix;
        // extension packages are installed by node_daemon's reconciler, not
        // by apps.
        //
        // When the volume does not exist we skip the mount. The Worker image bakes a minimal /opt/buckyos/tools layout of
        // its own and entrypoint.sh no-ops without a tool cache, so apps that
        // don't exercise baked tools still start.
        if let Some(volume) = exttool_volume.as_ref() {
            args.push("-v".to_string());
            args.push(format!("{}:{}:ro", volume, WORKER_CONTAINER_EXTTOOL_ROOT));
        } else {
            warn!(
                "no ExtTool volume is available; starting {} without the ExtTool mount",
                container_name
            );
        }

        // Bind mounts (pkg source ro, logs, storage, data, declared mounts).
        for volume in self.bind_volumes(&mounts, host_selinux_enabled())? {
            args.push("-v".to_string());
            args.push(volume);
        }

        // Port publishing. Agents publish their service_port; scripts
        // publish whichever ports the install config declared.
        if app_type_label == "agent" {
            if let Some(port) = service_port {
                args.push("-p".to_string());
                args.push(format!("{port}:{port}"));
            }
        } else {
            for (service_name, instance_port) in self.service_ports_config() {
                if let Some(container_port) = self
                    .install_config()
                    .service_config
                    .get(service_name.as_str())
                    .map(|config| config.inner_port)
                {
                    args.push("-p".to_string());
                    args.push(format!("{instance_port}:{container_port}"));
                }
            }
        }

        for (key, value) in env_vars.iter() {
            args.push("-e".to_string());
            args.push(format!("{key}={value}"));
        }

        if let Some(desc) = desc {
            let desc = Self::worker_desc_with_image(desc, image_id.as_str());
            for (key, value) in self.docker_runtime_labels(&desc) {
                args.push("--label".to_string());
                args.push(format!("{key}={value}"));
            }
            args.push("--label".to_string());
            args.push(format!(
                "{}={}",
                DOCKER_LABEL_EXTTOOL_VOLUME,
                exttool_volume.as_deref().unwrap_or("")
            ));
        }

        if let Some(container_param) = &self.install_config().container_param {
            if role == PackageRole::HostApp && matches!(self.config, LoaderConfig::Service(_)) {
                args.extend(buckyos_api::script_worker_options(container_param)
                    .map_err(ControlRuntItemErrors::ParserConfigError)?);
            } else {
                args.extend(split_shell_words(container_param.as_str())?);
            }
        }

        args.push(image_name.clone());

        let output = self.run_docker(&args).await?;
        ensure_run_success("docker run (worker)", &output)?;

        info!(
            "worker container {} started (image={}, app_type={})",
            container_name, image_name, app_type_label
        );
        Ok(())
    }

    async fn package_media_info(&self, role: PackageRole) -> Result<Option<MediaInfo>> {
        let pkg_id = match role {
            PackageRole::DockerImage => self
                .docker_image_desc()
                .and_then(|desc| desc.get_pkg_id_with_objid()),
            PackageRole::HostApp => self.host_script_pkg_id(),
            PackageRole::AgentPkg => self.agent_pkg_id(),
        };

        if let Some(pkg_id) = pkg_id {
            return Ok(self.try_load_pkg(pkg_id.as_str()).await);
        }

        Ok(None)
    }

    async fn revoke_rdb(&self) {
        if let LoaderConfig::Service(config) = &self.config {
            crate::app_rdb::revoke(&config.node_execution_spec.app_instance_id).await;
        }
    }

    async fn inject_rdb(&self, env: &mut HashMap<String, String>) -> Result<()> {
        if let LoaderConfig::Service(config) = &self.config {
            if !self.install_config().rdb_instances.is_empty() {
                let family = buckyos_api::app_login_session_id(&env[BUCKYOS_APP_TOKEN_ENV]);
                let endpoint = crate::app_rdb::register(config, &env["BUCKYOS_HOST_GATEWAY"], family)
                    .await
                    .map_err(|code| ControlRuntItemErrors::ExecuteError("app_rdb".into(), code.into()))?;
                env.insert(crate::app_rdb::ENV.into(), endpoint);
            }
        }
        Ok(())
    }

    async fn build_runtime_env(&self, role: PackageRole) -> Result<HashMap<String, String>> {
        let mut env_vars = HashMap::new();
        if let Some(zone_config) = std::env::var("BUCKYOS_ZONE_CONFIG").ok() {
            env_vars.insert("BUCKYOS_ZONE_CONFIG".to_string(), zone_config);
        }
        if let Some(device_doc) = std::env::var("BUCKYOS_THIS_DEVICE").ok() {
            env_vars.insert("BUCKYOS_THIS_DEVICE".to_string(), device_doc);
        }
        env_vars.insert(
            "BUCKYOS_HOST_GATEWAY".to_string(),
            runtime_host_gateway()?.to_string(),
        );
        env_vars.insert(
            BUCKYOS_KEVENT_DAEMON_ADDR_ENV.to_string(),
            format!("{}:{}", runtime_host_gateway()?, KEVENT_SERVICE_NATIVE_PORT),
        );

        if let Some(media_info) = self.package_media_info(role).await? {
            env_vars.insert(
                "app_media_info".to_string(),
                json!({
                    "pkg_id": self.media_pkg_id(role),
                    "full_path": media_info.full_path.to_string_lossy(),
                })
                .to_string(),
            );
        }

        match &self.config {
            LoaderConfig::Service(config) => {
                env_vars.insert(BUCKYOS_APP_ID_ENV.to_string(), self.app_id.clone());
                env_vars.insert(BUCKYOS_APP_DID_ENV.to_string(), self.app_did_string());
                env_vars.insert(
                    BUCKYOS_APP_INSTANCE_ID_ENV.to_string(),
                    self.app_instance_id(),
                );
                env_vars.insert(
                    BUCKYOS_OWNER_USER_ID_ENV.to_string(),
                    self.owner_user_id.clone(),
                );
                env_vars.insert(
                    BUCKYOS_DATA_DIR_ENV.to_string(),
                    self.container_app_data_dir(),
                );
                let app_config_str = serde_json::to_string(config).map_err(|error| {
                    ControlRuntItemErrors::ParserConfigError(format!(
                        "serialize app_instance_config failed: {}",
                        error
                    ))
                })?;
                env_vars.insert("app_instance_config".to_string(), app_config_str);
                env_vars.insert(
                    "BUCKYOS_NODE_SESSION_ID".to_string(),
                    process_node_session_id().to_string(),
                );
                env_vars.insert("BUCKYOS_INSTANCE_EPOCH".to_string(), new_instance_epoch());

                let runtime = get_buckyos_api_runtime().map_err(|error| {
                    ControlRuntItemErrors::ExecuteError(
                        "build_env".to_string(),
                        format!("buckyos runtime unavailable: {}", error),
                    )
                })?;
                let device_doc = runtime.device_config.as_ref().ok_or_else(|| {
                    ControlRuntItemErrors::ExecuteError(
                        "build_env".to_string(),
                        "device_config is missing".to_string(),
                    )
                })?;
                let device_private_key = runtime.device_private_key.as_ref().ok_or_else(|| {
                    ControlRuntItemErrors::ExecuteError(
                        "build_env".to_string(),
                        "device_private_key is missing".to_string(),
                    )
                })?;

                let client = runtime.get_system_config_client().await.map_err(|error| {
                    ControlRuntItemErrors::ExecuteError(
                        "authorize_start".to_string(),
                        format!("load current app authorization failed: {error}"),
                    )
                })?;
                let current_spec = check_app_runtime_session(
                    &client,
                    &config.node_execution_spec.app_instance_id,
                )
                .await
                .map_err(|error| {
                    ControlRuntItemErrors::ExecuteError(
                        "authorize_start".to_string(),
                        format!("app launch requires current authorization: {error}"),
                    )
                })?;
                validate_app_launch_config(config, &current_spec, &device_doc.name)?;
                self.check_product_admission(&client, &current_spec).await?;

                // App processes receive a device-signed LoginAssertion. Their runtime
                // exchanges it for a Verify Hub session bound to the exact AppInstance;
                // the assertion itself must never masquerade as a session token.
                let (session_token_jwt, _) = generate_service_login_assertion(
                    config.node_execution_spec.app_instance_id.owner_user_id(),
                    self.app_id.as_str(),
                    device_doc.name.as_str(),
                    device_private_key,
                )
                .map_err(|error| {
                    ControlRuntItemErrors::ExecuteError(
                        "build_env".to_string(),
                        format!("generate app login assertion failed: {}", error),
                    )
                })?;
                env_vars.insert(BUCKYOS_APP_TOKEN_ENV.to_string(), session_token_jwt);
            }
            LoaderConfig::Local(config) => {
                let local_config_str = serde_json::to_string(config).map_err(|error| {
                    ControlRuntItemErrors::ParserConfigError(format!(
                        "serialize local_app_instance_config failed: {}",
                        error
                    ))
                })?;
                env_vars.insert(
                    "local_app_instance_config".to_string(),
                    local_config_str.clone(),
                );
                env_vars.insert("loca_app_instance_config".to_string(), local_config_str);
            }
        }

        Ok(env_vars)
    }

    /// The product runs this App, and on a product bounded to one Agent this
    /// Agent holds the run slot: checked again at every start, so a spec
    /// written directly, an old task or a restarted node cannot start what
    /// the product does not run (refused as `NotSupport`).
    async fn check_product_admission(
        &self,
        client: &SystemConfigClient,
        spec: &AppServiceSpec,
    ) -> Result<()> {
        let product = self.product()?;
        // A user's own script app is the AppDoc owner's: compared with the
        // DID of the user it is installed for.
        let installer = if !product.capabilities.user_service_apps && spec.app_doc.pkg_list.script.is_some() {
            let key = format!("users/{}/doc", spec.owner_user_id);
            match client.get(&key).await {
                Ok(value) => buckyos_api::user_did_from_doc_value(&key, &value.value).ok(),
                Err(SystemConfigError::KeyNotFound(_)) => None,
                Err(error) => {
                    return Err(ControlRuntItemErrors::ExecuteError(
                        "authorize_start".to_string(),
                        format!("read the DID of {} failed: {error}", spec.owner_user_id),
                    ))
                }
            }
        } else {
            None
        };
        let admission = self.product_admission(&product, &spec.app_doc, installer.as_ref())?;
        if admission == AppAdmission::Agent && product.capabilities.max_running_agents.is_some() {
            client.invalidate_cache(AGENT_SLOT_KEY).await;
            let slot = match client.get(AGENT_SLOT_KEY).await {
                Ok(value) => Some(serde_json::from_str::<AgentSlot>(&value.value).map_err(|error| {
                    ControlRuntItemErrors::ExecuteError(
                        "authorize_start".to_string(),
                        format!("invalid {AGENT_SLOT_KEY}: {error}"),
                    )
                })?),
                Err(SystemConfigError::KeyNotFound(_)) => None,
                Err(error) => {
                    return Err(ControlRuntItemErrors::ExecuteError(
                        "authorize_start".to_string(),
                        format!("read the Agent run slot failed: {error}"),
                    ))
                }
            };
            if !slot.is_some_and(|slot| slot.holds(&self.owner_user_id, &self.app_id)) {
                return Err(ControlRuntItemErrors::NotSupport(format!(
                    "this BuckyOS edition runs one Agent and {} does not hold its run slot",
                    self.app_id
                )));
            }
        }
        Ok(())
    }

    /// `admit_app_with` for a deployed spec, refused as `NotSupport`.
    pub(crate) fn product_admission(
        &self,
        product: &ProductProfile,
        app_doc: &AppDoc,
        installer: Option<&name_lib::DID>,
    ) -> Result<AppAdmission> {
        let facts = buckyos_api::AdmissionFacts { installer, script_entry: None };
        product
            .admit_app_with(app_doc, AdmissionOrigin::Deployed, facts)
            .map_err(|denied| {
                ControlRuntItemErrors::NotSupport(format!(
                    "app {}: {denied} ({})",
                    self.app_id,
                    denied.code()
                ))
            })
    }

    fn media_pkg_id(&self, role: PackageRole) -> Option<String> {
        match role {
            PackageRole::DockerImage => self
                .docker_image_desc()
                .and_then(SubPkgDesc::get_pkg_id_with_objid),
            PackageRole::HostApp => self.host_script_pkg_id(),
            PackageRole::AgentPkg => self.agent_pkg_id(),
        }
    }

    fn find_docker_image_tar(&self, media_info: &MediaInfo) -> Option<PathBuf> {
        for candidate in docker_image_tar_candidates_for_arch(&self.app_id, self.platform.arch) {
            let path = media_info.full_path.join(candidate);
            if path.exists() {
                return Some(path);
            }
        }
        None
    }

    async fn load_docker_image_from_tar(&self, tar_path: &Path) -> Result<()> {
        let output = run_command(
            "docker",
            &[
                "load".to_string(),
                "-i".to_string(),
                tar_path.to_string_lossy().to_string(),
            ],
            None,
            None,
        )
        .await?;
        ensure_success("docker load", &output)?;
        Ok(())
    }

    async fn load_docker_image_from_layout(
        &self,
        layout_root: &Path,
        layout: &DockerImageLayout,
        image_name: &str,
    ) -> Result<()> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let archive_path = std::env::temp_dir().join(format!(
            "buckyos-docker-load-{}-{nanos}.tar",
            std::process::id()
        ));
        let tar_result = run_command(
            "tar",
            &[
                "-cf".to_string(),
                archive_path.to_string_lossy().to_string(),
                "-C".to_string(),
                layout_root.to_string_lossy().to_string(),
                ".".to_string(),
            ],
            None,
            None,
        )
        .await;
        let tar_output = match tar_result {
            Ok(output) => output,
            Err(error) => {
                let _ = tokio::fs::remove_file(archive_path.as_path()).await;
                return Err(error);
            }
        };
        if let Err(error) = ensure_success("tar docker image layout", &tar_output) {
            let _ = tokio::fs::remove_file(archive_path.as_path()).await;
            return Err(error);
        }

        let load_result = self
            .load_docker_image_from_tar(archive_path.as_path())
            .await;
        if let Err(error) = tokio::fs::remove_file(archive_path.as_path()).await {
            warn!(
                "remove temporary docker archive {} failed: {}",
                archive_path.display(),
                error
            );
        }
        load_result?;

        let mut loaded_reference = None;
        for reference in &layout.load_references {
            if self
                .docker_image_reference_exists(reference.as_str())
                .await?
            {
                loaded_reference = Some(reference.as_str());
                break;
            }
        }
        let loaded_reference = loaded_reference.ok_or_else(|| {
            ControlRuntItemErrors::ExecuteError(
                "docker load".to_string(),
                format!(
                    "docker load completed but none of the image references were available: {}",
                    layout.load_references.join(", ")
                ),
            )
        })?;
        let tag_output = run_command(
            "docker",
            &[
                "tag".to_string(),
                loaded_reference.to_string(),
                image_name.to_string(),
            ],
            None,
            None,
        )
        .await?;
        ensure_success("docker tag", &tag_output)?;
        if !self.check_docker_image_exists(image_name, None).await? {
            return Err(ControlRuntItemErrors::ExecuteError(
                "docker tag".to_string(),
                format!(
                    "docker image {} was not available after tagging",
                    image_name
                ),
            ));
        }
        Ok(())
    }

    pub(crate) async fn docker_image_is_layout_image(
        &self,
        image_name: &str,
        layout: &DockerImageLayout,
    ) -> Result<bool> {
        let output = self
            .run_docker(&[
                "image".to_string(),
                "inspect".to_string(),
                "--format={{.Id}}".to_string(),
                image_name.to_string(),
            ])
            .await?;
        if !output.status.success() {
            return Ok(false);
        }
        let image_id = output.stdout.trim();
        Ok(layout
            .image_digests
            .iter()
            .any(|digest| digest == image_id))
    }

    async fn docker_image_loaded_from_pkg(
        &self,
        image_name: &str,
        desc: &SubPkgDesc,
    ) -> Result<bool> {
        let Some(pkg_id) = desc.get_pkg_id_with_objid() else {
            return Ok(false);
        };
        let Some(media_info) = self.try_load_pkg(pkg_id.as_str()).await else {
            return Ok(false);
        };
        let Ok(Some(layout)) =
            inspect_docker_image_layout(&media_info.full_path, self.platform.arch)
        else {
            return Ok(false);
        };
        if normalize_digest(desc.docker_image_digest.as_deref())
            .map(|expected| !layout.image_digests.iter().any(|digest| digest == expected))
            .unwrap_or(false)
        {
            return Ok(false);
        }
        self.docker_image_is_layout_image(image_name, &layout).await
    }

    async fn docker_image_reference_exists(&self, image_ref: &str) -> Result<bool> {
        let runner = self.docker_command_runner.as_ref();
        if wslc::program()
            .map_err(ControlRuntItemErrors::ParserConfigError)?
            .is_some()
        {
            return docker_image_listed(runner, image_ref).await;
        }
        let output = self
            .run_docker(&[
                "image".to_string(),
                "inspect".to_string(),
                "--format={{.Id}}".to_string(),
                image_ref.to_string(),
            ])
            .await?;
        if output.status.success() {
            return Ok(!output.stdout.trim().is_empty());
        }
        if docker_image_absent(runner, image_ref).await {
            return Ok(false);
        }
        Err(ControlRuntItemErrors::ExecuteError(
            "docker image inspect".to_string(),
            format_command_failure("docker image inspect", &output),
        ))
    }

    async fn pull_docker_image(&self, image_name: &str, digest: Option<&str>) -> Result<()> {
        let repo_base = self.zone_docker_repo_base_url();
        let image_ref = match repo_base {
            Some(base) => format!("{}/{}", base.trim_end_matches('/'), image_name),
            None => image_name.to_string(),
        };
        let pull_ref = if let Some(digest) = normalize_digest(digest) {
            format!("{image_ref}@{digest}")
        } else {
            image_ref.clone()
        };

        let pull_args = vec!["pull".to_string(), pull_ref.clone()];
        let output = self.run_docker(&pull_args).await?;
        ensure_success("docker pull", &output)?;

        if pull_ref != image_name {
            let image_id_args = vec!["images".to_string(), "-q".to_string(), image_ref.clone()];
            let image_id_output = self.run_docker(&image_id_args).await?;
            ensure_success("docker images -q", &image_id_output)?;
            let image_id = image_id_output.stdout.trim();
            if !image_id.is_empty() {
                let tag_args = vec![
                    "tag".to_string(),
                    image_id.to_string(),
                    image_name.to_string(),
                ];
                let tag_output = self.run_docker(&tag_args).await?;
                ensure_success("docker tag", &tag_output)?;
            }
        }

        Ok(())
    }

    async fn check_docker_image_exists(
        &self,
        image_name: &str,
        digest: Option<&str>,
    ) -> Result<bool> {
        let args = vec![
            "images".to_string(),
            "-q".to_string(),
            image_name.to_string(),
        ];
        let images = self.run_docker(&args).await?;
        ensure_success("docker images -q", &images)?;
        if images.stdout.trim().is_empty() {
            return Ok(false);
        }

        let Some(expected_digest) = normalize_digest(digest) else {
            return Ok(true);
        };

        let repo_digest_args = vec![
            "image".to_string(),
            "inspect".to_string(),
            "--format={{json .RepoDigests}}".to_string(),
            image_name.to_string(),
        ];
        let repo_digest_output = self.run_docker(&repo_digest_args).await?;
        ensure_success("docker image inspect RepoDigests", &repo_digest_output)?;
        if let Ok(repo_digests) =
            serde_json::from_str::<Vec<String>>(repo_digest_output.stdout.trim())
        {
            if repo_digests.iter().any(|repo_digest| {
                repo_digest
                    .split_once('@')
                    .map(|(_, digest)| digest == expected_digest)
                    .unwrap_or(false)
            }) {
                return Ok(true);
            }
        }

        let id_output = self
            .run_docker(&[
                "image".to_string(),
                "inspect".to_string(),
                "--format={{.Id}}".to_string(),
                image_name.to_string(),
            ])
            .await?;
        ensure_success("docker image inspect Id", &id_output)?;
        let image_id = id_output.stdout.trim();
        if image_id == expected_digest {
            return Ok(true);
        }
        if let (Some((_, image_hash)), Some((_, expected_hash))) =
            (image_id.split_once(':'), expected_digest.split_once(':'))
        {
            return Ok(image_hash == expected_hash);
        }

        Ok(false)
    }

    async fn remove_current_docker_container(&self) -> Result<()> {
        let container_name = self.container_name();
        let output = run_command(
            "docker",
            &["rm".to_string(), "-f".to_string(), container_name.clone()],
            None,
            None,
        )
        .await?;
        if output.status.success() {
            return Ok(());
        }

        if matches!(self.has_current_docker_container_name().await, Ok(false)) {
            return Ok(());
        }

        Err(ControlRuntItemErrors::ExecuteError(
            "docker rm".to_string(),
            format_command_failure("docker rm", &output),
        ))
    }

    fn zone_docker_repo_base_url(&self) -> Option<String> {
        std::env::var("BUCKYOS_ZONE_CONFIG")
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(raw.as_str()).ok())
            .and_then(|value| {
                value
                    .get("docker_repo_base_url")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
    }

    fn declared_mounts(&self) -> Result<Vec<(String, PathBuf, &'static str, bool)>> {
        let invalid = ControlRuntItemErrors::ParserConfigError;
        let config = self.install_config();
        let data_root = get_buckyos_root_dir().join("data");
        let app_data = self.container_app_data_dir();
        let cache_root = self.app_local_cache_dir();
        let mut mounts = Vec::new();
        for (container_path, mount) in &config.data_mount_point {
            check_mount_container_path(container_path).map_err(invalid)?;
            mounts.push((
                container_path.clone(),
                zone_mount_data_path(&mount.target_path, &data_root).map_err(invalid)?,
                mount_access_to_docker(
                    &mount.access,
                    default_mount_permission(container_path, &app_data),
                ),
                true,
            ));
        }
        for (container_path, mount) in &config.local_cache_mount_point {
            check_mount_container_path(container_path).map_err(invalid)?;
            check_local_cache_mount_target(&mount.target_path).map_err(invalid)?;
            let relative = match mount.target_path.trim_matches('/') {
                "" => container_path.trim_matches('/'),
                relative => relative,
            };
            mounts.push((
                container_path.clone(),
                cache_root.join(relative),
                mount_access_to_docker(&mount.access, "rw"),
                false,
            ));
        }
        for (container_path, mount) in &config.external_mount_point {
            check_mount_container_path(container_path).map_err(invalid)?;
            mounts.push((
                container_path.clone(),
                zone_mount_data_path(&mount.target_path, &data_root).map_err(invalid)?,
                mount_access_to_docker(&mount.access, "ro"),
                true,
            ));
        }
        Ok(mounts)
    }

    fn build_volume_mounts(&self) -> Result<Vec<(String, PathBuf, &'static str)>> {
        let mut mounts = self.default_volume_mounts();
        let mut zone_mounts = HashMap::new();
        for (container_path, host_path, permission, in_zone) in self.declared_mounts()? {
            if in_zone {
                zone_mounts.insert(container_path.clone(), host_path.clone());
            }
            mounts.insert(container_path, (host_path, permission));
        }

        validate_system_config_mount()?;
        if let Some((container_path, host_path, permission)) = system_config_mount() {
            mounts.insert(container_path, (host_path, permission));
        }

        let mut result = Vec::new();
        for (container_path, (host_path, permission)) in mounts {
            let resolved_host_path = if zone_mounts.get(&container_path) == Some(&host_path) {
                prepare_zone_mount(&host_path, permission == "rw", &self.owner_user_id)?
            } else {
                check_mount_source(&host_path, &self.owner_user_id)?;
                ensure_directory(&host_path, permission == "rw")?;
                canonicalize_mount_path(host_path.as_path())
            };
            result.push((
                trim_trailing_slash(container_path.as_str()).to_string(),
                resolved_host_path,
                permission,
            ));
        }

        result.sort_by(|lhs, rhs| lhs.0.cmp(&rhs.0));
        Ok(result)
    }

    fn default_volume_mounts(&self) -> HashMap<String, (PathBuf, &'static str)> {
        HashMap::from([
            ("/tmp".to_string(), (self.app_local_cache_dir(), "rw")),
            (
                self.container_app_data_dir(),
                (self.app_data_dir(), "rw"),
            ),
        ])
    }

    fn select_agent_service_port(&self) -> u16 {
        let instance_ports = self.service_ports_config();
        if instance_ports.is_empty() {
            return DEFAULT_OPENDAN_SERVICE_PORT;
        }

        let mut seen_names = HashSet::new();
        for service_name in self.install_config().service_config.keys() {
            if !seen_names.insert(service_name.clone()) {
                continue;
            }
            if let Some(port) = instance_ports.get(service_name).copied() {
                return port;
            }
        }
        for fallback in OPENDAN_SERVICE_PORT_FALLBACK_KEYS {
            if let Some(port) = instance_ports.get(fallback).copied() {
                return port;
            }
        }

        let mut sorted_ports = instance_ports.into_iter().collect::<Vec<_>>();
        sorted_ports.sort_by(|lhs, rhs| lhs.0.cmp(&rhs.0));
        sorted_ports
            .into_iter()
            .map(|(_, port)| port)
            .next()
            .unwrap_or(DEFAULT_OPENDAN_SERVICE_PORT)
    }

    fn app_data_dir(&self) -> PathBuf {
        let home = get_buckyos_root_dir().join("data").join("home").join(&self.owner_user_id);
        if self.effective_app_type() == AppType::Agent {
            home.join("agents").join(&self.app_id)
        } else {
            home.join(".local").join("share").join(&self.app_id)
        }
    }

    fn container_app_data_dir(&self) -> String {
        let directory = if self.effective_app_type() == AppType::Agent { "agents" } else { ".local/share" };
        format!("/opt/buckyos/data/home/{}/{directory}/{}", self.owner_user_id, self.app_id)
    }

    fn app_cache_dir(&self) -> PathBuf {
        get_buckyos_root_dir()
            .join("data")
            .join("cache")
            .join(&self.owner_user_id)
            .join(&self.app_id)
    }

    fn app_local_cache_dir(&self) -> PathBuf {
        let temp_dir = if cfg!(target_os = "windows") {
            std::env::temp_dir()
        } else {
            PathBuf::from("/tmp")
        };
        temp_dir
            .join("buckyos")
            .join(&self.owner_user_id)
            .join(&self.app_id)
    }

    fn worker_log_dir(&self) -> PathBuf {
        get_buckyos_root_dir()
            .join("logs")
            .join("apps")
            .join(self.runtime_key())
    }

    /// The instance's own storage. A worker never gets the node's `storage/`
    /// itself: the named stores are there (#835).
    fn worker_storage_dir(&self) -> PathBuf {
        get_buckyos_root_dir()
            .join("storage")
            .join("apps")
            .join(self.runtime_key())
    }

    fn agent_home_access(&self) -> Option<&'static str> {
        if self.effective_app_type() != AppType::Agent {
            return None;
        }
        let permissions = match &self.config {
            LoaderConfig::Service(config) => &config.node_execution_spec.permission,
            LoaderConfig::Local(config) => &config.app_doc.permissions,
        };
        let mut access = None;
        for permission in permissions {
            if permission.scope_path != APP_PERMISSION_USER_HOME {
                continue;
            }
            let next = if permission.actions.iter().any(|action| action == "write") {
                "rw"
            } else {
                "ro"
            };
            access = Some(if access == Some("ro") { "ro" } else { next });
        }
        access
    }

    fn worker_pkg_dir(&self) -> String {
        format!("{}/{}", WORKER_CONTAINER_BIN_ROOT, self.app_id)
    }

    fn build_worker_volume_mounts(
        &self,
        pkg_source_root: &Path,
        role: PackageRole,
        agent_skills_root: Option<&Path>,
    ) -> Result<Vec<(String, PathBuf, &'static str)>> {
        // §6.1/§7.1: the worker container always has three volume groups —
        // (1) a read-only view of the upstream package at /mnt/buckyos/pkg,
        // (2) a private instance volume at /opt/buckyos/instance (for working
        //     copy, dep caches, and self-evolved state),
        // (3) external mounts for business data, logs, storage, plus the
        //     developer-declared data_mount_point / cache_mount_point pairs.
        let data_root = self.app_data_dir();
        let log_root = self.worker_log_dir();
        let storage_root = self.worker_storage_dir();
        for private_root in [&data_root, &log_root, &storage_root] {
            validate_app_private_mount(private_root)?;
        }
        ensure_directory(&data_root, true)?;
        ensure_directory(&log_root, true)?;
        ensure_directory(&storage_root, true)?;

        let app_data_container = self.container_app_data_dir();
        let instance_volume_mount = format!(
            "{}:{}:rw",
            self.instance_volume_name(),
            WORKER_CONTAINER_INSTANCE_VOLUME_ROOT
        );
        // Mounts are keyed by container-path so later entries can be overridden
        // by user declarations if they legitimately want to remap. The instance
        // volume mount uses a named volume — we encode that as a sentinel path
        // and the caller formats it separately.
        let mut mounts: HashMap<String, (PathBuf, &'static str)> = HashMap::new();
        mounts.insert(
            WORKER_CONTAINER_PKG_SOURCE_ROOT.to_string(),
            (canonicalize_mount_path(pkg_source_root), "ro"),
        );
        mounts.insert(
            WORKER_CONTAINER_LOG_ROOT.to_string(),
            (canonicalize_mount_path(log_root.as_path()), "rw"),
        );
        mounts.insert(
            WORKER_CONTAINER_STORAGE_ROOT.to_string(),
            (canonicalize_mount_path(storage_root.as_path()), "rw"),
        );
        mounts.insert(
            app_data_container.clone(),
            (canonicalize_mount_path(data_root.as_path()), "rw"),
        );

        let mut zone_mounts = HashMap::new();
        for (container_path, host_path, permission, in_zone) in self.declared_mounts()? {
            if in_zone {
                zone_mounts.insert(container_path.clone(), host_path.clone());
            }
            mounts.insert(container_path, (host_path, permission));
        }

        validate_system_config_mount()?;
        if let Some((container_path, host_path, permission)) = system_config_mount() {
            mounts.insert(container_path, (host_path, permission));
        }

        if role == PackageRole::AgentPkg {
            let home_root = get_buckyos_root_dir()
                .join("data/home")
                .join(&self.owner_user_id);
            if let Some(access) = self.agent_home_access() {
                validate_app_private_mount(&home_root)?;
                mounts.insert(
                    format!("/opt/buckyos/data/home/{}", self.owner_user_id),
                    (home_root.clone(), access),
                );
            }
            let app_data_path = Path::new(&app_data_container);
            mounts.retain(|container_path, _| {
                !Path::new(container_path).starts_with(app_data_path)
            });
            mounts.insert(app_data_container, (data_root.clone(), "rw"));
            let private_roots = [
                resolve_mount_boundary_path(&data_root)?,
                resolve_mount_boundary_path(&log_root)?,
                resolve_mount_boundary_path(&storage_root)?,
            ];
            if self.agent_home_access() != Some("rw") {
                for (_, (host_path, permission)) in mounts.iter_mut() {
                    let resolved = resolve_mount_boundary_path(host_path)?;
                    if !private_roots.iter().any(|root| resolved.starts_with(root)) {
                        *permission = "ro";
                    }
                }
            }
            let tool_root = get_buckyos_root_dir().join(BUCKYOS_TOOL_RELATIVE_DIR);
            for (container_path, host_path) in buckyos_tool_mounts(&tool_root) {
                mounts.insert(container_path, (host_path, "ro"));
            }
            if let Some(skills_root) = agent_skills_root {
                mounts.insert(
                    WORKER_CONTAINER_AGENT_SKILLS_ROOT.to_string(),
                    (skills_root.to_path_buf(), "ro"),
                );
            }
        }

        let mut result = Vec::new();
        for (container_path, (host_path, permission)) in mounts {
            if role == PackageRole::AgentPkg {
                check_mount_source(&host_path, &self.owner_user_id)?;
                let resolved = resolve_mount_boundary_path(&host_path)?;
                if !resolved.is_file() {
                    ensure_directory(&resolved, false)?;
                }
                result.push((
                    trim_trailing_slash(&container_path).to_string(),
                    resolved,
                    permission,
                ));
            } else if zone_mounts.get(&container_path) == Some(&host_path) {
                result.push((
                    trim_trailing_slash(&container_path).to_string(),
                    prepare_zone_mount(&host_path, permission == "rw", &self.owner_user_id)?,
                    permission,
                ));
            } else {
                check_mount_source(&host_path, &self.owner_user_id)?;
                if !host_path.is_file() {
                    ensure_directory(&host_path, permission == "rw")?;
                }
                result.push((
                    trim_trailing_slash(&container_path).to_string(),
                    canonicalize_mount_path(&host_path),
                    permission,
                ));
            }
        }
        result.sort_by(|lhs, rhs| lhs.0.cmp(&rhs.0));

        // Prepend the named-volume mount as a synthetic entry the caller can
        // recognise (empty host path => "this is a docker volume, format as
        // <name>:<container>:<perm>").
        // To keep the external API simple we instead return a sentinel string.
        // Callers already iterate tuples of (container, host_path, perm); we
        // expose a separate accessor for the instance-volume mount spec.
        let _ = instance_volume_mount;
        Ok(result)
    }

    /// The `-v` arguments of an app container's bind mounts. Under SELinux a
    /// container may only write `container_file_t`, and what BuckyOS creates
    /// is `usr_t` or `tmp_t` (#834, #835). So a writable folder of the Zone's
    /// data (the app's own data, the Agent's home when it may write it, a
    /// folder the user let the app write) and the instance's own logs,
    /// storage and local cache take Docker's shared label (`z`). Docker
    /// relabels them on every start, which also covers a retry and a backup
    /// restored onto this node. The label is shared (not `Z`) because several
    /// apps may mount the same folder. Read-only mounts are left as they are
    /// (containers can read `usr_t`), and so is a Zone folder linked from
    /// outside `data`: its labels are the user's, and when the container
    /// cannot write it the deploy log names the mount.
    fn bind_volumes(
        &self,
        mounts: &[(String, PathBuf, &'static str)],
        selinux: bool,
    ) -> Result<Vec<String>> {
        let mut shared_label_roots = Vec::new();
        if selinux {
            for root in [
                get_buckyos_root_dir().join("data"),
                self.worker_log_dir(),
                self.worker_storage_dir(),
                self.app_local_cache_dir(),
            ] {
                shared_label_roots.push(resolve_mount_boundary_path(&root)?);
            }
        }
        mounts
            .iter()
            .map(|(container_path, host_path, permission)| {
                let labelled = shared_label_roots.iter().any(|root| host_path.starts_with(root));
                if selinux && *permission == "rw" && !labelled {
                    let current = selinux_type(host_path);
                    if current.as_deref() != Some(CONTAINER_FILE_TYPE) {
                        warn!(
                            "{}: {} is mounted read-write at {}, but under SELinux the container can write it only if it is {}; it is {}. BuckyOS does not relabel folders outside the Zone's data",
                            self.app_id,
                            host_path.display(),
                            container_path,
                            CONTAINER_FILE_TYPE,
                            current.as_deref().unwrap_or("unlabelled")
                        );
                    }
                }
                let mode = if *permission == "rw" && labelled {
                    "rw,z"
                } else {
                    permission
                };
                Ok(format!(
                    "{}:{}:{}",
                    bind_mount_source(host_path)?,
                    container_path,
                    mode
                ))
            })
            .collect()
    }

    /// Canonical name of the per-app instance volume (§6.1). In safe mode
    /// (§7.5) we use a disposable volume so the real one can be inspected by
    /// the user afterwards.
    fn instance_volume_name(&self) -> String {
        if self.safe_mode {
            let timestamp = buckyos_get_unix_timestamp();
            format!("buckyos-instance-{}-safe-{}", self.runtime_key(), timestamp)
        } else {
            format!("buckyos-instance-{}", self.runtime_key())
        }
    }

    fn paios_root(&self) -> PathBuf {
        self.paios_root_override
            .clone()
            .unwrap_or_else(get_buckyos_root_dir)
    }

    fn paios_image(&self, kind: PaiosImageKind) -> Result<Option<ResolvedImage>> {
        if kind == PaiosImageKind::Aios {
            if let Some(repo) = &self.worker_image_repo_override {
                return Ok(Some(paios_images::local_image(
                    kind,
                    self.platform.arch,
                    repo.as_str(),
                )));
            }
        }
        paios_images::resolve(kind, self.platform.arch, self.paios_root().as_path())
            .map_err(|error| ControlRuntItemErrors::ExecuteError("paios_images".to_string(), error))
    }

    /// The unified Worker Image (paios/aios) hosting Agent and HostScript apps
    /// (paios容器需求.md §6.3, §8): pinned by bin/paios-images/ in release
    /// packages, `<repo>:latest-<arch>` otherwise.
    fn worker_image(&self) -> Result<ResolvedImage> {
        self.paios_image(PaiosImageKind::Aios)?.ok_or_else(|| {
            ControlRuntItemErrors::ExecuteError(
                "paios_images".to_string(),
                "no worker (aios) image is configured".to_string(),
            )
        })
    }

    #[cfg(test)]
    fn worker_image_name(&self) -> Result<String> {
        Ok(self.worker_image()?.reference)
    }

    fn paios_docker(&self) -> PaiosDocker<'_> {
        PaiosDocker::new(self.docker_command_runner.as_ref())
    }

    async fn prepare_worker_image(&self) -> Result<String> {
        let image = self.worker_image()?;
        self.paios_docker().ensure_image(&image).await
    }

    /// Seed the shared ExtTool volume (paios/exttool) of this node. Returns
    /// the volume, or `None` when ExtTool is unavailable and workers start
    /// without it (logged as an error).
    pub(crate) async fn prepare_exttool_volume(&self) -> Result<Option<String>> {
        let worker = self.worker_image()?;
        let exttool = self.paios_image(PaiosImageKind::Exttool)?;
        let volume = self
            .paios_docker()
            .prepare_exttool(exttool.as_ref(), worker.reference.as_str())
            .await?;
        // A script app starts on what the volume has: give the seed its moment. Never a reason not to start.
        crate::ext_tools::wait_first_seed(Duration::from_secs(120)).await;
        Ok(volume)
    }

    /// Worker image id + ExtTool volume for a new worker container.
    async fn worker_runtime(&self) -> Result<(ResolvedImage, String, Option<String>)> {
        let image = self.worker_image()?;
        let docker = self.paios_docker();
        let image_id = docker.ensure_image(&image).await?;
        let exttool = self.paios_image(PaiosImageKind::Exttool)?;
        let expectation = docker.worker_expectation(&image, exttool.as_ref()).await?;
        Ok((image, image_id, expectation.exttool_volume))
    }

    fn worker_desc_with_image(desc: &SubPkgDesc, image_id: &str) -> SubPkgDesc {
        let mut desc = desc.clone();
        desc.docker_image_digest = Some(image_id.to_string());
        desc
    }

    async fn run_docker(&self, args: &[String]) -> Result<CommandOutput> {
        run_docker_with(self.docker_command_runner.as_ref(), args).await
    }

    async fn build_worker_runtime_env(
        &self,
        role: PackageRole,
        app_type_label: &str,
        service_port: Option<u16>,
        with_agent_skills: bool,
    ) -> Result<HashMap<String, String>> {
        let mut env_vars = self.build_runtime_env(role).await?;
        if role == PackageRole::AgentPkg {
            env_vars.extend(agent_worker_env(with_agent_skills)?);
        }
        let worker_pkg_dir = self.worker_pkg_dir();

        // §9 env contract.
        env_vars.insert(BUCKYOS_APP_ID_ENV.to_string(), self.app_id.clone());
        env_vars.insert(BUCKYOS_APP_DID_ENV.to_string(), self.app_did_string());
        env_vars.insert(
            BUCKYOS_APP_INSTANCE_ID_ENV.to_string(),
            self.app_instance_id(),
        );
        env_vars.insert("BUCKYOS_APP_TYPE".to_string(), app_type_label.to_string());
        env_vars.insert(
            BUCKYOS_OWNER_USER_ID_ENV.to_string(),
            self.owner_user_id.clone(),
        );
        env_vars.insert(
            BUCKYOS_DATA_DIR_ENV.to_string(),
            self.container_app_data_dir(),
        );
        env_vars.insert(
            "BUCKYOS_LOG_DIR".to_string(),
            WORKER_CONTAINER_LOG_ROOT.to_string(),
        );
        env_vars.insert(
            "BUCKYOS_STORAGE_DIR".to_string(),
            WORKER_CONTAINER_STORAGE_ROOT.to_string(),
        );
        env_vars.insert(
            "BUCKYOS_PKG_SOURCE_DIR".to_string(),
            WORKER_CONTAINER_PKG_SOURCE_ROOT.to_string(),
        );
        env_vars.insert("BUCKYOS_PKG_DIR".to_string(), worker_pkg_dir.clone());
        env_vars.insert(
            "BUCKYOS_INSTANCE_VOLUME".to_string(),
            WORKER_CONTAINER_INSTANCE_VOLUME_ROOT.to_string(),
        );
        env_vars.insert(
            "BUCKYOS_EXTTOOL_DIR".to_string(),
            WORKER_CONTAINER_EXTTOOL_ROOT.to_string(),
        );
        env_vars.insert(
            "BUCKYOS_SAFE_MODE".to_string(),
            if self.safe_mode {
                "1".to_string()
            } else {
                "0".to_string()
            },
        );
        if let Some(port) = service_port {
            env_vars.insert("BUCKYOS_SERVICE_PORT".to_string(), port.to_string());
        }
        // The app sees itself at BUCKYOS_PKG_DIR, not at the host media path.
        if let Some(media_info) = env_vars.get("app_media_info").cloned() {
            if let Ok(mut value) = serde_json::from_str::<Value>(media_info.as_str()) {
                if let Some(object) = value.as_object_mut() {
                    object.insert("full_path".to_string(), Value::String(worker_pkg_dir));
                    env_vars.insert("app_media_info".to_string(), value.to_string());
                }
            }
        }

        Ok(env_vars)
    }

    fn docker_runtime_labels(&self, desc: &SubPkgDesc) -> Vec<(String, String)> {
        let mut labels = vec![
            (DOCKER_LABEL_APP_ID.to_string(), self.app_id.clone()),
            (DOCKER_LABEL_APP_DID.to_string(), self.app_did_string()),
            (
                DOCKER_LABEL_APP_INSTANCE_ID.to_string(),
                self.app_instance_id(),
            ),
            (
                DOCKER_LABEL_OWNER_USER_ID.to_string(),
                self.owner_user_id.clone(),
            ),
            (DOCKER_LABEL_RUNTIME_KEY.to_string(), self.runtime_key()),
            (DOCKER_LABEL_PKG_ID.to_string(), desc.pkg_id.clone()),
        ];
        if let Some(pkg_objid) = desc.pkg_objid.as_ref() {
            labels.push((DOCKER_LABEL_PKG_OBJID.to_string(), pkg_objid.to_string()));
        }
        if let Some(digest) = normalize_digest(desc.docker_image_digest.as_deref()) {
            labels.push((DOCKER_LABEL_IMAGE_DIGEST.to_string(), digest.to_string()));
        }
        if let Some(deployment) = self.deployment() {
            labels.push((
                DOCKER_LABEL_APP_DOC_OBJECT_ID.to_string(),
                deployment.app_doc_object_id.to_string(),
            ));
            labels.push((
                DOCKER_LABEL_SPEC_GENERATION.to_string(),
                deployment.spec_generation.to_string(),
            ));
        }
        labels
    }

    async fn has_current_docker_container_name(&self) -> Result<bool> {
        let container_name = self.container_name();
        let output = self
            .run_docker(&[
                "container".to_string(),
                "ls".to_string(),
                "-a".to_string(),
                "--format".to_string(),
                "{{.Names}}".to_string(),
                "--filter".to_string(),
                format!("name={container_name}"),
            ])
            .await?;
        ensure_success("docker container ls -a", &output)?;
        Ok(container_list_contains_name(
            output.stdout.as_str(),
            container_name.as_str(),
        ))
    }

    async fn inspect_current_docker_container(&self) -> Result<Option<DockerContainerRuntime>> {
        let container_name = self.container_name();
        let inspect_output = self
            .run_docker(&[
                "container".to_string(),
                "inspect".to_string(),
                "--format={{json .}}".to_string(),
                container_name.clone(),
            ])
            .await?;
        if !inspect_output.status.success() {
            if matches!(self.has_current_docker_container_name().await, Ok(false)) {
                return Ok(None);
            }
            return Err(ControlRuntItemErrors::ExecuteError(
                "docker container inspect".to_string(),
                format_command_failure("docker container inspect", &inspect_output),
            ));
        }

        let inspect_doc = parse_docker_container_inspect(inspect_output.stdout.trim())?;
        let health = docker_deployment_health(&inspect_doc.state);
        let image_id = inspect_doc.image.as_deref().and_then(trim_to_option);
        Ok(Some(DockerContainerRuntime {
            container_id: inspect_doc.id,
            running: inspect_doc.state.running,
            health,
            identity: DockerRuntimeIdentity {
                image_id,
                repo_digests: Vec::new(),
                labels: inspect_doc.config.labels.unwrap_or_default(),
            },
        }))
    }

    async fn inspect_docker_image_repo_digests(&self, image_ref: &str) -> Result<Vec<String>> {
        let output = self
            .run_docker(&[
                "image".to_string(),
                "inspect".to_string(),
                "--format={{json .RepoDigests}}".to_string(),
                image_ref.to_string(),
            ])
            .await?;
        if !output.status.success()
            && docker_image_absent(self.docker_command_runner.as_ref(), image_ref).await
        {
            return Ok(Vec::new());
        }
        ensure_success("docker image inspect RepoDigests", &output)?;
        let raw = output.stdout.trim();
        if raw.is_empty() || raw == "null" {
            return Ok(Vec::new());
        }
        serde_json::from_str::<Vec<String>>(raw).map_err(|error| {
            ControlRuntItemErrors::ExecuteError(
                "docker image inspect RepoDigests".to_string(),
                format!("parse docker repo digests failed: {}", error),
            )
        })
    }

    async fn ensure_pkg_meta_indexed(&self, env: &PackageEnv, pkg_id: &str) -> Result<()> {
        let package_id = PackageId::parse(pkg_id).map_err(|error| {
            ControlRuntItemErrors::ExecuteError(
                "index_pkg_meta".to_string(),
                format!("parse pkg id {} failed: {}", pkg_id, error),
            )
        })?;
        let Some(meta_obj_id_str) = package_id.objid.as_deref() else {
            return Ok(());
        };
        if env.get_pkg_meta(pkg_id).await.is_ok() {
            return Ok(());
        }

        let runtime = get_buckyos_api_runtime().map_err(|error| {
            ControlRuntItemErrors::ExecuteError(
                "index_pkg_meta".to_string(),
                format!(
                    "buckyos runtime unavailable when indexing {}: {}",
                    pkg_id, error
                ),
            )
        })?;
        let store_mgr = runtime.get_local_named_store().await.map_err(|error| {
            ControlRuntItemErrors::ExecuteError(
                "index_pkg_meta".to_string(),
                format!("get named store for {} failed: {}", pkg_id, error),
            )
        })?;
        let meta_obj_id = ObjId::new(meta_obj_id_str).map_err(|error| {
            ControlRuntItemErrors::ExecuteError(
                "index_pkg_meta".to_string(),
                format!("parse pkg objid {} failed: {}", meta_obj_id_str, error),
            )
        })?;
        let pkg_meta_str = store_mgr.get_object(&meta_obj_id).await.map_err(|error| {
            ControlRuntItemErrors::ExecuteError(
                "index_pkg_meta".to_string(),
                format!(
                    "load pkg meta {} from named store failed: {}",
                    meta_obj_id, error
                ),
            )
        })?;
        let meta_obj_id_string = meta_obj_id.to_string();
        let pkg_meta = parse_package_meta_from_store(meta_obj_id_string.as_str(), &pkg_meta_str)?;
        let (actual_meta_obj_id, _) = pkg_meta.gen_obj_id();
        if actual_meta_obj_id != meta_obj_id {
            return Err(ControlRuntItemErrors::ExecuteError(
                "index_pkg_meta".to_string(),
                format!(
                    "pkg meta `{}` body hashes to `{}`",
                    meta_obj_id, actual_meta_obj_id
                ),
            ));
        }
        let expected_pkg_name = expected_env_pkg_name(env, &package_id);
        if pkg_meta.name != expected_pkg_name {
            // meta 是内容寻址对象：改名会使重算 ObjId 与引用不符，env 的
            // 完整性校验必然拒绝（旧的静默改名路径不可能成功）。发布侧必须
            // 使用带 env 前缀或含 `.` 的 pkg 名。
            return Err(ControlRuntItemErrors::ExecuteError(
                "index_pkg_meta".to_string(),
                format!(
                    "pkg meta name `{}` does not match env expectation `{}`; \
                     content-addressed metas can not be renamed — publish sub \
                     packages with env-prefixed or dotted pkg names",
                    pkg_meta.name, expected_pkg_name
                ),
            ));
        }
        env.set_pkg_meta_to_index_db(meta_obj_id_string.as_str(), &pkg_meta)
            .await
            .map_err(|error| {
                ControlRuntItemErrors::ExecuteError(
                    "index_pkg_meta".to_string(),
                    format!(
                        "insert pkg meta {} into env db failed: {}",
                        meta_obj_id, error
                    ),
                )
            })?;
        info!("indexed pkg meta {} for app {}", pkg_id, self.app_id);
        Ok(())
    }

    #[cfg(test)]
    fn preview_docker_deploy(&self) -> Result<Vec<CommandSpec>> {
        let desc = self
            .docker_image_desc()
            .ok_or_else(|| self.pkg_not_found("docker image"))?;
        let image_name = desc.docker_image_name.clone().ok_or_else(|| {
            ControlRuntItemErrors::ParserConfigError(format!(
                "docker_image_name is missing for app {}",
                self.app_id
            ))
        })?;

        let mut commands = Vec::new();
        if let Some(pkg_id) = desc.get_pkg_id_with_objid() {
            commands.push(CommandSpec::new("pkg-install", [pkg_id]));
            commands.push(CommandSpec::new(
                "docker",
                vec![
                    "load".to_string(),
                    "-i".to_string(),
                    format!(
                        "<pkg_media>/{}",
                        docker_image_tar_candidates_for_arch(&self.app_id, self.platform.arch)[0]
                    ),
                ],
            ));
        }
        commands.push(CommandSpec::new(
            "docker",
            vec![
                "pull".to_string(),
                self.preview_docker_pull_ref(image_name.as_str(), desc),
            ],
        ));
        Ok(commands)
    }

    #[cfg(test)]
    fn preview_docker_start(&self) -> Result<Vec<CommandSpec>> {
        let desc = self
            .docker_image_desc()
            .ok_or_else(|| self.pkg_not_found("docker image"))?;
        let image_name = desc.docker_image_name.clone().ok_or_else(|| {
            ControlRuntItemErrors::ParserConfigError(format!(
                "docker_image_name is missing for app {}",
                self.app_id
            ))
        })?;

        let mut docker_run_args = vec![
            "run".to_string(),
            "--rm".to_string(),
            "-d".to_string(),
            "--name".to_string(),
            self.container_name(),
        ];
        append_host_gateway_run_args(&mut docker_run_args);

        let mut service_ports = self.service_ports_config().into_iter().collect::<Vec<_>>();
        service_ports.sort_by(|lhs, rhs| lhs.0.cmp(&rhs.0));
        for (service_name, instance_port) in service_ports {
            let container_port = self
                .install_config()
                .service_config
                .get(service_name.as_str())
                .map(|config| config.inner_port)
                .ok_or_else(|| {
                    ControlRuntItemErrors::ParserConfigError(format!(
                        "service {} port mapping missing in app_doc for {}",
                        service_name, self.app_id
                    ))
                })?;
            docker_run_args.push("-p".to_string());
            docker_run_args.push(format!("{instance_port}:{container_port}"));
        }

        if let Some((container_path, host_path, permission)) = system_config_mount() {
            docker_run_args.push("-v".to_string());
            docker_run_args.push(format!(
                "{}:{container_path}:{permission}",
                host_path.display()
            ));
        }

        for env_key in self.preview_env_keys(PackageRole::DockerImage) {
            docker_run_args.push("-e".to_string());
            docker_run_args.push(format!("{env_key}=<value>"));
        }

        for (key, value) in self.docker_runtime_labels(desc) {
            docker_run_args.push("--label".to_string());
            docker_run_args.push(format!("{key}={value}"));
        }

        docker_run_args.push(image_name);

        Ok(vec![
            CommandSpec::new("docker", ["rm", "-f", self.container_name().as_str()]),
            CommandSpec::new("docker", docker_run_args),
        ])
    }

    #[cfg(test)]
    fn preview_docker_status(&self) -> Vec<CommandSpec> {
        let filter = format!("name=^{}$", self.container_name());
        let image_name = self
            .docker_image_desc()
            .and_then(|desc| desc.docker_image_name.clone())
            .unwrap_or_else(|| "<missing-image>".to_string());
        vec![
            CommandSpec::new("docker", ["ps", "-q", "-f", filter.as_str()]),
            CommandSpec::new("docker", ["ps", "-aq", "-f", filter.as_str()]),
            CommandSpec::new("docker", ["images", "-q", image_name.as_str()]),
        ]
    }

    #[cfg(test)]
    fn preview_host_script_deploy(&self) -> Result<Vec<CommandSpec>> {
        let pkg_id = self
            .host_script_pkg_id()
            .ok_or_else(|| self.pkg_not_found("script or host app package"))?;
        let mut commands = vec![CommandSpec::new("pkg-install", [pkg_id])];
        commands.extend(self.preview_paios_images()?);
        Ok(commands)
    }

    #[cfg(test)]
    fn preview_host_script_start(&self) -> Result<Vec<CommandSpec>> {
        self.preview_worker_start("script", self.script_inner_port(), self.host_script_desc())
    }

    #[cfg(test)]
    fn preview_host_script_status(&self) -> Result<Vec<CommandSpec>> {
        self.preview_worker_status()
    }

    #[cfg(test)]
    fn preview_agent_deploy(&self) -> Result<Vec<CommandSpec>> {
        let pkg_id = self
            .agent_pkg_id()
            .ok_or_else(|| self.pkg_not_found("agent package"))?;
        let mut commands = vec![CommandSpec::new("pkg-install", [pkg_id])];
        if let Some(skills_pkg_id) = self.agent_skills_pkg_id() {
            commands.push(CommandSpec::new("pkg-install", [skills_pkg_id]));
        }
        commands.extend(self.preview_paios_images()?);
        Ok(commands)
    }

    /// Worker + ExtTool preparation without pulling: pinned images load from
    /// their tarball when missing, local images must exist; the ExtTool volume
    /// is seeded once per ExtTool image id.
    #[cfg(test)]
    fn preview_paios_images(&self) -> Result<Vec<CommandSpec>> {
        let ensure = |image: &ResolvedImage| match image.pinned.as_ref() {
            Some(pinned) => CommandSpec::new(
                "docker",
                ["load", "-i", pinned.tar_path.to_string_lossy().as_ref()],
            ),
            None => CommandSpec::new(
                "docker",
                [
                    "image",
                    "inspect",
                    "--format={{json .}}",
                    image.reference.as_str(),
                ],
            ),
        };
        let mut commands = vec![ensure(&self.worker_image()?)];
        if let Some(exttool) = self.paios_image(PaiosImageKind::Exttool)? {
            let volume = self.preview_exttool_volume(&exttool);
            commands.push(ensure(&exttool));
            commands.push(CommandSpec::new(
                "docker",
                ["volume", "create", volume.as_str()],
            ));
            commands.push(CommandSpec::new(
                "docker",
                [
                    "run".to_string(),
                    "--rm".to_string(),
                    "-v".to_string(),
                    format!("{volume}:{}", paios_images::TOOLS_SEED_TARGET),
                    "--entrypoint".to_string(),
                    "/bin/sh".to_string(),
                    exttool.reference.clone(),
                    "-c".to_string(),
                    format!(
                        "cp -a {WORKER_CONTAINER_EXTTOOL_ROOT}/. {seed}/ && touch {seed}/{marker}",
                        seed = paios_images::TOOLS_SEED_TARGET,
                        marker = paios_images::TOOLS_VOLUME_MARKER
                    ),
                ],
            ));
        }
        Ok(commands)
    }

    #[cfg(test)]
    fn preview_exttool_volume(&self, _exttool: &ResolvedImage) -> String {
        paios_images::TOOLS_VOLUME.to_string()
    }

    #[cfg(test)]
    fn preview_agent_start(&self) -> Result<Vec<CommandSpec>> {
        let service_port = self.select_agent_service_port();
        self.preview_worker_start("agent", Some(service_port), self.agent_desc())
    }

    #[cfg(test)]
    fn preview_agent_stop(&self) -> CommandSpec {
        CommandSpec::new("docker", ["rm", "-f", self.container_name().as_str()])
    }

    #[cfg(test)]
    fn preview_agent_status(&self) -> Result<Vec<CommandSpec>> {
        self.preview_worker_status()
    }

    #[cfg(test)]
    fn preview_worker_start(
        &self,
        app_type_label: &str,
        service_port: Option<u16>,
        desc: Option<&SubPkgDesc>,
    ) -> Result<Vec<CommandSpec>> {
        let image_name = self.worker_image_name()?;
        let instance_volume = self.instance_volume_name();
        let mut docker_run_args = vec![
            "run".to_string(),
            "--rm".to_string(),
            "-d".to_string(),
            "--name".to_string(),
            self.container_name(),
        ];
        append_host_gateway_run_args(&mut docker_run_args);

        docker_run_args.push("-v".to_string());
        docker_run_args.push(format!(
            "{}:{}:rw",
            instance_volume, WORKER_CONTAINER_INSTANCE_VOLUME_ROOT
        ));
        if let Some(exttool) = self.paios_image(PaiosImageKind::Exttool)? {
            docker_run_args.push("-v".to_string());
            docker_run_args.push(format!(
                "{}:{}:ro",
                self.preview_exttool_volume(&exttool),
                WORKER_CONTAINER_EXTTOOL_ROOT
            ));
        }
        docker_run_args.push("-v".to_string());
        docker_run_args.push(format!("<app_pkg>:{}:ro", WORKER_CONTAINER_PKG_SOURCE_ROOT));
        docker_run_args.push("-v".to_string());
        docker_run_args.push(format!("<app_logs>:{}:rw", WORKER_CONTAINER_LOG_ROOT));
        docker_run_args.push("-v".to_string());
        docker_run_args.push(format!(
            "<app_storage>:{}:rw",
            WORKER_CONTAINER_STORAGE_ROOT
        ));
        docker_run_args.push("-v".to_string());
        docker_run_args.push(format!(
            "<app_data>:{}:rw",
            self.container_app_data_dir()
        ));
        if let Some((container_path, host_path, permission)) = system_config_mount() {
            docker_run_args.push("-v".to_string());
            docker_run_args.push(format!(
                "{}:{container_path}:{permission}",
                host_path.display()
            ));
        }
        let with_agent_skills = app_type_label == "agent" && self.agent_skills_pkg_id().is_some();
        if app_type_label == "agent" {
            for entry in BUCKYOS_TOOL_MOUNT_ENTRIES {
                docker_run_args.push("-v".to_string());
                docker_run_args.push(format!(
                    "<buckyos_tool>/{entry}:{WORKER_CONTAINER_BUCKYOS_TOOL_ROOT}/{entry}:ro"
                ));
            }
            if with_agent_skills {
                docker_run_args.push("-v".to_string());
                docker_run_args.push(format!(
                    "<agent_skills_pkg>:{WORKER_CONTAINER_AGENT_SKILLS_ROOT}:ro"
                ));
            }
            if let Some(port) = service_port {
                docker_run_args.push("-p".to_string());
                docker_run_args.push(format!("{port}:{port}"));
            }
        }

        let package_role = if app_type_label == "agent" {
            PackageRole::AgentPkg
        } else {
            PackageRole::HostApp
        };
        for env_key in self.preview_env_keys(package_role) {
            docker_run_args.push("-e".to_string());
            docker_run_args.push(format!("{env_key}=<value>"));
        }
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!("BUCKYOS_APP_ID={}", self.app_id));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!("BUCKYOS_APP_DID={}", self.app_did_string()));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!(
            "BUCKYOS_APP_INSTANCE_ID={}",
            self.app_instance_id()
        ));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!("BUCKYOS_APP_TYPE={}", app_type_label));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!("BUCKYOS_OWNER_USER_ID={}", self.owner_user_id));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!(
            "BUCKYOS_DATA_DIR={}",
            self.container_app_data_dir()
        ));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!("BUCKYOS_LOG_DIR={}", WORKER_CONTAINER_LOG_ROOT));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!(
            "BUCKYOS_STORAGE_DIR={}",
            WORKER_CONTAINER_STORAGE_ROOT
        ));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!(
            "BUCKYOS_PKG_SOURCE_DIR={}",
            WORKER_CONTAINER_PKG_SOURCE_ROOT
        ));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!("BUCKYOS_PKG_DIR={}", self.worker_pkg_dir()));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!(
            "BUCKYOS_INSTANCE_VOLUME={}",
            WORKER_CONTAINER_INSTANCE_VOLUME_ROOT
        ));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!(
            "BUCKYOS_EXTTOOL_DIR={}",
            WORKER_CONTAINER_EXTTOOL_ROOT
        ));
        docker_run_args.push("-e".to_string());
        docker_run_args.push(format!(
            "BUCKYOS_SAFE_MODE={}",
            if self.safe_mode { 1 } else { 0 }
        ));
        if let Some(port) = service_port {
            docker_run_args.push("-e".to_string());
            docker_run_args.push(format!("BUCKYOS_SERVICE_PORT={port}"));
        }
        if package_role == PackageRole::AgentPkg {
            for (key, value) in agent_worker_env(with_agent_skills)? {
                docker_run_args.push("-e".to_string());
                docker_run_args.push(format!("{key}={value}"));
            }
        }
        if let Some(desc) = desc {
            for (key, value) in self.docker_runtime_labels(desc) {
                docker_run_args.push("--label".to_string());
                docker_run_args.push(format!("{key}={value}"));
            }
        }

        docker_run_args.push(image_name);

        Ok(vec![
            CommandSpec::new("docker", ["rm", "-f", self.container_name().as_str()]),
            CommandSpec::new("docker", docker_run_args),
        ])
    }

    #[cfg(test)]
    fn preview_worker_status(&self) -> Result<Vec<CommandSpec>> {
        let filter = format!("name=^{}$", self.container_name());
        Ok(vec![
            CommandSpec::new("docker", ["ps", "-q", "-f", filter.as_str()]),
            CommandSpec::new("docker", ["ps", "-aq", "-f", filter.as_str()]),
            CommandSpec::new(
                "docker",
                ["images", "-q", self.worker_image_name()?.as_str()],
            ),
        ])
    }

    #[cfg(test)]
    fn preview_env_keys(&self, role: PackageRole) -> Vec<String> {
        let mut keys = vec![
            "BUCKYOS_ZONE_CONFIG".to_string(),
            "BUCKYOS_THIS_DEVICE".to_string(),
            "BUCKYOS_HOST_GATEWAY".to_string(),
            BUCKYOS_KEVENT_DAEMON_ADDR_ENV.to_string(),
        ];
        if self.media_pkg_id(role).is_some() {
            keys.push("app_media_info".to_string());
        }

        match &self.config {
            LoaderConfig::Service(_) => {
                keys.push("app_instance_config".to_string());
                keys.push(BUCKYOS_APP_TOKEN_ENV.to_string());
                if role == PackageRole::HostApp && !self.install_config().rdb_instances.is_empty() {
                    keys.push(crate::app_rdb::ENV.to_string());
                }
            }
            LoaderConfig::Local(_) => {
                keys.push("local_app_instance_config".to_string());
                keys.push("loca_app_instance_config".to_string());
            }
        }
        keys
    }

    #[cfg(test)]
    fn preview_docker_pull_ref(&self, image_name: &str, desc: &SubPkgDesc) -> String {
        let image_ref = match self.zone_docker_repo_base_url() {
            Some(base) => format!("{}/{}", base.trim_end_matches('/'), image_name),
            None => image_name.to_string(),
        };
        if let Some(digest) = normalize_digest(desc.docker_image_digest.as_deref()) {
            format!("{image_ref}@{digest}")
        } else {
            image_ref
        }
    }
}

#[cfg(test)]
impl AppLoader {

    pub(crate) fn test_default_tmp_mount(&self) -> (PathBuf, &'static str) {
        self.default_volume_mounts().remove("/tmp").unwrap()
    }

    /// Start `program args` as this instance's native Agent Service process
    /// (records it like `start_native_agent` does).
    pub(crate) fn test_spawn_native_agent(&self, args: &[String], cwd: &Path) -> Result<()> {
        self.native_process()
            .spawn(
                &self.native_agent_program(),
                args,
                &HashMap::new(),
                cwd,
                &cwd.join("native.log"),
                &self.deployment_key(),
                BTreeMap::from([(AGENT_SERVICE_NAME.to_string(), 4060)]),
            )
            .map(|_| ())
    }

    /// The entry `start` runs for a user's own script app installed at
    /// `package_root`, or the refusal code and message.
    pub(crate) fn test_own_script_entry(&self, package_root: &Path) -> std::result::Result<String, (&'static str, String)> {
        self.own_script_entry(package_root)
    }

    pub(crate) fn test_running_native_agent_pid(&self) -> Option<i32> {
        self.native_process().running().map(|r| r.pid)
    }

    pub(crate) async fn test_stop_native_agent(&self) -> Result<()> {
        self.native_process().stop().await
    }

    pub(crate) fn test_agent_volume_mounts(
        &self,
        pkg_root: &Path,
    ) -> Result<Vec<(String, PathBuf, &'static str)>> {
        self.build_worker_volume_mounts(pkg_root, PackageRole::AgentPkg, None)
    }

    pub(crate) fn test_bind_volumes(
        &self,
        mounts: &[(String, PathBuf, &'static str)],
        selinux: bool,
    ) -> Result<Vec<String>> {
        self.bind_volumes(mounts, selinux)
    }

    pub(crate) fn test_docker_volume_mounts(&self) -> Result<Vec<(String, PathBuf, &'static str)>> {
        self.build_volume_mounts()
    }

    pub(crate) fn test_worker_volume_mounts(
        &self,
        pkg_root: &Path,
        agent: bool,
    ) -> Result<Vec<(String, PathBuf, &'static str)>> {
        let role = if agent {
            PackageRole::AgentPkg
        } else {
            PackageRole::HostApp
        };
        self.build_worker_volume_mounts(pkg_root, role, None)
    }

    pub(crate) fn with_docker_command_runner(mut self, runner: DockerCommandRunner) -> Self {
        self.docker_command_runner = Some(runner);
        self
    }
}

/// What the other App instances on this node still use, so removing one App leaves it alone.
#[derive(Debug, Default)]
pub(crate) struct NodePackageUse {
    package_meta_ids: HashSet<String>,
    package_names: HashSet<String>,
    docker_images: HashSet<String>,
}

impl NodePackageUse {
    /// The packages and images of every instance on this node but `removed` and the ones being removed too.
    pub(crate) fn of_others<'a>(
        configs: impl IntoIterator<Item = &'a AppServiceInstanceConfig>,
        removed: &buckyos_api::AppInstanceId,
    ) -> Self {
        let mut used = Self::default();
        for config in configs {
            if config.node_execution_spec.app_instance_id == *removed || config.removal.is_some() {
                continue;
            }
            for desc in config.node_execution_spec.packages.values() {
                if let Some(meta_id) = &desc.pkg_objid {
                    used.package_meta_ids.insert(meta_id.to_string());
                }
                if let Ok(pkg_id) = PackageId::parse(&desc.pkg_id) {
                    used.package_names.insert(pkg_id.name);
                }
                if let Some(image) = &desc.docker_image_name {
                    used.docker_images.insert(image.clone());
                }
            }
        }
        used
    }
}

/// Removes a file, a directory tree or a link; `Ok(false)` when nothing was there.
fn remove_path(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path).map(|_| true),
        Ok(_) => fs::remove_file(path).map(|_| true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

impl AppLoader {
    fn removal_marker_path(&self) -> PathBuf {
        get_buckyos_root_dir()
            .join("local")
            .join("node_daemon")
            .join("app_removals")
            .join(format!("{}.json", self.runtime_key()))
    }

    /// This node already carried out the removal of `task_id`.
    pub(crate) fn removal_done(&self, task_id: &str) -> bool {
        fs::read_to_string(self.removal_marker_path())
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|value| value.get("task_id").and_then(Value::as_str).map(str::to_string))
            .as_deref()
            == Some(task_id)
    }

    pub(crate) fn mark_removal_done(&self, task_id: &str) {
        let path = self.removal_marker_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(error) = fs::write(&path, json!({"task_id": task_id}).to_string()) {
            warn!("record removal of {} failed: {error}", self.app_id);
        }
    }

    /// M4: what an uninstalled App leaves on this node, removed after its instance stopped. Paths are
    /// computed from `BUCKYOS_ROOT` the way the loader laid them out. `delete` removes the App's own
    /// data (data and cache directories, logs, the instance volume); `retain` keeps them for a
    /// reinstall. Mounts the administrator chose at install time are user files and always kept.
    /// Packages and images no other instance on this node uses are removed either way.
    pub(crate) async fn remove_instance(
        &self,
        request: &buckyos_api::AppRemovalRequest,
        node_id: &str,
        in_use: &NodePackageUse,
    ) -> buckyos_api::AppNodeRemovalReport {
        let LoaderConfig::Service(config) = &self.config else {
            unreachable!("only scheduled App instances are removed");
        };
        let app_instance_id = config.node_execution_spec.app_instance_id.clone();
        self.revoke_rdb().await;
        let mut report = buckyos_api::AppNodeRemovalReport {
            app_instance_id: app_instance_id.clone(),
            node_id: node_id.to_string(),
            task_id: request.task_id.clone(),
            data_disposition: request.data_disposition,
            deleted_paths: Vec::new(),
            kept_paths: Vec::new(),
            removed_volumes: Vec::new(),
            removed_packages: Vec::new(),
            removed_images: Vec::new(),
            errors: Vec::new(),
            completed_at: 0,
        };
        let runtime = self.resolve_runtime().ok();
        let uses_docker = runtime.as_ref().is_some_and(|runtime| {
            !matches!(
                runtime,
                RuntimeType::NativeAgent | RuntimeType::NativeScript | RuntimeType::Model
            )
        });
        if runtime == Some(RuntimeType::Model) {
            let LoaderConfig::Service(config) = &self.config else {
                unreachable!("a model app is always a service instance");
            };
            let env = self.model_env();
            report
                .errors
                .extend(crate::model_runtime::ModelInstance::new(&env, config).remove().await);
        } else if uses_docker {
            let container = self.container_name();
            match self
                .run_docker(&["rm".to_string(), "-f".to_string(), container.clone()])
                .await
            {
                Ok(output)
                    if output.status.success()
                        || output.stderr.contains("No such container")
                        || output.stderr.contains("no such container") => {}
                Ok(output) => report
                    .errors
                    .push(format!("docker rm {container}: {}", output.stderr.trim())),
                Err(error) => report.errors.push(format!("docker rm {container}: {error}")),
            }
        } else if runtime.is_some() {
            let process = self.native_process();
            if let Err(error) = process.stop().await {
                report.errors.push(format!("stop: {error}"));
            }
            process.clear_failure();
        }
        let root = get_buckyos_root_dir();
        let mut owned = buckyos_api::app_owned_data_paths(
            &self.owner_user_id,
            &self.app_id,
            self.effective_app_type(),
        );
        owned.push(format!("logs/apps/{}", self.runtime_key()));
        owned.push(format!("storage/apps/{}", self.runtime_key()));
        if request.data_disposition == buckyos_api::AppDataDisposition::Delete {
            for relative in owned {
                match buckyos_api::validate_app_owned_path(&root, &relative)
                    .and_then(|()| remove_path(&root.join(&relative)))
                {
                    Ok(true) => report.deleted_paths.push(relative),
                    Ok(false) => {}
                    Err(error) => report.errors.push(format!("remove {relative}: {error}")),
                }
            }
            let local_cache = self.app_local_cache_dir();
            match remove_path(&local_cache) {
                Ok(true) => report
                    .deleted_paths
                    .push(local_cache.to_string_lossy().to_string()),
                Ok(false) => {}
                Err(error) => report
                    .errors
                    .push(format!("remove {}: {error}", local_cache.display())),
            }
            if uses_docker {
                let volume = buckyos_api::app_instance_volume_name(&app_instance_id);
                match self
                    .run_docker(&["volume".to_string(), "rm".to_string(), volume.clone()])
                    .await
                {
                    Ok(output) if output.status.success() => report.removed_volumes.push(volume),
                    Ok(output) if output.stderr.contains("no such volume")
                        || output.stderr.contains("No such volume") => {}
                    Ok(output) => report
                        .errors
                        .push(format!("docker volume rm {volume}: {}", output.stderr.trim())),
                    Err(error) => report.errors.push(format!("docker volume rm {volume}: {error}")),
                }
            }
        } else {
            report.kept_paths.extend(owned);
        }
        for mount in self.install_config().data_mount_point.values() {
            report.kept_paths.push(mount.target_path.clone());
        }

        let bin = buckyos_kit::get_buckyos_system_bin_dir();
        for desc in config.node_execution_spec.packages.values() {
            if let (Some(image), true) = (&desc.docker_image_name, uses_docker) {
                if !in_use.docker_images.contains(image) {
                    match self
                        .run_docker(&["image".to_string(), "rm".to_string(), image.clone()])
                        .await
                    {
                        Ok(output) if output.status.success() => {
                            report.removed_images.push(image.clone())
                        }
                        Ok(_) | Err(_) => {}
                    }
                }
            }
            let (Some(meta_id), Ok(pkg_id)) = (&desc.pkg_objid, PackageId::parse(&desc.pkg_id))
            else {
                continue;
            };
            if in_use.package_meta_ids.contains(&meta_id.to_string()) {
                continue;
            }
            let Ok(name) = package_lib::PackageName::parse(&pkg_id.name) else {
                continue;
            };
            let object_dir = bin
                .join("pkgs")
                .join(name.to_string())
                .join(meta_id.to_filename());
            match remove_path(&object_dir) {
                Ok(true) => report.removed_packages.push(desc.pkg_id.clone()),
                Ok(false) => {}
                Err(error) => report
                    .errors
                    .push(format!("remove package {}: {error}", desc.pkg_id)),
            }
            let friendly = bin.join(&name.unique_name);
            let points_here = fs::read_link(&friendly)
                .map(|target| target == object_dir || bin.join(&target) == object_dir)
                .unwrap_or(false);
            if points_here || !in_use.package_names.contains(&pkg_id.name) {
                let _ = remove_path(&friendly);
            }
        }
        report.completed_at = buckyos_get_unix_timestamp();
        report
    }
}

pub(crate) fn docker_image_tar_candidates_for_arch(
    app_id: &str,
    arch: PlatformArch,
) -> Vec<String> {
    let mut candidates = vec![format!("{app_id}.tar")];
    if arch == PlatformArch::Aarch64 {
        candidates.push("aarch64_docker_image.tar".to_string());
        candidates.push("amd64_docker_image.tar".to_string());
    } else {
        candidates.push("amd64_docker_image.tar".to_string());
        candidates.push("aarch64_docker_image.tar".to_string());
    }
    candidates
}

fn canonical_sha256_digest(value: &str) -> Option<String> {
    let value = value.trim();
    let hash = value.strip_prefix("sha256:").unwrap_or(value);
    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("sha256:{}", hash.to_ascii_lowercase()))
}

fn archive_config_digest(path: &str) -> Option<String> {
    let path = Path::new(path);
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return None;
    }
    let file_name = path.file_name()?.to_str()?;
    canonical_sha256_digest(file_name.strip_suffix(".json").unwrap_or(file_name))
}

fn docker_layout_error(message: impl Into<String>) -> ControlRuntItemErrors {
    ControlRuntItemErrors::ExecuteError("docker image layout".to_string(), message.into())
}

pub(crate) fn inspect_docker_image_layout(
    root: &Path,
    arch: PlatformArch,
) -> Result<Option<DockerImageLayout>> {
    let archive_manifest_path = root.join("manifest.json");
    if !archive_manifest_path.is_file() {
        return Ok(None);
    }
    let archive_manifest_raw =
        fs::read_to_string(archive_manifest_path.as_path()).map_err(|error| {
            docker_layout_error(format!(
                "read {} failed: {}",
                archive_manifest_path.display(),
                error
            ))
        })?;
    let archive_entries: Vec<DockerArchiveManifestEntry> =
        serde_json::from_str(archive_manifest_raw.as_str()).map_err(|error| {
            docker_layout_error(format!(
                "parse {} failed: {}",
                archive_manifest_path.display(),
                error
            ))
        })?;
    if archive_entries.len() != 1 {
        return Err(docker_layout_error(format!(
            "{} must describe exactly one image",
            archive_manifest_path.display()
        )));
    }
    let archive_entry = &archive_entries[0];
    let config_digest = archive_config_digest(archive_entry.config.as_str()).ok_or_else(|| {
        docker_layout_error(format!(
            "invalid Docker config path `{}` in {}",
            archive_entry.config,
            archive_manifest_path.display()
        ))
    })?;
    let config_path = root.join(archive_entry.config.as_str());
    if read_docker_layout_json(config_path.as_path(), config_digest.as_str())?.is_none() {
        return Err(docker_layout_error(format!(
            "Docker config {} is missing",
            config_path.display()
        )));
    }

    let index_path = root.join("index.json");
    let oci_layout_path = root.join("oci-layout");
    let mut image_digests = Vec::new();
    if index_path.exists() || oci_layout_path.exists() {
        if !index_path.is_file() || !oci_layout_path.is_file() {
            return Err(docker_layout_error(format!(
                "OCI image layout at {} requires both index.json and oci-layout",
                root.display()
            )));
        }
        let index_raw = fs::read_to_string(index_path.as_path()).map_err(|error| {
            docker_layout_error(format!("read {} failed: {}", index_path.display(), error))
        })?;
        let index: OciImageIndex = serde_json::from_str(index_raw.as_str()).map_err(|error| {
            docker_layout_error(format!("parse {} failed: {}", index_path.display(), error))
        })?;
        let architecture = oci_architecture(arch);
        let mut search = OciImageSearch {
            root,
            config_digest: config_digest.as_str(),
            architecture,
            chain: None,
            chain_is_native: false,
            other_native_image: false,
        };
        find_oci_image_chain(&mut search, index.manifests.as_slice(), &mut Vec::new())?;
        let (chain, chain_is_native, other_native_image) = (
            search.chain,
            search.chain_is_native,
            search.other_native_image,
        );
        image_digests = chain.ok_or_else(|| {
            docker_layout_error(format!(
                "{} has no image manifest for Docker config {}",
                index_path.display(),
                config_digest
            ))
        })?;
        if other_native_image && !chain_is_native {
            return Err(docker_layout_error(format!(
                "Docker config {} is not the linux/{} image of {}",
                config_digest,
                architecture,
                index_path.display()
            )));
        }
    }
    image_digests.push(config_digest.clone());
    let mut load_references = image_digests.clone();
    if let Some(repo_tags) = archive_entry.repo_tags.as_ref() {
        load_references.extend(
            repo_tags
                .iter()
                .filter(|tag| !tag.trim().is_empty())
                .cloned(),
        );
    }
    load_references.dedup();

    Ok(Some(DockerImageLayout {
        config_digest,
        image_digests,
        load_references,
    }))
}

fn oci_architecture(arch: PlatformArch) -> &'static str {
    match arch {
        PlatformArch::Amd64 => "amd64",
        PlatformArch::Aarch64 => "arm64",
    }
}

fn read_docker_layout_json(path: &Path, digest: &str) -> Result<Option<Vec<u8>>> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(docker_layout_error(format!(
                "read {} failed: {}",
                path.display(),
                error
            )))
        }
    };
    if !metadata.is_file() || metadata.len() > DOCKER_LAYOUT_JSON_MAX_SIZE {
        return Err(docker_layout_error(format!(
            "{} is not a JSON document of at most {} bytes",
            path.display(),
            DOCKER_LAYOUT_JSON_MAX_SIZE
        )));
    }
    let raw = fs::read(path).map_err(|error| {
        docker_layout_error(format!("read {} failed: {}", path.display(), error))
    })?;
    let actual = format!("sha256:{}", hex::encode(Sha256::digest(raw.as_slice())));
    if actual != digest {
        return Err(docker_layout_error(format!(
            "{} does not match its digest: expected {}, got {}",
            path.display(),
            digest,
            actual
        )));
    }
    Ok(Some(raw))
}

fn find_oci_image_chain(
    search: &mut OciImageSearch,
    descriptors: &[OciDescriptor],
    parents: &mut Vec<String>,
) -> Result<()> {
    for descriptor in descriptors {
        let digest = canonical_sha256_digest(descriptor.digest.as_str()).ok_or_else(|| {
            docker_layout_error(format!(
                "invalid OCI descriptor digest `{}`",
                descriptor.digest
            ))
        })?;
        let blob_path = search
            .root
            .join("blobs")
            .join("sha256")
            .join(digest.strip_prefix("sha256:").unwrap_or(digest.as_str()));
        let Some(raw) = read_docker_layout_json(blob_path.as_path(), digest.as_str())? else {
            continue;
        };
        let entry: OciIndexEntry = serde_json::from_slice(raw.as_slice()).map_err(|error| {
            docker_layout_error(format!("parse {} failed: {}", blob_path.display(), error))
        })?;
        parents.push(digest);
        if let Some(manifests) = entry.manifests.as_ref() {
            if parents.len() > OCI_INDEX_MAX_DEPTH {
                return Err(docker_layout_error(format!(
                    "OCI image index {} is nested deeper than {} levels",
                    blob_path.display(),
                    OCI_INDEX_MAX_DEPTH
                )));
            }
            find_oci_image_chain(search, manifests.as_slice(), parents)?;
        } else if let Some(config) = entry.config.as_ref() {
            let is_native = descriptor
                .platform
                .as_ref()
                .map(|platform| {
                    platform.os == "linux" && platform.architecture == search.architecture
                })
                .unwrap_or(false);
            if canonical_sha256_digest(config.digest.as_str()).as_deref()
                == Some(search.config_digest)
            {
                if search.chain.is_none() {
                    search.chain = Some(parents.clone());
                    search.chain_is_native = is_native;
                }
            } else if is_native {
                search.other_native_image = true;
            }
        } else {
            return Err(docker_layout_error(format!(
                "{} is neither an OCI image index nor an image manifest",
                blob_path.display()
            )));
        }
        parents.pop();
    }
    Ok(())
}

pub(crate) fn normalize_digest(digest: Option<&str>) -> Option<&str> {
    digest.and_then(|value| {
        let normalized = value.trim();
        if normalized.is_empty() {
            None
        } else if let Some((_, digest)) = normalized.split_once('@') {
            Some(digest)
        } else {
            Some(normalized)
        }
    })
}

pub(crate) fn parse_package_meta_from_store(
    meta_obj_id: &str,
    pkg_meta_str: &str,
) -> Result<PackageMeta> {
    PackageMeta::from_str(pkg_meta_str).or_else(|_| {
        let pkg_meta_json = serde_json::from_str::<Value>(pkg_meta_str)
            .or_else(|_| load_named_object_from_obj_str(pkg_meta_str))
            .map_err(|error| {
                ControlRuntItemErrors::ExecuteError(
                    "index_pkg_meta".to_string(),
                    format!(
                        "parse pkg meta {} from named store failed: {}",
                        meta_obj_id, error
                    ),
                )
            })?;
        serde_json::from_value::<PackageMeta>(pkg_meta_json).map_err(|error| {
            ControlRuntItemErrors::ExecuteError(
                "index_pkg_meta".to_string(),
                format!("decode pkg meta {} failed: {}", meta_obj_id, error),
            )
        })
    })
}

pub(crate) fn expected_env_pkg_name(env: &PackageEnv, package_id: &PackageId) -> String {
    if package_id.name.contains('.') {
        package_id.name.clone()
    } else {
        format!("{}.{}", env.get_prefix(), package_id.name)
    }
}

fn docker_runtime_package_matches(identity: &DockerRuntimeIdentity, desc: &SubPkgDesc) -> bool {
    if !desc.pkg_id.trim().is_empty()
        && identity.labels.get(DOCKER_LABEL_PKG_ID).map(String::as_str)
            != Some(desc.pkg_id.as_str())
    {
        return false;
    }

    if let Some(expected_pkg_objid) = desc.pkg_objid.as_ref() {
        let Some(actual_pkg_objid) = identity.labels.get(DOCKER_LABEL_PKG_OBJID) else {
            return false;
        };
        if actual_pkg_objid != expected_pkg_objid.to_string().as_str() {
            return false;
        }
    }

    true
}

pub(crate) fn docker_runtime_matches_target(
    identity: &DockerRuntimeIdentity,
    desc: &SubPkgDesc,
) -> bool {
    if !docker_runtime_package_matches(identity, desc) {
        return false;
    }

    let Some(expected_digest) = normalize_digest(desc.docker_image_digest.as_deref()) else {
        return true;
    };

    if identity
        .labels
        .get(DOCKER_LABEL_IMAGE_DIGEST)
        .map(String::as_str)
        == Some(expected_digest)
    {
        return true;
    }

    if identity.repo_digests.iter().any(|repo_digest| {
        repo_digest
            .split_once('@')
            .map(|(_, digest)| digest == expected_digest)
            .unwrap_or(false)
    }) {
        return true;
    }

    identity
        .image_id
        .as_deref()
        .map(|image_id| docker_image_id_matches_digest(image_id, expected_digest))
        .unwrap_or(false)
}

pub(crate) fn docker_runtime_matches_deployment(
    identity: &DockerRuntimeIdentity,
    deployment: Option<&DeploymentIdentity>,
) -> bool {
    let Some(deployment) = deployment else {
        return true;
    };
    let expected_app_doc_object_id = deployment.app_doc_object_id.to_string();
    let expected_spec_generation = deployment.spec_generation.to_string();

    identity
        .labels
        .get(DOCKER_LABEL_APP_DOC_OBJECT_ID)
        .map(String::as_str)
        == Some(expected_app_doc_object_id.as_str())
        && identity
            .labels
            .get(DOCKER_LABEL_SPEC_GENERATION)
            .map(String::as_str)
            == Some(expected_spec_generation.as_str())
}

/// `deno run` of a natively run script app: its permissions, never a
/// prompt (there is no terminal), then the entry.
pub(crate) fn native_script_args(permissions: &[String], entry: &Path) -> Vec<String> {
    let mut args = vec!["run".to_string(), "--no-prompt".to_string()];
    args.extend(permissions.iter().cloned());
    args.push(entry.to_string_lossy().to_string());
    args
}

fn mount_access_to_docker(access: &str, default: &'static str) -> &'static str {
    match access {
        "read_only" | "ro" => "ro",
        "read_write" | "read_write_append" | "rw" => "rw",
        _ => default,
    }
}

/// Default permission for a developer-declared mount when no explicit `:ro`/`:rw`
/// suffix is given. Per paios容器需求.md R-26/R-27/R-28, default to the minimum
/// useful privilege: only the app's own private data dir is `rw`; everything
/// else falls through to `ro` and must be opted into writability explicitly.
fn default_mount_permission(
    container_path: &str,
    app_data: &str,
) -> &'static str {
    let path = trim_trailing_slash(container_path);
    if path == app_data || path.starts_with(format!("{app_data}/").as_str()) {
        return "rw";
    }
    "ro"
}

fn prepare_zone_mount(host_path: &Path, writable: bool, owner: &str) -> Result<PathBuf> {
    let data_root = get_buckyos_root_dir().join("data");
    let unavailable = |reason: String| {
        ControlRuntItemErrors::ExecuteError(
            "mount".to_string(),
            format!(
                "Zone folder cyfs://{} is not available on this node: {reason}",
                buckyos_api::data_path_to_dfs(&data_root, host_path).unwrap_or_default()
            ),
        )
    };
    if !host_path.is_dir() {
        if host_path
            .ancestors()
            .any(|path| path.is_symlink() && !path.exists())
        {
            return Err(unavailable("its mount is offline".to_string()));
        }
        if host_path.exists() {
            return Err(unavailable("it is not a folder".to_string()));
        }
    }
    check_mount_source(host_path, owner)?;
    if !host_path.is_dir() {
        ensure_directory(host_path, writable)?;
    }
    fs::canonicalize(host_path).map_err(|error| unavailable(error.to_string()))
}

fn trim_trailing_slash(value: &str) -> &str {
    value.trim_end_matches('/')
}

fn canonicalize_mount_path(path: &Path) -> PathBuf {
    if cfg!(target_os = "windows") {
        return path.to_path_buf();
    }
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The host side of a `-v <host>:<container>:<mode>` bind. The Windows
/// runtimes (WSLC, Docker Desktop) parse that spec themselves and refuse the
/// verbatim `\\?\` form `fs::canonicalize` returns there (#763), so the
/// boundary checks keep the resolved path and only the argument is written in
/// the ordinary form.
fn bind_mount_source(path: &Path) -> Result<String> {
    let raw = path.to_string_lossy();
    if !cfg!(windows) {
        return Ok(raw.into_owned());
    }
    windows_bind_mount_source(&raw).map_err(ControlRuntItemErrors::ParserConfigError)
}

/// The same test as the Linux installer's (#808). When dockerd itself runs
/// without SELinux support, the `z` this enables is a no-op.
/// The SELinux type a container may write.
const CONTAINER_FILE_TYPE: &str = "container_file_t";

/// The SELinux type of `path` (`usr_t`, `container_file_t`, ...), if it has
/// a label.
fn selinux_type(path: &Path) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let name = std::ffi::CString::new("security.selinux").ok()?;
        let mut label = [0u8; 256];
        // SAFETY: both names are NUL-terminated and `label` is writable for its length.
        let len = unsafe {
            libc::getxattr(
                path.as_ptr(),
                name.as_ptr(),
                label.as_mut_ptr().cast(),
                label.len(),
            )
        };
        let label = label.get(..usize::try_from(len).ok()?)?;
        let label = String::from_utf8_lossy(label);
        label
            .trim_end_matches('\0')
            .split(':')
            .nth(2)
            .map(str::to_string)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        None
    }
}

pub(crate) fn host_selinux_enabled() -> bool {
    cfg!(target_os = "linux") && Path::new("/sys/fs/selinux/enforce").exists()
}

/// `\\?\D:\x` is `D:\x` and `\\?\UNC\server\share\x` is `\\server\share\x`.
/// A name the ordinary form would read differently (a trailing dot or space,
/// a DOS device name) is refused: the runtime would mount another path than
/// the one checked.
pub(crate) fn windows_bind_mount_source(raw: &str) -> std::result::Result<String, String> {
    let Some(rest) = raw.strip_prefix(r"\\?\") else {
        return Ok(raw.to_string());
    };
    let (ordinary, names) = if let Some(unc) = rest.strip_prefix(r"UNC\") {
        (format!(r"\\{unc}"), unc)
    } else {
        let bytes = rest.as_bytes();
        if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\'
        {
            return Err(format!(
                "cannot bind-mount {raw}: the container runtime takes a drive or UNC path"
            ));
        }
        (rest.to_string(), &rest[3..])
    };
    const DEVICES: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    for name in names.split('\\').filter(|name| !name.is_empty()) {
        let stem = name.split('.').next().unwrap_or(name).trim_end();
        if name.ends_with(['.', ' ']) || DEVICES.iter().any(|device| stem.eq_ignore_ascii_case(device))
        {
            return Err(format!(
                "cannot bind-mount {raw}: without the \\\\?\\ prefix `{name}` names another file"
            ));
        }
    }
    Ok(ordinary)
}

fn resolve_mount_boundary_path(path: &Path) -> Result<PathBuf> {
    if path.components().any(|part| matches!(part, std::path::Component::ParentDir)) {
        return Err(ControlRuntItemErrors::ParserConfigError(format!(
            "agent mount path contains parent-dir segment: {}",
            path.display()
        )));
    }
    let mut existing = path;
    let mut suffix = Vec::new();
    while !existing.exists() {
        if fs::symlink_metadata(existing).is_ok() {
            return Err(ControlRuntItemErrors::ParserConfigError(format!(
                "agent mount path contains an unresolved symlink: {}",
                path.display()
            )));
        }
        let name = existing.file_name().ok_or_else(|| {
            ControlRuntItemErrors::ParserConfigError(format!(
                "cannot resolve agent mount path: {}",
                path.display()
            ))
        })?;
        suffix.push(name);
        existing = existing.parent().ok_or_else(|| {
            ControlRuntItemErrors::ParserConfigError(format!(
                "cannot resolve agent mount path: {}",
                path.display()
            ))
        })?;
    }
    let mut resolved = fs::canonicalize(existing).map_err(|error| {
        ControlRuntItemErrors::ParserConfigError(format!(
            "cannot resolve agent mount path {}: {error}",
            path.display()
        ))
    })?;
    for component in suffix.into_iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}

fn check_mount_source(path: &Path, owner: &str) -> Result<()> {
    let data = resolve_mount_boundary_path(&get_buckyos_root_dir().join("data"))?;
    let source = resolve_mount_boundary_path(path)?;
    if source.starts_with(data.join(owner)) && !matches!(owner, "home" | "srv" | "var" | "cache" | ".fsdb") {
        return Err(ControlRuntItemErrors::ParserConfigError(
            "mount target overlaps managed application databases".to_string(),
        ));
    }
    buckyos_api::check_app_rdb_mount(&data, &source)
        .map_err(ControlRuntItemErrors::ParserConfigError)
}

fn validate_app_private_mount(path: &Path) -> Result<()> {
    let root = get_buckyos_root_dir();
    let expected = resolve_mount_boundary_path(&root)?.join(path.strip_prefix(&root).map_err(
        |_| {
            ControlRuntItemErrors::ParserConfigError(format!(
                "app private mount escapes BUCKYOS_ROOT: {}",
                path.display()
            ))
        },
    )?);
    if resolve_mount_boundary_path(path)? != expected {
        return Err(ControlRuntItemErrors::ParserConfigError(format!(
            "app private mount must not be redirected through a symlink: {}",
            path.display()
        )));
    }
    Ok(())
}

fn ensure_directory(path: &Path, make_world_writable: bool) -> Result<()> {
    fs::create_dir_all(path).map_err(|error| {
        ControlRuntItemErrors::ExecuteError(
            "mkdir".to_string(),
            format!("create directory {} failed: {}", path.display(), error),
        )
    })?;

    #[cfg(unix)]
    if make_world_writable {
        use std::os::unix::fs::PermissionsExt;
        let permissions = fs::Permissions::from_mode(0o777);
        fs::set_permissions(path, permissions).map_err(|error| {
            ControlRuntItemErrors::ExecuteError(
                "chmod".to_string(),
                format!("set permissions for {} failed: {}", path.display(), error),
            )
        })?;
    }

    Ok(())
}

fn split_shell_words(input: &str) -> Result<Vec<String>> {
    let words = Shlex::new(input).collect::<Vec<_>>();
    if words.is_empty() && !input.trim().is_empty() {
        return Err(ControlRuntItemErrors::ParserConfigError(format!(
            "parse shell words failed for `{}`",
            input
        )));
    }
    Ok(words)
}

fn runtime_host_gateway() -> Result<&'static str> {
    let program = wslc::program().map_err(ControlRuntItemErrors::ParserConfigError)?;
    Ok(if program.is_some() {
        "host.wslc.internal"
    } else {
        AGENT_RUNTIME_HOST_GATEWAY
    })
}

/// Host paths are only probed, never created: Docker would otherwise put an
/// empty directory in place of a missing file.
pub(crate) fn buckyos_tool_mounts(tool_root: &Path) -> Vec<(String, PathBuf)> {
    BUCKYOS_TOOL_MOUNT_ENTRIES
        .iter()
        .filter_map(|entry| {
            let host_path = tool_root.join(entry);
            if host_path.exists() {
                Some((
                    format!("{WORKER_CONTAINER_BUCKYOS_TOOL_ROOT}/{entry}"),
                    host_path,
                ))
            } else {
                warn!(
                    "{} is missing; agent containers start without it and `buckyos` will not run inside",
                    host_path.display()
                );
                None
            }
        })
        .collect()
}

fn validate_system_config_mount() -> Result<()> {
    let host_path = get_buckyos_system_etc_dir();
    for name in ["start_config.json", "ca_key.pem"] {
        if host_path.join(name).exists() {
            return Err(ControlRuntItemErrors::ParserConfigError(
                buckyos_api::completed_install::pre_release_data(
                    host_path.join(name).display(),
                    "it in etc",
                    "it in the security directory",
                ),
            ));
        }
    }
    let template_path = host_path.join("scheduler/boot.template.toml");
    if template_path.is_file() {
        let template = fs::read_to_string(&template_path).map_err(|error| {
            ControlRuntItemErrors::ParserConfigError(format!(
                "read {} failed: {}",
                template_path.display(),
                error
            ))
        })?;
        if template.contains("-----BEGIN PRIVATE KEY-----") {
            return Err(ControlRuntItemErrors::ParserConfigError(
                buckyos_api::completed_install::pre_release_data(
                    template_path.display(),
                    "a private key in it",
                    "the public template, with the private one in security/scheduler",
                ),
            ));
        }
    }
    Ok(())
}

fn system_config_mount() -> Option<(String, PathBuf, &'static str)> {
    let host_path = get_buckyos_system_etc_dir();
    host_path.is_dir().then(|| {
        (
            "/opt/buckyos/etc".to_string(),
            canonicalize_mount_path(&host_path),
            "ro",
        )
    })
}

fn agent_worker_env(with_agent_skills: bool) -> Result<Vec<(String, String)>> {
    let mut env = vec![(
        "BUCKYOS_TOOL_ENDPOINT".to_string(),
        format!("http://{}:{}", runtime_host_gateway()?, NODE_GATEWAY_PORT),
    )];
    if with_agent_skills {
        env.push((
            "BUCKYOS_AGENT_SKILLS_PKG_DIR".to_string(),
            WORKER_CONTAINER_AGENT_SKILLS_ROOT.to_string(),
        ));
    }
    Ok(env)
}

fn append_host_gateway_run_args(args: &mut Vec<String>) {
    if matches!(wslc::program(), Ok(Some(_))) {
        return;
    }
    args.push("--add-host".to_string());
    args.push(format!("{AGENT_RUNTIME_HOST_GATEWAY}:host-gateway"));
}

pub(crate) struct CommandOutput {
    pub(crate) command_line: String,
    pub(crate) status: std::process::ExitStatus,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

/// Run a docker (or WSLC) command, or hand it to the test runner.
pub(crate) async fn run_docker_with(
    runner: Option<&DockerCommandRunner>,
    args: &[String],
) -> Result<CommandOutput> {
    if let Some(runner) = runner {
        let executed = runner(args.to_vec()).await;
        return Ok(CommandOutput {
            command_line: render_command_for_log("docker", args),
            status: docker_exit_status(executed.ok),
            stdout: executed.stdout,
            stderr: executed.stderr,
        });
    }
    run_command("docker", args, None, None).await
}

fn render_command_for_log(program: &str, args: &[String]) -> String {
    std::iter::once(program.to_string())
        .chain(args.iter().map(|arg| {
            if let Some((key, _)) = arg.split_once('=') {
                if matches!(key, BUCKYOS_APP_TOKEN_ENV | crate::app_rdb::ENV | "app_instance_config") {
                    return format!("{key}=<redacted>");
                }
            }
            shell_quote(arg)
        }))
        .collect::<Vec<_>>()
        .join(" ")
}

async fn run_command(
    program: &str,
    args: &[String],
    envs: Option<&HashMap<String, String>>,
    cwd: Option<&Path>,
) -> Result<CommandOutput> {
    let wslc_program = if program == "docker" {
        wslc::program().map_err(ControlRuntItemErrors::ParserConfigError)?
    } else {
        None
    };
    let (translated, projection) = if wslc_program.is_some() {
        wslc::command(args).map_err(ControlRuntItemErrors::ParserConfigError)?
    } else {
        (args.to_vec(), wslc::Projection::Raw)
    };
    let program = wslc_program
        .as_ref()
        .and_then(|path| path.to_str())
        .unwrap_or(program);
    let args = &translated;
    let command_line = render_command_for_log(program, args);
    if matches!(args.first().map(String::as_str), Some("run")) {
        info!("executing docker run: {}", command_line);
    }

    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.stdin(Stdio::null());
    if let Some(envs) = envs {
        cmd.envs(envs);
    }
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    hide_child_console_async(&mut cmd);

    let output = cmd.output().await.map_err(|error| {
        ControlRuntItemErrors::ExecuteError(
            program.to_string(),
            format!("spawn {} failed: {} (cmd={})", program, error, command_line),
        )
    })?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stdout = if output.status.success() {
        wslc::project(&stdout, &projection)
            .map_err(|error| ControlRuntItemErrors::ExecuteError(command_line.clone(), error))?
    } else {
        stdout
    };
    Ok(CommandOutput {
        command_line,
        status: output.status,
        stdout,
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    })
}

fn docker_exit_status(ok: bool) -> std::process::ExitStatus {
    let code = if ok { 0 } else { 1 };
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        return std::process::ExitStatus::from_raw(code * 256);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(code)
    }
}

pub(crate) fn ensure_success(step: &str, output: &CommandOutput) -> Result<()> {
    if output.status.success() {
        return Ok(());
    }
    Err(ControlRuntItemErrors::ExecuteError(
        step.to_string(),
        format_command_failure(step, output),
    ))
}

/// A failed `docker run` is reported to the Zone as the instance's deployment
/// error and shown to the user, so it says what the runtime said. The command
/// line, logged before it ran, carries the app's environment, its login
/// assertion among it, and stays out.
fn ensure_run_success(step: &str, output: &CommandOutput) -> Result<()> {
    if output.status.success() {
        return Ok(());
    }
    let code = output
        .status
        .code()
        .map(|value| value.to_string())
        .unwrap_or_else(|| "terminated by signal".to_string());
    let said = [output.stderr.trim(), output.stdout.trim()]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Err(ControlRuntItemErrors::ExecuteError(
        step.to_string(),
        format!("{step} failed (code={code}): {said}"),
    ))
}

fn format_command_failure(step: &str, output: &CommandOutput) -> String {
    let code = output
        .status
        .code()
        .map(|value| value.to_string())
        .unwrap_or_else(|| "terminated by signal".to_string());
    format!(
        "{} failed (code={}): cmd=`{}` stdout=`{}` stderr=`{}`",
        step,
        code,
        output.command_line,
        output.stdout.trim(),
        output.stderr.trim()
    )
}

fn trim_to_option(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(crate) async fn docker_image_listed(
    runner: Option<&DockerCommandRunner>,
    reference: &str,
) -> Result<bool> {
    if reference.starts_with("sha256:") {
        let output = run_docker_with(
            runner,
            &[
                "images".to_string(),
                "--quiet".to_string(),
                "--no-trunc".to_string(),
            ],
        )
        .await?;
        ensure_success("docker images", &output)?;
        return Ok(output.stdout.lines().any(|id| id.trim() == reference));
    }
    let output = run_docker_with(
        runner,
        &[
            "images".to_string(),
            "-q".to_string(),
            reference.to_string(),
        ],
    )
    .await?;
    ensure_success("docker images -q", &output)?;
    Ok(!output.stdout.trim().is_empty())
}

/// A failed image command means "missing" only when the image list agrees:
/// runtimes such as WSLC localize their error messages.
pub(crate) async fn docker_image_absent(
    runner: Option<&DockerCommandRunner>,
    reference: &str,
) -> bool {
    matches!(docker_image_listed(runner, reference).await, Ok(false))
}

pub(crate) fn parse_docker_container_inspect(raw: &str) -> Result<DockerContainerInspectDoc> {
    serde_json::from_str::<DockerContainerInspectDoc>(raw).map_err(|error| {
        ControlRuntItemErrors::ExecuteError(
            "docker container inspect".to_string(),
            format!("parse docker inspect result failed: {}", error),
        )
    })
}

pub(crate) fn docker_deployment_health(state: &DockerInspectState) -> DeploymentHealth {
    if !state.running {
        return DeploymentHealth::Unhealthy;
    }
    match state.health.as_ref().map(|health| health.status.as_str()) {
        Some("unhealthy") => DeploymentHealth::Unhealthy,
        Some("starting") => DeploymentHealth::Unknown,
        _ => DeploymentHealth::Healthy,
    }
}

pub(crate) fn container_list_contains_name(raw: &str, expected_name: &str) -> bool {
    raw.lines().map(str::trim).any(|name| name == expected_name)
}

fn docker_image_id_matches_digest(image_id: &str, expected_digest: &str) -> bool {
    if image_id == expected_digest {
        return true;
    }
    if let (Some((_, image_hash)), Some((_, expected_hash))) =
        (image_id.split_once(':'), expected_digest.split_once(':'))
    {
        return image_hash == expected_hash;
    }
    false
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

#[cfg(all(test, windows))]
#[path = "test_wslc.rs"]
mod test_wslc;
