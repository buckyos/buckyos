
use std::collections::HashMap;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ::kRPC::Result;
use ::kRPC::*;
use buckyos_kit::*;
use jsonwebtoken::{DecodingKey, EncodingKey};
use log::*;
use ndn_lib::{load_named_object_from_obj_str, ChunkId, ObjId};
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::env;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use tokio::sync::{Mutex, OnceCell, RwLock};

use name_client::*;
use name_lib::*;
use named_store::NamedDataMgr;

use crate::aicc_client::*;
use crate::{AIWORKSPACE_SERVICE_NAME, NFS_SERVER_SERVICE_NAME};
use crate::app_mgr::*;
use crate::control_panel::*;
use crate::kevent_client::{
    KEventClient, BUCKYOS_KEVENT_DAEMON_ADDR_ENV, KEVENT_SERVICE_NATIVE_PORT,
};
use crate::msg_center_client::*;
use crate::msg_queue::*;
use crate::opendan_client::*;
use crate::repo_client::*;
use crate::scheduler_client::*;
use crate::system_config::*;
use crate::task_dispatcher::{TaskDispatcherClient, TASK_DISPATCHER_SERVICE_NAME};
use crate::task_mgr::*;
use crate::verify_hub_client::*;
use crate::workflow_service::{WorkflowServiceClient, WORKFLOW_SERVICE_NAME};
use crate::{commit_notify_answer, wait_notify_loop, NotifyAnswer, NotifyKind, NotifyView};
use crate::{
    get_buckyos_api_runtime, get_service_session_token_env_key, load_local_device_config,
    load_local_device_private_key, load_local_node_identity_config,
    validate_verify_hub_token_claims, AccessDenial, AppId, AppInstanceId, AuthTarget, DenyReason,
    RbacConfig, SystemServiceId, TokenUse, BUCKYOS_APP_TOKEN_ENV, OPENDAN_SERVICE_NAME,
    VERIFY_HUB_TOKEN_ISSUER,
};

pub const DEFAULT_NODE_GATEWAY_PORT: u16 = 3180;
const DEFAULT_AICC_KRPC_TIMEOUT_SECS: u64 = 900;
const DEFAULT_KRPC_TIMEOUT_SECS: u64 = 15;
const BUCKYOS_HOST_GATEWAY_ENV: &str = "BUCKYOS_HOST_GATEWAY";
const DEFAULT_DOCKER_HOST_GATEWAY: &str = "host.docker.internal";
pub const BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV: &str = "BUCKYOS_APPCLIENT_SESSION_TOKEN";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuckyOSRuntimeType {
    AppClient,     //运行在所有设备上，也可以在容器里（唯一可能加载user private key的类型)
    AppService,    //R3 运行在Node上，指定用户，可能在容器里
    FrameService,  //R2 运行在Node上，通常在容器里（未启用）
    KernelService, //R1 由node-daemon启动的的系统基础服务
    Kernel,        //R0,node-daemon和cyfs-gateway使用，可以单独启动的组件
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeErrorClass {
    Retryable,
    NonRetryable,
    Degraded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeBackgroundTaskKind {
    RenewToken,
    UpdateServiceInstanceInfo,
    RefreshTrustKeys,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeBackgroundTaskStatus {
    pub task: RuntimeBackgroundTaskKind,
    #[serde(default = "background_task_enabled_default")]
    pub enabled: bool,
    pub error_class: Option<RuntimeErrorClass>,
    pub consecutive_failures: u32,
    pub last_error: Option<String>,
    pub last_failure_time: Option<u64>,
    pub last_success_time: Option<u64>,
    pub next_retry_time: Option<u64>,
    pub degraded_since: Option<u64>,
}

fn background_task_enabled_default() -> bool {
    true
}

impl RuntimeBackgroundTaskStatus {
    fn new(task: RuntimeBackgroundTaskKind) -> Self {
        Self {
            task,
            enabled: true,
            error_class: None,
            consecutive_failures: 0,
            last_error: None,
            last_failure_time: None,
            last_success_time: None,
            next_retry_time: None,
            degraded_since: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeHealthSnapshot {
    pub authentication: RuntimeAuthStatus,
    pub tasks: Vec<RuntimeBackgroundTaskStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeAuthState {
    Ready,
    RetryPending,
    Unavailable,
    ReauthorizationRequired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeAuthStatus {
    pub state: RuntimeAuthState,
    pub last_error: Option<String>,
    pub error_code: Option<String>,
    pub denial: Option<AccessDenial>,
    pub since: Option<u64>,
    pub next_retry_time: Option<u64>,
}

impl Default for RuntimeAuthStatus {
    fn default() -> Self {
        Self {
            state: RuntimeAuthState::Ready,
            last_error: None,
            error_code: None,
            denial: None,
            since: None,
            next_retry_time: None,
        }
    }
}

impl RuntimeAuthStatus {
    fn error(&self) -> RPCErrors {
        if let Some(denial) = &self.denial {
            return denial.clone().into_rpc_error();
        }
        RPCErrors::Detailed(RPCErrorDetail::new(
            self.error_code
                .as_deref()
                .unwrap_or("runtime_auth_unavailable"),
            self.last_error
                .as_deref()
                .unwrap_or("runtime authentication unavailable"),
            None,
        ))
    }

    /// Nothing this process holds renews its session any more: an App has to be started
    /// again with a new LoginAssertion. A node's own service logs in anew instead.
    pub fn is_terminal(&self) -> bool {
        matches!(
            self.state,
            RuntimeAuthState::Unavailable | RuntimeAuthState::ReauthorizationRequired
        )
    }
}

#[derive(Debug, Clone, Copy)]
struct RetryPolicy {
    max_attempts: u32,
    base_delay_ms: u64,
    max_delay_ms: u64,
    jitter_ms: u64,
}

impl RetryPolicy {
    fn delay_for_attempt(&self, attempt: u32) -> Duration {
        let exp = attempt.saturating_sub(1).min(16);
        let scale = 1u64 << exp;
        let delay_ms = self
            .base_delay_ms
            .saturating_mul(scale)
            .min(self.max_delay_ms);
        let jitter_ms = if self.jitter_ms == 0 {
            0
        } else {
            rand::thread_rng().gen_range(0..=self.jitter_ms)
        };
        Duration::from_millis(delay_ms.saturating_add(jitter_ms))
    }
}

#[derive(Debug, Clone, Copy)]
struct BackgroundTaskPolicy {
    degraded_after_failures: u32,
    base_retry_secs: u64,
    max_retry_secs: u64,
}

impl BackgroundTaskPolicy {
    fn next_retry_time(&self, consecutive_failures: u32, now: u64) -> u64 {
        let exp = consecutive_failures.saturating_sub(1).min(16);
        let scale = 1u64 << exp;
        let delay = self
            .base_retry_secs
            .saturating_mul(scale)
            .min(self.max_retry_secs);
        now.saturating_add(delay)
    }
}

/// Denied `enforce` calls may force one uncached policy read per interval.
const RBAC_FORCED_REFRESH_INTERVAL_MS: u64 = 1_000;
static LAST_RBAC_FORCED_REFRESH_MS: AtomicU64 = AtomicU64::new(0);

fn claim_rbac_forced_refresh() -> bool {
    let now_ms = buckyos_get_unix_timestamp() * 1000;
    let last = LAST_RBAC_FORCED_REFRESH_MS.load(Ordering::Relaxed);
    now_ms.saturating_sub(last) >= RBAC_FORCED_REFRESH_INTERVAL_MS
        && LAST_RBAC_FORCED_REFRESH_MS
            .compare_exchange(last, now_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
}

/// What a caller of [`BuckyOSRuntime::renew_token_from_verify_hub`] needs left of the session.
const RENEW_MARGIN_SECS: u64 = 30;
/// A session token this close to expiry is no longer sent.
const SESSION_USABLE_MARGIN_SECS: u64 = 10;
const REFRESH_TIMEOUT_SECS: u64 = 10;

tokio::task_local! {
    /// Set while a task renews the session: the calls it makes on the way go out with the
    /// token as it is instead of waiting for the renewal they are part of.
    static RENEWING: ();
}

/// Expiry of a session token Verify Hub issued; `None` for a LoginAssertion still to exchange.
fn verify_hub_session_expiry(session_token: &str) -> Option<u64> {
    let token = RPCSessionToken::from_string(session_token).ok()?;
    token
        .exp
        .filter(|_| token.iss.as_deref() == Some(VERIFY_HUB_TOKEN_ISSUER))
}

/// How long before expiry the background renewal starts: a third of a session, plus up to a
/// sixth more drawn from the token's jti, so services that signed in together renew apart.
/// A family capped short of that, whose refresh token ends with the session, gains nothing.
fn early_renewal_margin(session_token: &str, refresh_token: &str) -> u64 {
    let Ok(session) = RPCSessionToken::from_string(session_token) else {
        return RENEW_MARGIN_SECS;
    };
    let refresh_exp = RPCSessionToken::from_string(refresh_token)
        .ok()
        .and_then(|token| token.exp);
    if refresh_exp <= session.exp {
        return RENEW_MARGIN_SECS;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    session.jti.hash(&mut hasher);
    SESSION_TOKEN_EXPIRE_SECONDS / 3 + hasher.finish() % (SESSION_TOKEN_EXPIRE_SECONDS / 6)
}

pub struct BuckyOSRuntime {
    pub app_owner_id: Option<String>,
    pub app_id: String,
    pub app_host_perfix: String,
    pub runtime_type: BuckyOSRuntimeType,
    appclient_auth_target: Option<AuthTarget>,
    pub main_service_port: RwLock<u16>,

    pub user_id: Option<String>,
    pub authenticated_user_id: Option<String>,
    pub user_config: Option<OwnerDocument>,
    pub user_private_key: Option<EncodingKey>,

    pub device_config: Option<DeviceDocument>,
    pub device_private_key: Option<EncodingKey>,

    pub zone_id: DID,
    /// The Zone this host is a node of (its activated identity).
    local_node_zone: Option<DID>,
    pub node_gateway_port: u16,

    //pub is_token_iss_by_self:bool,
    pub zone_config: Option<ZoneConfig>,
    pub session_token: Arc<RwLock<String>>,
    pub refresh_token: Arc<RwLock<String>>,
    token_renewal: Mutex<()>,
    pending_refresh: std::sync::Mutex<Option<Instant>>,
    authentication: RwLock<RuntimeAuthStatus>,
    trust_keys: Arc<RwLock<HashMap<String, DecodingKey>>>,
    last_update_service_info_time: RwLock<u64>,
    service_healthy: AtomicBool,
    named_store_mgr: OnceCell<NamedDataMgr>,
    system_config_client: OnceCell<Arc<SystemConfigClient>>,
    kevent_client: OnceCell<KEventClient>,
    background_task_status:
        Arc<RwLock<HashMap<RuntimeBackgroundTaskKind, RuntimeBackgroundTaskStatus>>>,

    pub force_https: bool,
    pub buckyos_root_dir: PathBuf,
    pub web3_bridges: HashMap<String, String>,
    registered_tasks_started: AtomicBool,
}

impl BuckyOSRuntime {
    pub fn new(
        app_id: &str,
        app_owner_user_id: Option<String>,
        runtime_type: BuckyOSRuntimeType,
    ) -> Self {
        let app_host_perfix;
        if app_owner_user_id.is_none() {
            app_host_perfix = format!("{}", app_id);
        } else {
            app_host_perfix = format!("{}-{}", app_id, app_owner_user_id.clone().unwrap());
        }
        let user_id = if matches!(
            runtime_type,
            BuckyOSRuntimeType::AppService | BuckyOSRuntimeType::AppClient
        ) {
            app_owner_user_id.clone()
        } else {
            None
        };

        let runtime = BuckyOSRuntime {
            app_id: app_id.to_string(),
            app_owner_id: app_owner_user_id,
            app_host_perfix: app_host_perfix,
            main_service_port: RwLock::new(0),
            user_id,
            authenticated_user_id: None,
            runtime_type,
            appclient_auth_target: None,
            session_token: Arc::new(RwLock::new("".to_string())),
            refresh_token: Arc::new(RwLock::new("".to_string())),
            token_renewal: Mutex::new(()),
            pending_refresh: std::sync::Mutex::new(None),
            authentication: RwLock::new(RuntimeAuthStatus::default()),
            buckyos_root_dir: get_buckyos_root_dir(),
            zone_config: None,
            device_config: None,
            device_private_key: None,
            user_private_key: None,
            user_config: None,
            zone_id: DID::undefined(),
            local_node_zone: None,
            node_gateway_port: DEFAULT_NODE_GATEWAY_PORT,
            trust_keys: Arc::new(RwLock::new(HashMap::new())),
            last_update_service_info_time: RwLock::new(0),
            service_healthy: AtomicBool::new(true),
            named_store_mgr: OnceCell::new(),
            system_config_client: OnceCell::new(),
            kevent_client: OnceCell::new(),
            background_task_status: Arc::new(RwLock::new(HashMap::from([
                (
                    RuntimeBackgroundTaskKind::RenewToken,
                    RuntimeBackgroundTaskStatus::new(RuntimeBackgroundTaskKind::RenewToken),
                ),
                (
                    RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo,
                    RuntimeBackgroundTaskStatus::new(
                        RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo,
                    ),
                ),
                (
                    RuntimeBackgroundTaskKind::RefreshTrustKeys,
                    RuntimeBackgroundTaskStatus::new(RuntimeBackgroundTaskKind::RefreshTrustKeys),
                ),
            ]))),
            web3_bridges: HashMap::new(),
            force_https: true,
            registered_tasks_started: AtomicBool::new(false),
        };
        runtime
    }

    pub async fn set_main_service_port(&self, port: u16) {
        let mut main_service_port = self.main_service_port.write().await;
        *main_service_port = port;
    }

    pub async fn get_named_store(&self) -> Result<crate::RuntimeNamedStore<'_>> {
        match self.runtime_type {
            BuckyOSRuntimeType::Kernel | BuckyOSRuntimeType::KernelService => {
                Ok(crate::RuntimeNamedStore::local(
                    self.get_local_named_store().await?,
                ))
            }
            _ => Ok(crate::RuntimeNamedStore::remote(self)),
        }
    }

    /// The Zone's named store as nfs-server serves it (`/ndm/proxy/v1` through this node's gateway) with this
    /// runtime's session, for any runtime type: what another node keeps, as far as nfs-server lets this caller read it.
    pub fn get_remote_named_store(&self) -> crate::RuntimeNamedStore<'_> {
        crate::RuntimeNamedStore::remote(self)
    }

    pub fn named_store_base_url(&self) -> String {
        match self.runtime_type {
            BuckyOSRuntimeType::AppClient => {
                let url = self.get_appclient_service_url(NFS_SERVER_SERVICE_NAME, self.force_https);
                url.trim_end_matches(&format!("/kapi/{NFS_SERVER_SERVICE_NAME}"))
                    .to_string()
            }
            _ => format!(
                "http://{}:{}",
                self.resolve_local_service_host(),
                self.node_gateway_port
            ),
        }
    }

    pub async fn get_local_named_store(&self) -> Result<NamedDataMgr> {
        if !matches!(
            self.runtime_type,
            BuckyOSRuntimeType::Kernel | BuckyOSRuntimeType::KernelService
        ) {
            return Err(RPCErrors::NoPermission(
                "this runtime must access named storage through get_named_store".into(),
            ));
        }
        let store_mgr: &NamedDataMgr = self
            .named_store_mgr
            .get_or_try_init(|| async {
                let config_path = self
                    .buckyos_root_dir
                    .join("storage")
                    .join("named_store.json");
                let http_backend_links = HashMap::new();
                NamedDataMgr::get_store_mgr(config_path.as_path(), &http_backend_links)
                    .await
                    .map_err(|e| {
                        RPCErrors::ReasonError(format!(
                            "Failed to initialize named store manager: {}",
                            e
                        ))
                    })
            })
            .await?;
        Ok(store_mgr.clone())
    }

    pub async fn fill_by_env_var(&mut self) -> Result<()> {
        let zone_config_str = env::var("BUCKYOS_ZONE_CONFIG");
        if zone_config_str.is_ok() {
            let zone_config_str = zone_config_str.unwrap();
            debug!("zone_config_str:{}", zone_config_str);
            let zone_config = serde_json::from_str(zone_config_str.as_str());
            if zone_config.is_err() {
                warn!("zone_config_str format error");
                return Err(RPCErrors::ReasonError(
                    "zone_config_str format error".to_string(),
                ));
            }
            let zone_config: ZoneConfig = zone_config.unwrap();
            let zone_document = zone_config
                .zone_document()
                .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
            self.zone_id = zone_document.id.clone();
            self.zone_config = Some(zone_config);
        }

        if let Ok(device_doc) = env::var("BUCKYOS_THIS_DEVICE") {
            info!("device_doc:{}", device_doc);
            let device_config = serde_json::from_str(device_doc.as_str());
            if device_config.is_err() {
                warn!("device_doc format error");
                return Err(RPCErrors::ReasonError(
                    "device_doc format error".to_string(),
                ));
            }
            let device_config: DeviceDocument = device_config.unwrap();
            self.device_config = Some(device_config.clone());
        }

        if self.runtime_type == BuckyOSRuntimeType::AppService && self.user_id.is_none() {
            self.user_id = self.app_owner_id.clone();
        }

        let mut session_token_keys = Vec::new();
        match self.runtime_type {
            BuckyOSRuntimeType::KernelService => {
                session_token_keys.push(get_service_session_token_env_key(self.app_id.as_str()));
            }
            BuckyOSRuntimeType::FrameService => {
                session_token_keys.push(get_service_session_token_env_key(self.app_id.as_str()));
            }
            BuckyOSRuntimeType::AppService => {
                session_token_keys.push(BUCKYOS_APP_TOKEN_ENV.to_string());
            }
            BuckyOSRuntimeType::AppClient => match env::var(BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV) {
                Ok(session_token) => {
                    if session_token.trim().is_empty() {
                        warn!(
                            "{} is set but empty, skip AppClient session token bootstrap",
                            BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV
                        );
                    } else {
                        let token = RPCSessionToken::from_string(session_token.as_str())?;
                        let claims = validate_verify_hub_token_claims(&token, TokenUse::Session)?;
                        self.resolve_appclient_identity(&claims.target)?;
                        info!(
                            "load AppClient session_token from env var success: {}",
                            BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV
                        );
                        let mut this_session_token = self.session_token.write().await;
                        *this_session_token = session_token;
                        return Ok(());
                    }
                }
                Err(env::VarError::NotPresent) => {
                    info!(
                        "{} not set, skip AppClient session token bootstrap",
                        BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV
                    );
                }
                Err(error) => {
                    return Err(RPCErrors::ReasonError(format!(
                        "read {} from env failed: {}",
                        BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV, error
                    )));
                }
            },
            _ => {
                info!(
                    "will not load session_token from env var for runtime_type: {:?}",
                    self.runtime_type
                );
            }
        }

        session_token_keys.dedup();
        if !session_token_keys.is_empty() {
            let mut loaded_session_token = None;
            for session_token_key in &session_token_keys {
                if let Ok(session_token) = env::var(session_token_key.as_str()) {
                    info!(
                        "load session_token from env var success: {}",
                        session_token_key
                    );
                    loaded_session_token = Some(session_token);
                    break;
                }
            }

            if let Some(session_token) = loaded_session_token {
                let mut this_session_token = self.session_token.write().await;
                *this_session_token = session_token;
            } else {
                info!(
                    "load session_token from env var failed, tried keys: {:?}",
                    session_token_keys
                );
                return Err(RPCErrors::ReasonError(format!(
                    "load session_token from env var failed, tried keys: {:?}",
                    session_token_keys
                )));
            }
        }

        Ok(())
    }

    pub async fn fill_policy_by_load_config(&mut self) -> Result<()> {
        let mut config_root_dir = None;
        if self.runtime_type == BuckyOSRuntimeType::AppClient {
            let bucky_dev_user_home_dir = get_buckyos_dev_user_home();
            if bucky_dev_user_home_dir.exists() {
                info!(
                    "dev folder exists: {}",
                    bucky_dev_user_home_dir.to_string_lossy()
                );
                config_root_dir = Some(bucky_dev_user_home_dir);
            } else {
                info!(
                    "dev folder {} not exists,try to use $BUCKYOS_ROOT/etc folder",
                    bucky_dev_user_home_dir.to_string_lossy()
                );
            }
        }

        if config_root_dir.is_none() {
            let etc_dir = get_buckyos_system_etc_dir();
            config_root_dir = Some(etc_dir);
        }

        if config_root_dir.is_none() {
            return Err(RPCErrors::ReasonError(
                "config_root_dir is not set".to_string(),
            ));
        }
        let config_root_dir = config_root_dir.unwrap();
        if !config_root_dir.exists() && self.runtime_type != BuckyOSRuntimeType::AppService {
            error!(
                "config_root_dir not exists: {}, init buckyos runtime config would failed!",
                config_root_dir.to_string_lossy()
            );
            return Err(RPCErrors::ReasonError(
                "config_root_dir not exists".to_string(),
            ));
        }
        info!(
            "will use config_root_dir: {} to load buckyos runtime config",
            config_root_dir.to_string_lossy()
        );

        let machine_config_file = config_root_dir.join("machine.json");

        let mut machine_config = BuckyOSMachineConfig::default();
        if machine_config_file.exists() {
            let machine_config_file = File::open(machine_config_file);
            if machine_config_file.is_ok() {
                let machine_config_json = serde_json::from_reader(machine_config_file.unwrap());
                if machine_config_json.is_ok() {
                    machine_config = machine_config_json.unwrap();
                } else {
                    error!(
                        "Failed to parse machine_config: {}",
                        machine_config_json.err().unwrap()
                    );
                    return Err(RPCErrors::ReasonError(format!(
                        "Failed to parse machine_config "
                    )));
                }
            }
        }
        self.web3_bridges = machine_config.web3_bridge;
        self.force_https = machine_config.force_https;

        Ok(())
    }

    pub async fn fill_by_load_config(&mut self) -> Result<()> {
        let mut config_root_dir = None;
        if self.runtime_type == BuckyOSRuntimeType::AppClient {
            let bucky_dev_user_home_dir = get_buckyos_dev_user_home();
            if bucky_dev_user_home_dir.exists() {
                info!(
                    "dev folder exists: {}",
                    bucky_dev_user_home_dir.to_string_lossy()
                );
                config_root_dir = Some(bucky_dev_user_home_dir);
            } else {
                info!(
                    "dev folder {} not exists,try to use $BUCKYOS_ROOT/etc folder",
                    bucky_dev_user_home_dir.to_string_lossy()
                );
            }
        }

        if config_root_dir.is_none() {
            let etc_dir = get_buckyos_system_etc_dir();
            config_root_dir = Some(etc_dir);
        }

        if config_root_dir.is_none() {
            return Err(RPCErrors::ReasonError(
                "config_root_dir is not set".to_string(),
            ));
        }

        let config_root_dir = config_root_dir.unwrap();
        if !config_root_dir.exists() {
            error!(
                "config_root_dir not exists: {}, fill_by_load_config would failed!",
                config_root_dir.to_string_lossy()
            );
            return Err(RPCErrors::ReasonError(
                "config_root_dir not exists".to_string(),
            ));
        }
        info!(
            "will load config for buckyos-runtime from {} ",
            config_root_dir.to_string_lossy()
        );

        let node_identity_file = config_root_dir.join("node_identity.json");

        let node_identity_config =
            load_local_node_identity_config(&node_identity_file).map_err(|e| {
                error!("Failed to load node identity config: {}", e);
                RPCErrors::ReasonError(format!("Failed to load node identity config: {}", e))
            });

        if node_identity_config.is_ok() {
            let node_identity_config = node_identity_config.unwrap();
            let (_, device_config) = load_local_device_config(&node_identity_config, false)
                .map_err(|e| {
                    error!("Failed to load local device config: {}", e);
                    RPCErrors::ReasonError(format!("Failed to load local device config: {}", e))
                })?;
            self.device_config = Some(device_config);
            let zone_did = node_identity_config.zone_did.clone();
            self.zone_id = zone_did.clone();
        } else {
            if self.runtime_type != BuckyOSRuntimeType::AppClient {
                return Err(RPCErrors::ReasonError(
                    "node_identity_config is not set".to_string(),
                ));
            }
        }

        //let zone_config_file;
        if self.runtime_type == BuckyOSRuntimeType::AppClient {
            self.local_node_zone = load_local_node_identity_config(
                &self.buckyos_root_dir.join("etc").join("node_identity.json"),
            )
            .ok()
            .map(|identity| identity.zone_did);
            let user_config_file = config_root_dir.join("user_config.json");
            let user_private_key_file = config_root_dir.join("user_private_key.pem");
            if user_config_file.exists() {
                let owner_config =
                    OwnerDocument::load_owner_document(&user_config_file).map_err(|e| {
                        error!("Failed to load owner config: {}", e);
                        RPCErrors::ReasonError(format!("Failed to load owner config: {}", e))
                    })?;
                if self.user_id.is_none() {
                    self.user_id = Some(owner_config.name.clone());
                }
                if self.app_owner_id.is_none() {
                    self.app_owner_id = Some(owner_config.name.clone());
                }
                if !self.zone_id.is_valid() {
                    self.zone_id = crate::owner_canonical_zone(&owner_config);
                }

                self.user_config = Some(owner_config);

                let private_key = load_private_key(&user_private_key_file);
                if private_key.is_ok() {
                    info!("!!!! Make sure your development machine is secured,user_private_key_file {} load success, ",user_private_key_file.to_string_lossy());
                    self.user_private_key = Some(private_key.unwrap());
                } else {
                    info!(
                        "user_private_key_file {} load failed!:{:?}",
                        user_private_key_file.to_string_lossy(),
                        private_key.err().unwrap()
                    );
                }
            }
        }

        Ok(())
    }

    pub fn load_device_private_key(&mut self) -> Result<()> {
        let device_did = self
            .device_config
            .as_ref()
            .map(|config| config.id.clone())
            .ok_or_else(|| RPCErrors::ReasonError("device_config is not set".to_string()))?;
        let private_key = load_local_device_private_key(&device_did).map_err(|err| {
            RPCErrors::ReasonError(format!("load device private key failed: {}", err))
        })?;
        self.device_private_key = Some(private_key);
        Ok(())
    }

    pub fn is_service(&self) -> bool {
        self.runtime_type == BuckyOSRuntimeType::KernelService
            || self.runtime_type == BuckyOSRuntimeType::FrameService
            || self.runtime_type == BuckyOSRuntimeType::AppService
    }

    fn resolve_authenticated_user_id(session_token: &RPCSessionToken) -> Option<String> {
        if let Some(sub) = session_token
            .sub
            .clone()
            .filter(|value| !value.trim().is_empty())
        {
            return Some(sub);
        }

        let raw_jwt = session_token.token.as_deref()?;
        let claims = decode_jwt_claim_without_verify(raw_jwt).ok()?;
        claims
            .get("userid")
            .or_else(|| claims.get("sub"))
            .and_then(|value| value.as_str())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    pub fn get_authenticated_user_id(&self) -> Option<String> {
        self.authenticated_user_id.clone()
    }

    pub fn classify_error(error: &RPCErrors) -> RuntimeErrorClass {
        if let Some(denial) = AccessDenial::from_rpc_error(error) {
            return if denial.reason == DenyReason::AuthorizationUnavailable {
                RuntimeErrorClass::Retryable
            } else {
                RuntimeErrorClass::NonRetryable
            };
        }
        match error {
            RPCErrors::HttpTransportError(_) => {
                if error.is_retryable_transport() {
                    RuntimeErrorClass::Retryable
                } else {
                    RuntimeErrorClass::NonRetryable
                }
            }
            RPCErrors::Detailed(detail)
                if detail.code == "runtime_auth_retry_pending" || is_gateway_failure(detail) =>
            {
                RuntimeErrorClass::Retryable
            }
            RPCErrors::InvalidToken(_)
            | RPCErrors::ParseRequestError(_)
            | RPCErrors::ParserResponseError(_)
            | RPCErrors::NoPermission(_)
            | RPCErrors::InvalidPassword
            | RPCErrors::UserNotFound(_)
            | RPCErrors::KeyNotExist(_)
            | RPCErrors::UnknownMethod(_)
            | RPCErrors::Detailed(_)
            | RPCErrors::S2sPermanentError(_) => RuntimeErrorClass::NonRetryable,
            RPCErrors::TokenExpired(_)
            | RPCErrors::ServiceNotValid(_)
            | RPCErrors::S2sTransientError(_) => RuntimeErrorClass::Retryable,
            RPCErrors::ReasonError(message) => {
                let message = message.to_ascii_lowercase();
                if [
                    "timeout",
                    "timed out",
                    "connection refused",
                    "connection reset",
                    "temporarily unavailable",
                    "503",
                    "502",
                    "504",
                    "leader",
                    "unreachable",
                    "broken pipe",
                    "eof",
                    "dns",
                ]
                .iter()
                .any(|pattern| message.contains(pattern))
                {
                    RuntimeErrorClass::Retryable
                } else if [
                    "notsupported",
                    "not supported",
                    "notimplemented",
                    "not implemented",
                    "invalid",
                    "parse",
                    "permission",
                    "forbidden",
                    "unauthorized",
                    "401",
                    "403",
                    "contract",
                    "schema",
                    "format",
                ]
                .iter()
                .any(|pattern| message.contains(pattern))
                {
                    RuntimeErrorClass::NonRetryable
                } else {
                    RuntimeErrorClass::Retryable
                }
            }
        }
    }

    pub fn is_retryable_error(error: &RPCErrors) -> bool {
        matches!(Self::classify_error(error), RuntimeErrorClass::Retryable)
    }

    pub async fn get_runtime_health_snapshot(&self) -> RuntimeHealthSnapshot {
        let tasks = self
            .background_task_status
            .read()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        RuntimeHealthSnapshot {
            authentication: self.get_authentication_status().await,
            tasks,
        }
    }

    pub async fn get_authentication_status(&self) -> RuntimeAuthStatus {
        self.authentication.read().await.clone()
    }

    pub async fn set_background_task_enabled(
        &self,
        task: RuntimeBackgroundTaskKind,
        enabled: bool,
    ) {
        let mut status_map = self.background_task_status.write().await;
        let status = status_map
            .entry(task)
            .or_insert_with(|| RuntimeBackgroundTaskStatus::new(task));
        status.enabled = enabled;
        if enabled {
            status.next_retry_time = None;
        }
    }

    pub async fn set_all_background_tasks_enabled(&self, enabled: bool) {
        self.set_background_task_enabled(RuntimeBackgroundTaskKind::RenewToken, enabled)
            .await;
        self.set_background_task_enabled(
            RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo,
            enabled,
        )
        .await;
        self.set_background_task_enabled(RuntimeBackgroundTaskKind::RefreshTrustKeys, enabled)
            .await;
    }

    fn login_retry_policy() -> RetryPolicy {
        RetryPolicy {
            max_attempts: 3,
            base_delay_ms: 250,
            max_delay_ms: 2_000,
            jitter_ms: 250,
        }
    }

    fn renew_token_retry_policy() -> RetryPolicy {
        RetryPolicy {
            max_attempts: 3,
            base_delay_ms: 500,
            max_delay_ms: 5_000,
            jitter_ms: 300,
        }
    }

    fn background_task_policy(task: RuntimeBackgroundTaskKind) -> BackgroundTaskPolicy {
        match task {
            RuntimeBackgroundTaskKind::RenewToken => BackgroundTaskPolicy {
                degraded_after_failures: 3,
                base_retry_secs: 5,
                max_retry_secs: 60,
            },
            RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo => BackgroundTaskPolicy {
                degraded_after_failures: 3,
                base_retry_secs: 5,
                max_retry_secs: 60,
            },
            RuntimeBackgroundTaskKind::RefreshTrustKeys => BackgroundTaskPolicy {
                degraded_after_failures: 2,
                base_retry_secs: 10,
                max_retry_secs: 300,
            },
        }
    }

    fn unsupported_error(&self, capability: &str) -> RPCErrors {
        RPCErrors::ReasonError(format!(
            "NotSupported: runtime_type {:?} does not support {}",
            self.runtime_type, capability
        ))
    }

    async fn should_run_background_task(&self, task: RuntimeBackgroundTaskKind, now: u64) -> bool {
        let status_map = self.background_task_status.read().await;
        status_map
            .get(&task)
            .map(|status| {
                status.enabled
                    && status.error_class != Some(RuntimeErrorClass::NonRetryable)
                    && status
                        .next_retry_time
                        .map(|retry_at| retry_at <= now)
                        .unwrap_or(true)
            })
            .unwrap_or(true)
    }

    async fn record_background_task_success(&self, task: RuntimeBackgroundTaskKind, now: u64) {
        let mut status_map = self.background_task_status.write().await;
        let status = status_map
            .entry(task)
            .or_insert_with(|| RuntimeBackgroundTaskStatus::new(task));
        let had_failures = status.consecutive_failures > 0 || status.degraded_since.is_some();
        status.error_class = None;
        status.consecutive_failures = 0;
        status.last_error = None;
        status.last_success_time = Some(now);
        status.next_retry_time = None;
        status.degraded_since = None;
        if had_failures {
            info!("runtime background task {:?} recovered", task);
        }
    }

    async fn record_background_task_failure(
        &self,
        task: RuntimeBackgroundTaskKind,
        now: u64,
        error: &RPCErrors,
        forced_class: Option<RuntimeErrorClass>,
    ) {
        let policy = Self::background_task_policy(task);
        let mut status_map = self.background_task_status.write().await;
        let status = status_map
            .entry(task)
            .or_insert_with(|| RuntimeBackgroundTaskStatus::new(task));
        status.consecutive_failures = status.consecutive_failures.saturating_add(1);
        status.last_failure_time = Some(now);
        status.last_error = Some(error.to_string());
        let error_class = forced_class.unwrap_or_else(|| Self::classify_error(error));
        let should_degrade = error_class != RuntimeErrorClass::NonRetryable
            && (matches!(error_class, RuntimeErrorClass::Degraded)
                || status.consecutive_failures >= policy.degraded_after_failures);
        status.error_class = Some(if should_degrade {
            RuntimeErrorClass::Degraded
        } else {
            error_class
        });
        status.next_retry_time = (error_class != RuntimeErrorClass::NonRetryable)
            .then(|| policy.next_retry_time(status.consecutive_failures, now));
        if should_degrade && status.degraded_since.is_none() {
            status.degraded_since = Some(now);
        }

        let should_log = status.consecutive_failures == 1
            || should_degrade
            || status.consecutive_failures % 10 == 0;
        if should_log {
            warn!(
                "runtime background task {:?} failed: class={:?} failures={} next_retry={} err={}",
                task,
                status.error_class.unwrap_or(error_class),
                status.consecutive_failures,
                status.next_retry_time.unwrap_or(now),
                error
            );
        }
    }

    async fn execute_retryable_operation<F, Fut, T>(
        &self,
        operation_name: &str,
        policy: RetryPolicy,
        mut operation: F,
    ) -> Result<T>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let mut last_error = None;
        for attempt in 1..=policy.max_attempts {
            match operation().await {
                Ok(value) => return Ok(value),
                Err(error) => {
                    let retryable = !matches!(error, RPCErrors::TokenExpired(_))
                        && Self::is_retryable_error(&error);
                    if !retryable || attempt == policy.max_attempts {
                        return Err(error);
                    }

                    let delay = policy.delay_for_attempt(attempt);
                    warn!(
                        "{} failed on attempt {}/{} with retryable error: {}. retry in {:?}",
                        operation_name, attempt, policy.max_attempts, error, delay
                    );
                    last_error = Some(error);
                    tokio::time::sleep(delay).await;
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            RPCErrors::ReasonError(format!(
                "{} failed without returning a concrete error",
                operation_name
            ))
        }))
    }

    pub fn set_service_healthy(&self, healthy: bool) {
        self.service_healthy.store(healthy, Ordering::Relaxed);
    }

    pub async fn update_service_instance_info(&self) -> Result<()> {
        let authentication = self.get_authentication_status().await;
        if authentication.state != RuntimeAuthState::Ready {
            return Err(authentication.error());
        }
        if !self.is_service() {
            return Ok(());
        }

        let now = buckyos_get_unix_timestamp();
        let last_update_service_info_time = self.last_update_service_info_time.read().await;
        if now - *last_update_service_info_time
            < crate::app_mgr::SERVICE_INSTANCE_INFO_UPDATE_INTERVAL
        {
            return Ok(());
        }
        drop(last_update_service_info_time);

        let device_config = self.device_config.as_ref().ok_or_else(|| {
            RPCErrors::ReasonError(
                "update_service_instance_info requires device_config for service runtime"
                    .to_string(),
            )
        })?;
        let node_did = device_config.id.clone();
        let node_id = device_config.name.clone();
        let instance_config = env::var("app_instance_config")
            .ok()
            .and_then(|raw| serde_json::from_str::<AppServiceInstanceConfig>(&raw).ok());
        let main_port = *self.main_service_port.read().await;
        let mut service_ports = HashMap::new();
        if main_port > 0 {
            service_ports.insert("www".to_string(), main_port);
        }
        let deployment = instance_config.map(|config| config.deployment);
        let instance_epoch = env::var("BUCKYOS_INSTANCE_EPOCH")
            .unwrap_or_else(|_| format!("process:{}", std::process::id()));
        let node_session_id = env::var("BUCKYOS_NODE_SESSION_ID")
            .unwrap_or_else(|_| format!("device:{}", device_config.id.to_string()));
        let service_instance_info = ServiceInstanceReportInfo {
            node_id: node_id.clone(),
            node_did,
            state: ServiceInstanceState::Started,
            service_ports: service_ports,
            last_update_time: now,
            start_time: now,
            pid: std::process::id(),
            deployment,
            instance_epoch,
            node_session_id,
            observed_at: now,
            expires_at: now.saturating_add(SERVICE_INSTANCE_INFO_UPDATE_INTERVAL * 3),
            health: if self.service_healthy.load(Ordering::Relaxed) {
                DeploymentHealth::Healthy
            } else {
                DeploymentHealth::Unhealthy
            },
            deployment_error: None,
        };

        let service_id = self.get_auth_target()?.canonical_id();
        let control_panel_client = self.get_control_panel_client().await?;
        control_panel_client
            .update_service_instance_info(&service_id, &node_id, &service_instance_info)
            .await?;
        let mut last_update_service_info_time = self.last_update_service_info_time.write().await;
        *last_update_service_info_time = now;
        info!("update service instance info,service_id:{}", service_id);
        Ok(())
    }

    pub async fn renew_token_from_verify_hub(&self) -> Result<()> {
        self.renew_token_ahead(RENEW_MARGIN_SECS).await
    }

    /// [`Self::renew_token_from_verify_hub`], also renewing a Verify Hub session
    /// token with less than `ahead_secs` left: a token lent to a child process
    /// has to last for the child's work, which the lender cannot renew for it.
    /// While Verify Hub does not answer, the session is lent with what it has left.
    pub async fn renew_token_ahead(&self, ahead_secs: u64) -> Result<()> {
        if self.session_lasts(ahead_secs).await {
            return Ok(());
        }
        Box::pin(self.renew_token(ahead_secs)).await
    }

    /// The keep-alive renewal, [`early_renewal_margin`] ahead of expiry.
    async fn renew_token_early(&self) -> Result<()> {
        let session_token = self.session_token.read().await.clone();
        let refresh_token = self.refresh_token.read().await.clone();
        self.renew_token(early_renewal_margin(&session_token, &refresh_token))
            .await
    }

    /// Whether the current Verify Hub session serves `margin_secs` more as it is.
    async fn session_lasts(&self, margin_secs: u64) -> bool {
        if self.authentication.read().await.is_terminal() {
            return false;
        }
        verify_hub_session_expiry(&self.session_token.read().await).is_some_and(|expires| {
            buckyos_get_unix_timestamp() < expires.saturating_sub(margin_secs)
        })
    }

    /// Renews when less than `ahead_secs` of the session is left. A retryable failure while
    /// the session still serves [`RENEW_MARGIN_SECS`] only defers the next try.
    async fn renew_token(&self, ahead_secs: u64) -> Result<()> {
        RENEWING.scope((), self.renew_token_locked(ahead_secs)).await
    }

    async fn renew_token_locked(&self, ahead_secs: u64) -> Result<()> {
        let _renewal = self.token_renewal.lock().await;
        let status = self.get_authentication_status().await;
        let now = buckyos_get_unix_timestamp();
        if self.renewal_deferred(now).await && self.session_lasts(RENEW_MARGIN_SECS).await {
            return Ok(());
        }
        if (status.is_terminal() && !self.logs_in_with_device_key())
            || status
                .next_retry_time
                .map(|retry| now < retry)
                .unwrap_or(false)
        {
            return Err(status.error());
        }
        let result = self
            .execute_retryable_operation(
                "renew_token_from_verify_hub",
                Self::renew_token_retry_policy(),
                || self.renew_token_from_verify_hub_once(ahead_secs),
            )
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(error) => {
                let now = buckyos_get_unix_timestamp();
                let retryable = !matches!(error, RPCErrors::TokenExpired(_))
                    && Self::is_retryable_error(&error);
                if retryable && self.session_lasts(RENEW_MARGIN_SECS).await {
                    self.record_background_task_failure(
                        RuntimeBackgroundTaskKind::RenewToken,
                        now,
                        &error,
                        Some(RuntimeErrorClass::Retryable),
                    )
                    .await;
                    return Ok(());
                }
                let denial = AccessDenial::from_rpc_error(&error);
                let denied = matches!(error, RPCErrors::NoPermission(_)) || denial.is_some();
                let class = if retryable || self.logs_in_with_device_key() {
                    RuntimeErrorClass::Retryable
                } else {
                    RuntimeErrorClass::NonRetryable
                };
                self.record_background_task_failure(
                    RuntimeBackgroundTaskKind::RenewToken,
                    now,
                    &error,
                    Some(class),
                )
                .await;
                let next_retry_time = self
                    .background_task_status
                    .read()
                    .await
                    .get(&RuntimeBackgroundTaskKind::RenewToken)
                    .and_then(|status| status.next_retry_time);
                *self.authentication.write().await = RuntimeAuthStatus {
                    state: if retryable {
                        RuntimeAuthState::RetryPending
                    } else if denied {
                        RuntimeAuthState::ReauthorizationRequired
                    } else {
                        RuntimeAuthState::Unavailable
                    },
                    last_error: Some(error.to_string()),
                    error_code: Some(if retryable {
                        "runtime_auth_retry_pending".to_string()
                    } else {
                        error
                            .detail()
                            .map(|detail| detail.code.clone())
                            .unwrap_or_else(|| "runtime_auth_unavailable".into())
                    }),
                    denial,
                    since: status.since.or(Some(now)),
                    next_retry_time,
                };
                Err(error)
            }
        }
    }

    /// Whether the last renewal failed and the next one is not due yet.
    async fn renewal_deferred(&self, now: u64) -> bool {
        self.background_task_status
            .read()
            .await
            .get(&RuntimeBackgroundTaskKind::RenewToken)
            .and_then(|status| status.next_retry_time)
            .is_some_and(|retry| now < retry)
    }

    async fn renew_token_from_verify_hub_once(&self, margin_secs: u64) -> Result<bool> {
        let auth_target = self.get_auth_target()?;
        let session_token_str = self.session_token.read().await.clone();
        if session_token_str.is_empty() {
            return Err(RPCErrors::InvalidToken("session token is missing".into()));
        }
        let real_session_token = RPCSessionToken::from_string(&session_token_str)?;
        let Some(expires) = real_session_token.exp else {
            return Ok(false);
        };
        let now = buckyos_get_unix_timestamp();
        let from_verify_hub = real_session_token.iss.as_deref() == Some(VERIFY_HUB_TOKEN_ISSUER);
        if from_verify_hub && now < expires.saturating_sub(margin_secs) {
            return Ok(false);
        }
        let assertion_expired = !from_verify_hub && expires <= now;
        let verify_hub_client = self.get_verify_hub_client().await?;
        let presented = if from_verify_hub {
            self.refresh_token_pair(&verify_hub_client).await
        } else if assertion_expired {
            Err(RPCErrors::InvalidToken("LoginAssertion expired".into()))
        } else {
            verify_hub_client
                .login_by_jwt(&session_token_str, auth_target.clone())
                .await
        };
        let token_pair = match presented {
            Err(error)
                if Self::is_credential_ended(&error)
                    && (assertion_expired || self.logs_in_with_device_key()) =>
            {
                warn!(
                    "{} cannot renew its session ({}), log in with a new assertion",
                    self.app_id, error
                );
                self.refresh_token.write().await.clear();
                *self.pending_refresh.lock().unwrap() = None;
                let (assertion, _) = self.create_local_login_jwt().await?;
                verify_hub_client
                    .login_by_jwt(&assertion, auth_target)
                    .await?
            }
            presented => presented?,
        };
        self.validate_token_pair(&token_pair)?;
        self.commit_token_pair(token_pair).await?;
        info!("renew session-token success");
        Ok(true)
    }

    async fn refresh_token_pair(&self, verify_hub_client: &VerifyHubClient) -> Result<TokenPair> {
        let refresh_token = self.refresh_token.read().await.clone();
        if refresh_token.is_empty() {
            return Err(RPCErrors::InvalidToken(
                "refresh token is missing; a new authorized login is required".into(),
            ));
        }
        let (was_pending, started) = {
            let mut pending = self.pending_refresh.lock().unwrap();
            let was_pending = pending.is_some();
            (was_pending, *pending.get_or_insert_with(Instant::now))
        };
        let mut timeout = Duration::from_secs(REFRESH_TIMEOUT_SECS);
        // Past the recovery window Verify Hub takes a refresh token it did rotate as reused and
        // ends the session. A service of this node logs in anew instead of asking. An App
        // cannot: if the token was rotated its successor is lost either way, and if it was not,
        // asking again is what brings the App back.
        if self.logs_in_with_device_key() {
            let left =
                Duration::from_secs(REFRESH_RECOVERY_SECONDS).saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(RPCErrors::InvalidToken(
                    "refresh outcome is unknown and the recovery window elapsed".into(),
                ));
            }
            timeout = timeout.min(left);
        }
        let response = tokio::time::timeout(
            timeout,
            verify_hub_client.refresh_token(&refresh_token),
        )
        .await
        .map_err(|_| {
            RPCErrors::ReasonError(
                "token renewal timed out; server rotation outcome is unknown".into(),
            )
        })?;
        if !was_pending && response.as_ref().is_err_and(is_refresh_unrotated) {
            *self.pending_refresh.lock().unwrap() = None;
        }
        response
    }

    /// The node's own services prove themselves with the device key. An App
    /// has no key: node-daemon signs its LoginAssertion when it starts it.
    fn logs_in_with_device_key(&self) -> bool {
        matches!(
            self.runtime_type,
            BuckyOSRuntimeType::Kernel
                | BuckyOSRuntimeType::KernelService
                | BuckyOSRuntimeType::FrameService
        )
    }

    /// Only a new login helps: the presented credential itself is over.
    fn is_credential_ended(error: &RPCErrors) -> bool {
        match AccessDenial::from_rpc_error(error) {
            Some(denial) => denial.reason == DenyReason::CredentialState,
            None => matches!(
                error,
                RPCErrors::InvalidToken(_) | RPCErrors::TokenExpired(_)
            ),
        }
    }

    fn validate_token_pair(&self, pair: &TokenPair) -> Result<()> {
        let target = self.get_auth_target()?;
        let session = RPCSessionToken::from_string(&pair.session_token)?;
        let refresh = RPCSessionToken::from_string(&pair.refresh_token)?;
        let session_claims = validate_verify_hub_token_claims(&session, TokenUse::Session)?;
        let refresh_claims = validate_verify_hub_token_claims(&refresh, TokenUse::Refresh)?;
        if session_claims.target != target || refresh_claims.target != target {
            return Err(RPCErrors::InvalidToken(
                "renewed token target does not match runtime identity".into(),
            ));
        }
        if session.sub != refresh.sub
            || session_claims.principal_kind != refresh_claims.principal_kind
            || session.extra.get("session") != refresh.extra.get("session")
            || (self.runtime_type == BuckyOSRuntimeType::AppService
                && session.sub.as_deref() != self.app_owner_id.as_deref())
        {
            return Err(RPCErrors::InvalidToken(
                "renewed token pair does not preserve the authenticated identity".into(),
            ));
        }
        if [session.exp, refresh.exp].iter().any(|expires| {
            expires
                .map(|expires| expires <= buckyos_get_unix_timestamp())
                .unwrap_or(true)
        }) {
            return Err(RPCErrors::InvalidToken(
                "renewed token pair is expired or has no expiration".into(),
            ));
        }
        Ok(())
    }

    async fn commit_token_pair(&self, pair: TokenPair) -> Result<()> {
        let mut session = self.session_token.clone().write_owned().await;
        let mut refresh = self.refresh_token.write().await;
        let mut authentication = self.authentication.write().await;
        let mut background = self.background_task_status.write().await;
        let status = background
            .entry(RuntimeBackgroundTaskKind::RenewToken)
            .or_insert_with(|| {
                RuntimeBackgroundTaskStatus::new(RuntimeBackgroundTaskKind::RenewToken)
            });
        let recovered = status.consecutive_failures > 0;
        *session = pair.session_token;
        *refresh = pair.refresh_token;
        *authentication = RuntimeAuthStatus::default();
        *self.pending_refresh.lock().unwrap() = None;
        status.error_class = None;
        status.consecutive_failures = 0;
        status.last_error = None;
        status.last_success_time = Some(buckyos_get_unix_timestamp());
        status.next_retry_time = None;
        status.degraded_since = None;
        if recovered {
            info!("runtime authentication recovered after token exchange");
        }
        drop(authentication);
        drop(background);
        if let Some(client) = self.system_config_client.get() {
            let client = client.clone();
            tokio::spawn(async move {
                client
                    .sync_session_token(Some(session.as_str()))
                    .await
                    .map_err(|error| RPCErrors::ReasonError(error.to_string()))
            })
            .await
            .map_err(|error| RPCErrors::ReasonError(format!("cached session token update failed: {error}")))??;
        }
        Ok(())
    }

    pub async fn replace_token_pair(&mut self, pair: TokenPair) -> Result<()> {
        self.validate_token_pair(&pair)?;
        let _renewal = self.token_renewal.lock().await;
        self.commit_token_pair(pair).await
    }

    async fn create_local_login_jwt(&self) -> Result<(String, RPCSessionToken)> {
        if self.app_id.is_empty() {
            return Err(RPCErrors::ReasonError("App id is not set".to_string()));
        }

        if self.runtime_type == BuckyOSRuntimeType::AppClient {
            if self.user_private_key.is_some() && self.user_id.is_some() {
                let (jwt, token) = generate_user_login_assertion(
                    self.user_id.as_ref().unwrap(),
                    self.app_id.as_str(),
                    self.user_private_key.as_ref().unwrap(),
                )?;
                return Ok((jwt, token));
            }
        }

        if let Some(device_config) = self.device_config.as_ref() {
            let device_private_key = match &self.device_private_key {
                Some(key) => Some(key.clone()),
                None if self.logs_in_with_device_key() => Some(
                    load_local_device_private_key(&device_config.id)
                        .map_err(RPCErrors::InvalidToken)?,
                ),
                None => None,
            };
            if let Some(device_private_key) = device_private_key {
                let subject_id = self.device_signed_login_subject(device_config.name.as_str())?;
                let (jwt, token) = generate_service_login_assertion(
                    subject_id,
                    self.app_id.as_str(),
                    device_config.name.as_str(),
                    &device_private_key,
                )?;
                return Ok((jwt, token));
            }
        }

        Err(RPCErrors::InvalidToken(
            "LoginAssertion expired and no local signing key is available; host authorization is required".to_string(),
        ))
    }

    async fn keep_alive() {
        let buckyos_api_runtime = match get_buckyos_api_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                warn!(
                    "buckyos-api-runtime is not initialized, skip keep_alive tick: {}",
                    error
                );
                return;
            }
        };
        let now = buckyos_get_unix_timestamp();

        if buckyos_api_runtime
            .should_run_background_task(RuntimeBackgroundTaskKind::RenewToken, now)
            .await
        {
            let _ = buckyos_api_runtime.renew_token_early().await;
        }

        if buckyos_api_runtime
            .should_run_background_task(RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo, now)
            .await
        {
            match buckyos_api_runtime.update_service_instance_info().await {
                Ok(()) => {
                    buckyos_api_runtime
                        .record_background_task_success(
                            RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo,
                            now,
                        )
                        .await;
                }
                Err(error) => {
                    buckyos_api_runtime
                        .record_background_task_failure(
                            RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo,
                            now,
                            &error,
                            Some(RuntimeErrorClass::Degraded),
                        )
                        .await;
                }
            }
        }

        if buckyos_api_runtime.is_service()
            && buckyos_api_runtime
                .should_run_background_task(RuntimeBackgroundTaskKind::RefreshTrustKeys, now)
                .await
        {
            // RBAC is initialized at login(). Avoid high-frequency remote RBAC reload here;
            // keepalive should prioritize stability and token/service liveness.
            match buckyos_api_runtime.refresh_trust_keys().await {
                Ok(()) => {
                    buckyos_api_runtime
                        .record_background_task_success(
                            RuntimeBackgroundTaskKind::RefreshTrustKeys,
                            now,
                        )
                        .await;
                }
                Err(error) => {
                    buckyos_api_runtime
                        .record_background_task_failure(
                            RuntimeBackgroundTaskKind::RefreshTrustKeys,
                            now,
                            &error,
                            Some(RuntimeErrorClass::Degraded),
                        )
                        .await;
                }
            }
        }
    }

    pub fn start_registered_tasks_if_needed(&'static self) {
        if !self.zone_id.is_valid() {
            info!("skip starting registered runtime tasks because zone_id is invalid");
            return;
        }

        if self.registered_tasks_started.swap(true, Ordering::SeqCst) {
            debug!("registered runtime tasks already started");
            return;
        }

        tokio::task::spawn(async move {
            let start = tokio::time::Instant::now() + Duration::from_secs(5);
            let mut timer = tokio::time::interval_at(start, Duration::from_secs(5));
            loop {
                timer.tick().await;
                BuckyOSRuntime::keep_alive().await;
            }
        });
    }

    pub async fn login(&mut self) -> Result<()> {
        let policy = Self::login_retry_policy();
        let mut last_error = None;
        for attempt in 1..=policy.max_attempts {
            match self.login_once().await {
                Ok(()) => return Ok(()),
                Err(error) => {
                    if !Self::is_retryable_error(&error) || attempt == policy.max_attempts {
                        return Err(error);
                    }
                    let delay = policy.delay_for_attempt(attempt);
                    warn!(
                        "login failed on attempt {}/{} with retryable error: {}. retry in {:?}",
                        attempt, policy.max_attempts, error, delay
                    );
                    last_error = Some(error);
                    tokio::time::sleep(delay).await;
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            RPCErrors::ReasonError("login failed without concrete error".to_string())
        }))
    }

    async fn login_once(&mut self) -> Result<()> {
        if !self.zone_id.is_valid()
            && !(self.runtime_type == BuckyOSRuntimeType::AppClient
                && self.resolve_appclient_gateway_host().is_some()
                && !self.session_token.read().await.trim().is_empty())
        {
            return Err(RPCErrors::ReasonError(
                "Zone id is not valid,api-runtime.login failed".to_string(),
            ));
        }

        let authenticated_session_token;
        if self.app_id.is_empty() {
            return Err(RPCErrors::ReasonError("App id is not set".to_string()));
        }

        if self.runtime_type == BuckyOSRuntimeType::FrameService
            || self.runtime_type == BuckyOSRuntimeType::KernelService
            || self.runtime_type == BuckyOSRuntimeType::Kernel
        {
            if self.device_config.is_none() {
                return Err(RPCErrors::ReasonError(
                    "Device config is not set!".to_string(),
                ));
            }
        }

        if let Err(error) = init_name_lib(&self.web3_bridges).await {
            warn!("name lib init failed: {error}");
        }

        // AppService processes receive a device-signed LoginAssertion from
        // node-daemon. Exchange it before the first system-config request;
        // system-config accepts only Verify Hub sessions (apart from the
        // narrowly scoped kernel bootstrap assertion).
        if self.runtime_type == BuckyOSRuntimeType::AppService {
            self.renew_token_from_verify_hub().await?;
        }

        authenticated_session_token = {
            let mut session_token = self.session_token.write().await;
            if session_token.is_empty() {
                let mut generated_session_token: Option<RPCSessionToken> = None;
                //info!("api-runtime: session token is empty,runtime_type:{:?},try to create session token by known private key",self.runtime_type);
                if self.runtime_type == BuckyOSRuntimeType::AppClient {
                    if self.user_private_key.is_some() && self.user_config.is_some() {
                        info!("api-runtime: session token is empty,runtime_type:{:?},try to create session token by user_private_key",self.runtime_type);
                        let (session_token_str, real_session_token) =
                            generate_user_login_assertion(
                                self.user_id.as_ref().unwrap(),
                                self.app_id.as_str(),
                                self.user_private_key.as_ref().unwrap(),
                            )?;
                        *session_token = session_token_str;
                        generated_session_token = Some(real_session_token);
                    }
                }

                if generated_session_token.is_none()
                    && self.device_private_key.is_some()
                    && self.device_config.is_some()
                    && session_token.is_empty()
                {
                    info!("buckyos-api-runtime: session token is empty,runtime_type:{:?},try to create session token by device_private_key",self.runtime_type);
                    let device_config = self.device_config.as_ref().unwrap();
                    let subject_id =
                        self.device_signed_login_subject(device_config.name.as_str())?;
                    let (session_token_str, real_session_token) = generate_service_login_assertion(
                        subject_id,
                        self.app_id.as_str(),
                        device_config.name.as_str(),
                        self.device_private_key.as_ref().unwrap(),
                    )?;
                    *session_token = session_token_str;
                    generated_session_token = Some(real_session_token);
                }

                if session_token.is_empty() {
                    return Err(RPCErrors::ReasonError(
                        "session_token is empty; runtime will not implicitly load the device private key".to_string(),
                    ));
                }
                drop(session_token);
                generated_session_token.ok_or(RPCErrors::ReasonError(
                    "session_token generated but parsed token is missing".to_string(),
                ))?
            } else {
                info!(
                    "buckyos-api-runtime: session token is set,runtime_type:{:?}",
                    self.runtime_type
                );
                let authenticated_session_token =
                    RPCSessionToken::from_string(session_token.as_str())?;
                drop(session_token);

                // info!("real_session_token: {:?}", authenticated_session_token);
                let appid = authenticated_session_token
                    .appid
                    .clone()
                    .unwrap_or("kernel".to_string());
                if appid != self.app_id {
                    warn!(
                        "Session token is not valid,aud(appid):{} != self.app_id:{}",
                        appid, self.app_id
                    );
                    return Err(RPCErrors::ReasonError(
                        "Session token is not valid".to_string(),
                    ));
                }
                if authenticated_session_token.iss.as_deref() == Some(VERIFY_HUB_TOKEN_ISSUER) {
                    let claims = validate_verify_hub_token_claims(
                        &authenticated_session_token,
                        TokenUse::Session,
                    )?;
                    if self.runtime_type == BuckyOSRuntimeType::AppClient {
                        self.resolve_appclient_identity(&claims.target)?;
                    }
                    let expected = self.get_auth_target()?;
                    if claims.target != expected {
                        return Err(RPCErrors::InvalidToken(format!(
                            "session token target {} does not match runtime target {}",
                            claims.target.canonical_key(),
                            expected.canonical_key(),
                        )));
                    }
                }
                authenticated_session_token
            }
        };

        info!("all config is checked,try to connect to control-panel and get zone config");
        //session token already set, try to connect to control-panel and get zone config
        let control_panel_client = self.get_control_panel_client().await?;
        let zone_config = control_panel_client.load_zone_config().await?;
        let zone_document = zone_config
            .zone_document()
            .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
        self.zone_id = zone_document.id.clone();
        self.zone_config = Some(zone_config);
        self.authenticated_user_id =
            BuckyOSRuntime::resolve_authenticated_user_id(&authenticated_session_token);
        info!("get zone config OK ,api-runtime: login success");

        if self.runtime_type == BuckyOSRuntimeType::KernelService
            || self.runtime_type == BuckyOSRuntimeType::FrameService
        {
            let rbac_config = self.get_current_rbac_config().await?;
            rbac::create_enforcer(rbac_config.model.as_str(), rbac_config.policy.as_str())
                .await
                .map_err(|error| {
                    RPCErrors::ReasonError(format!("init rbac enforcer failed: {}", error))
                })?;
            match self.refresh_trust_keys().await {
                Ok(()) => {
                    self.record_background_task_success(
                        RuntimeBackgroundTaskKind::RefreshTrustKeys,
                        buckyos_get_unix_timestamp(),
                    )
                    .await;
                    info!("refresh trust keys OK");
                }
                Err(error) => {
                    self.record_background_task_failure(
                        RuntimeBackgroundTaskKind::RefreshTrustKeys,
                        buckyos_get_unix_timestamp(),
                        &error,
                        Some(RuntimeErrorClass::Degraded),
                    )
                    .await;
                    warn!(
                        "refresh trust keys failed during login, runtime enters degraded mode: {}",
                        error
                    );
                }
            }
        }

        Ok(())
    }

    // pub async fn generate_session_token(&self) -> Result<String> {
    //     if self.session_token.read().await.is_empty() {
    //         if self.user_private_key.is_some() {
    //             let session_token = RPCSessionToken::generate_jwt_token(
    //                 self.user_id.as_ref().unwrap(),
    //                 self.app_id.as_str(),
    //                 self.user_id.clone(),
    //                 self.user_private_key.as_ref().unwrap()
    //             )?;
    //             let mut session_token_guard = self.session_token.write().await;
    //             *session_token_guard = session_token.clone();
    //             return Ok(session_token);
    //         } else if self.device_private_key.is_some() {
    //             if self.deivce_config.is_none() {
    //                 return Err(RPCErrors::ReasonError("Device config not set".to_string()));
    //             }
    //             if self.device_private_key.is_none() {
    //                 return Err(RPCErrors::ReasonError("Device private key not set".to_string()));
    //             }
    //             let device_uid= self.deivce_config.as_ref().unwrap().name.clone();
    //             let session_token = RPCSessionToken::generate_jwt_token(
    //                 device_uid.as_str(),
    //                 self.app_id.as_str(),
    //                 Some(device_uid.clone()),
    //                 self.device_private_key.as_ref().unwrap()
    //             )?;
    //             let mut session_token_guard = self.session_token.write().await;
    //             *session_token_guard = session_token.clone();
    //             return Ok(session_token);
    //         } else {
    //             return Err(RPCErrors::ReasonError("No private key found".to_string()));
    //         }
    //     } else {
    //         return Ok(self.session_token.read().await.clone());
    //     }
    // }

    pub async fn remove_trust_key(&self, kid: &str) -> Result<()> {
        let mut key_map = self.trust_keys.write().await;
        let remove_result = key_map.remove(kid);
        if remove_result.is_none() {
            return Err(RPCErrors::ReasonError(format!("kid {} not found", kid)));
        }
        Ok(())
    }

    async fn refresh_trust_keys(&self) -> Result<()> {
        if self.device_config.is_some() {
            let device_config = self.device_config.as_ref().unwrap();
            let device_key = device_config.get_auth_key(None);
            if device_key.is_some() {
                let kid = device_config.get_id().to_string();
                let key = device_key.as_ref().unwrap().0.clone();
                self.set_trust_key(kid.as_str(), &key).await?;
                debug!("set trust key - device_config.did: {}", kid);
                let kid = device_config.name.clone();
                self.set_trust_key(kid.as_str(), &key).await?;
                debug!("set trust key - device_config.name: {}", kid);
            }
        }

        //zone_config 中包含trust_keys
        if self.zone_config.is_some() {
            let zone_config = self.zone_config.as_ref().unwrap();
            let zone_document = zone_config
                .zone_document()
                .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;

            if zone_config.verify_hub_info.is_some() {
                let verify_hub_info = zone_config.verify_hub_info.as_ref().unwrap();
                let kid = "verify-hub".to_string();
                let key = DecodingKey::from_jwk(&verify_hub_info.public_key);
                if key.is_ok() {
                    self.set_trust_key(kid.as_str(), &key.unwrap()).await?;
                    debug!("set trust key - verify-hub");
                }
            } else {
                warn!("NO verfiy-hub publick key, system init with errors!");
            }

            if zone_document.owner.is_valid() {
                let owner_did = zone_document.owner.clone();
                if let Some(owner_key) = zone_document.get_default_key() {
                    let owner_public_key = DecodingKey::from_jwk(&owner_key).map_err(|err| {
                        error!("Failed to parse owner_public_key from zone_config: {}", err);
                        RPCErrors::ReasonError(err.to_string())
                    })?;
                    let _ = self.set_trust_key("root", &owner_public_key).await;
                    debug!("set trust key - root");
                    let _ = self
                        .set_trust_key(owner_did.to_string().as_str(), &owner_public_key)
                        .await;
                    let _ = self
                        .set_trust_key(owner_did.id.clone().as_str(), &owner_public_key)
                        .await;
                    let _ = self.set_trust_key("$default", &owner_public_key).await;
                    debug!(
                        "update owner_public_key [{}],[{}] to trust keys",
                        owner_did.to_string(),
                        owner_did.id
                    );
                }
            }
        }

        Ok(())
    }

    pub async fn set_trust_key(&self, kid: &str, key: &DecodingKey) -> Result<()> {
        let mut key_map = self.trust_keys.write().await;
        key_map.insert(kid.to_string(), key.clone());
        Ok(())
    }

    /// Verify an ordinary session token. Restricted sessions (Limited,
    /// External, sessions derived from them) are refused here unless the token
    /// targets this App runtime itself: a service opens a method to them with
    /// [`Self::verify_session_token_opened`] instead.
    pub async fn verify_trusted_session_token(&self, token_str: &str) -> Result<RPCSessionToken> {
        let token = self.verify_session_signature(token_str).await?;
        let ceiling = crate::token_session_ceiling(&token)?;
        if ceiling.restricted && !self.targets_this_app(&token)? {
            return Err(
                crate::AccessDenial::new(crate::DenyReason::SessionKindNotAllowed)
                    .at(self.app_id.clone(), "*")
                    .into_rpc_error(),
            );
        }
        Ok(token)
    }

    /// Verify a session token for a method opened to restricted sessions of
    /// `scope`; unrestricted sessions pass as with
    /// [`Self::verify_trusted_session_token`].
    pub async fn verify_session_token_opened(
        &self,
        token_str: &str,
        scope: crate::SessionScope,
    ) -> Result<RPCSessionToken> {
        let token = self.verify_session_signature(token_str).await?;
        let ceiling = crate::token_session_ceiling(&token)?;
        if !ceiling.allows(scope) {
            return Err(
                crate::AccessDenial::new(crate::DenyReason::SessionCeilingExceeded)
                    .at(self.app_id.clone(), scope.as_str())
                    .into_rpc_error(),
            );
        }
        Ok(token)
    }

    /// A restricted session reaches an App runtime when it targets exactly
    /// this App instance: App availability was decided when it was issued.
    fn targets_this_app(&self, token: &RPCSessionToken) -> Result<bool> {
        if self.runtime_type != BuckyOSRuntimeType::AppService {
            return Ok(false);
        }
        let claims = validate_verify_hub_token_claims(token, TokenUse::Session)?;
        Ok(match (&claims.target, self.get_app_instance_id()) {
            (AuthTarget::App { app_instance_id }, Ok(own)) => *app_instance_id == own,
            _ => false,
        })
    }

    async fn verify_session_signature(&self, token_str: &str) -> Result<RPCSessionToken> {
        let mut rpc_token = RPCSessionToken::from_string(token_str).map_err(|error| {
            RPCErrors::InvalidToken(format!("Invalid session token: {}", error))
        })?;
        if !rpc_token.is_self_verify() {
            return Err(RPCErrors::InvalidToken(
                "Session token is not valid".to_string(),
            ));
        }

        let raw_jwt = rpc_token.token.as_deref().ok_or(RPCErrors::InvalidToken(
            "Session token is missing raw JWT".to_string(),
        ))?;
        let header = jsonwebtoken::decode_header(raw_jwt).map_err(|error| {
            RPCErrors::InvalidToken(format!("JWT decode header error: {}", error))
        })?;
        let claims = decode_jwt_claim_without_verify(raw_jwt).map_err(|error| {
            RPCErrors::InvalidToken(format!("JWT claims decode error: {error}"))
        })?;
        if claims.get("iss").and_then(Value::as_str) != Some(VERIFY_HUB_TOKEN_ISSUER) {
            return Err(RPCErrors::InvalidToken(
                "ordinary session tokens must be issued by verify-hub".to_string(),
            ));
        }
        if header.kid.as_deref() != Some(VERIFY_HUB_TOKEN_ISSUER) {
            return Err(RPCErrors::InvalidToken(
                "verify-hub session token has an invalid kid".to_string(),
            ));
        }
        let kid = VERIFY_HUB_TOKEN_ISSUER.to_string();

        let mut decoding_key = {
            let key_map = self.trust_keys.read().await;
            key_map.get(&kid).cloned()
        };

        if decoding_key.is_none() {
            self.refresh_trust_keys().await?;
            decoding_key = {
                let key_map = self.trust_keys.read().await;
                key_map.get(&kid).cloned()
            };
        }

        let decoding_key =
            decoding_key.ok_or(RPCErrors::NoPermission(format!("kid {} not found", kid)))?;

        rpc_token
            .verify_by_key(&decoding_key)
            .map_err(|error| RPCErrors::InvalidToken(format!("JWT decode error: {}", error)))?;
        validate_verify_hub_token_claims(&rpc_token, TokenUse::Session)?;
        // A token signed for another Zone never passes here, whatever key it verifies with.
        if let Some(zone) = crate::token_zone(&rpc_token) {
            let issued_here = DID::from_str(zone).is_ok_and(|zone| {
                self.zone_id.is_valid() && crate::same_zone(&zone, &self.zone_id)
            });
            if !issued_here {
                return Err(RPCErrors::InvalidToken(
                    "session token was issued for another Zone".to_string(),
                ));
            }
        }

        if rpc_token.extra.contains_key("resource_share") {
            let target = crate::token_auth_target(&rpc_token)?;
            if !self
                .get_verify_hub_client()
                .await?
                .verify_token(token_str, Some(target))
                .await?
            {
                return Err(
                    crate::AccessDenial::new(crate::DenyReason::ResourceGrantMissing)
                        .into_rpc_error(),
                );
            }
        }
        Ok(rpc_token)
    }

    /// This node's device key for signing as the Zone (`<device did>#main_key`); `None` until
    /// [`Self::load_device_private_key`] ran.
    pub fn device_signer(&self) -> Option<crate::DeviceSigner> {
        let key = self.device_private_key.clone()?;
        let device = self.device_config.as_ref()?.id.clone();
        Some(crate::DeviceSigner::new(device, key))
    }

    pub async fn get_current_rbac_config(&self) -> Result<RbacConfig> {
        let system_config_client = self.get_system_config_client().await?;
        crate::load_current_rbac_config(system_config_client.as_ref()).await
    }

    //success return (userid,appid)
    pub async fn enforce(
        &self,
        req: &RPCRequest,
        action: &str,
        resource_path: &str,
    ) -> Result<(String, String)> {
        let token_str = req.token.as_deref().ok_or(RPCErrors::ParseRequestError(
            "Invalid params, session_token is none".to_string(),
        ))?;
        let token = self.verify_trusted_session_token(token_str).await?;
        self.enforce_verified(&token, action, resource_path).await
    }

    /// RBAC for a principal authenticated without a session token (S3 access
    /// keys of the bucket service): `userid` and its `app:<id>` / `system:<id>` key.
    pub async fn enforce_principal(
        &self,
        userid: &str,
        authorization_key: &str,
        resource_path: &str,
        action: &str,
    ) -> Result<bool> {
        let system_config_client = self.get_system_config_client().await?;
        crate::rbac_config::sync_rbac_enforcer(
            || crate::load_current_rbac_config(system_config_client.as_ref()),
            true,
        )
        .await?;
        Ok(rbac::enforce(userid, authorization_key, resource_path, action, None).await)
    }

    /// RBAC for a method opened to restricted sessions of `scope`.
    pub async fn enforce_opened(
        &self,
        req: &RPCRequest,
        action: &str,
        resource_path: &str,
        scope: crate::SessionScope,
    ) -> Result<(String, String)> {
        let token_str = req.token.as_deref().ok_or(RPCErrors::ParseRequestError(
            "Invalid params, session_token is none".to_string(),
        ))?;
        let token = self.verify_session_token_opened(token_str, scope).await?;
        self.enforce_verified(&token, action, resource_path).await
    }

    async fn enforce_verified(
        &self,
        token: &RPCSessionToken,
        action: &str,
        resource_path: &str,
    ) -> Result<(String, String)> {
        let userid = token
            .sub
            .as_deref()
            .ok_or_else(|| RPCErrors::InvalidToken("missing session subject".to_string()))?;
        let claims = validate_verify_hub_token_claims(&token, TokenUse::Session)?;
        let authorization_key = claims.target.authorization_key();
        let canonical_target = claims.target.canonical_key();

        let system_config_client = self.get_system_config_client().await?;
        crate::rbac_config::sync_rbac_enforcer(
            || crate::load_current_rbac_config(system_config_client.as_ref()),
            true,
        )
        .await?;

        let sudo = || {
            token
                .sudo
                .then(|| rbac::SudoMode::Sudo(RPCSessionToken::get_default_sudo_userid(userid)))
        };

        let mut result =
            rbac::enforce(userid, &authorization_key, resource_path, action, sudo()).await;
        if !result && claim_rbac_forced_refresh() {
            // The policy is cached for a few seconds; a grant written just
            // before this call (a new user, a changed role) is re-read once
            // before the request is denied.
            let rebuilt = crate::rbac_config::sync_rbac_enforcer(
                || async {
                    system_config_client
                        .invalidate_cache(crate::RBAC_POLICY_KEY)
                        .await;
                    crate::load_current_rbac_config(system_config_client.as_ref()).await
                },
                false,
            )
            .await?;
            if rebuilt {
                result =
                    rbac::enforce(userid, &authorization_key, resource_path, action, sudo()).await;
            }
        }
        if !result {
            return Err(RPCErrors::NoPermission(format!(
                "enforce failed,userid:{},appid:{},resource:{},action:{}",
                userid, authorization_key, resource_path, action
            )));
        }
        Ok((userid.to_string(), canonical_target))
    }

    //     pub async fn enable_zone_provider (_is_gateway: bool) -> Result<()> {
    //         let client = GLOBAL_NAME_CLIENT.get();
    //         if client.is_none() {
    //             let client = NameClient::new(NameClientConfig::default());
    //             client.add_provider(Box::new(ZONE_PROVIDER.clone()),None).await;
    //             let set_result = GLOBAL_NAME_CLIENT.set(client);
    //             if set_result.is_err() {
    //                 error!("Failed to set GLOBAL_NAME_CLIENT");
    //             }
    //         } else {
    //             let client = client.unwrap();
    //             client.add_provider(Box::new(ZONE_PROVIDER.clone()),None).await;
    //         }

    //         Ok(())
    //    }

    pub fn get_app_id(&self) -> String {
        self.app_id.clone()
    }

    pub fn get_owner_user_id(&self) -> Option<String> {
        self.app_owner_id.clone()
    }

    fn device_signed_login_subject<'a>(&'a self, device_name: &'a str) -> Result<&'a str> {
        if matches!(
            self.runtime_type,
            BuckyOSRuntimeType::Kernel
                | BuckyOSRuntimeType::KernelService
                | BuckyOSRuntimeType::FrameService
        ) {
            return Ok(device_name);
        }

        self.app_owner_id.as_deref().ok_or_else(|| {
            RPCErrors::ReasonError(
                "service owner_user_id is required for device-signed login".to_string(),
            )
        })
    }

    pub fn get_zone_config(&self) -> Option<&ZoneConfig> {
        self.zone_config.as_ref()
    }

    pub fn get_app_instance_id(&self) -> Result<AppInstanceId> {
        let app_id = AppId::parse(self.app_id.as_str()).map_err(RPCErrors::ReasonError)?;
        let owner_user_id = self.app_owner_id.clone().ok_or_else(|| {
            RPCErrors::ReasonError("owner_user_id is required for AppInstanceId".to_string())
        })?;
        AppInstanceId::new(app_id, owner_user_id).map_err(RPCErrors::ReasonError)
    }

    fn resolve_appclient_identity(&mut self, target: &AuthTarget) -> Result<()> {
        if target.appid_claim() != self.app_id {
            return Err(RPCErrors::InvalidToken(format!(
                "session token appid {} does not match runtime app_id {}",
                target.appid_claim(),
                self.app_id
            )));
        }
        if let Some(expected) = self.appclient_auth_target.as_ref() {
            if expected != target {
                return Err(RPCErrors::InvalidToken(format!(
                    "session token target {} does not match runtime target {}",
                    target.canonical_key(),
                    expected.canonical_key()
                )));
            }
        }
        if let AuthTarget::App { app_instance_id } = target {
            let owner = app_instance_id.owner_user_id();
            if self
                .app_owner_id
                .as_deref()
                .is_some_and(|expected| expected != owner)
            {
                return Err(RPCErrors::InvalidToken(format!(
                    "session token owner_user_id {} does not match runtime owner_user_id {}",
                    owner,
                    self.app_owner_id.as_deref().unwrap_or_default()
                )));
            }
            self.app_owner_id = Some(owner.to_string());
            if self.user_id.is_none() {
                self.user_id = self.app_owner_id.clone();
            }
            self.app_host_perfix = format!("{}-{}", self.app_id, owner);
        } else if self.app_owner_id.is_some() {
            return Err(RPCErrors::InvalidToken(
                "system session token does not match runtime application owner".to_string(),
            ));
        }
        self.appclient_auth_target = Some(target.clone());
        Ok(())
    }

    pub fn get_auth_target(&self) -> Result<AuthTarget> {
        if self.runtime_type == BuckyOSRuntimeType::AppClient {
            if let Some(target) = self.appclient_auth_target.as_ref() {
                return Ok(target.clone());
            }
        }
        match self.runtime_type {
            BuckyOSRuntimeType::AppService | BuckyOSRuntimeType::AppClient => {
                Ok(AuthTarget::app(self.get_app_instance_id()?))
            }
            BuckyOSRuntimeType::FrameService
            | BuckyOSRuntimeType::KernelService
            | BuckyOSRuntimeType::Kernel => Ok(AuthTarget::system(
                SystemServiceId::parse(self.app_id.as_str()).map_err(RPCErrors::ReasonError)?,
            )),
        }
    }

    pub async fn get_session_token(&self) -> String {
        if self.authentication.read().await.is_terminal() {
            return String::new();
        }
        let session_token = self.session_token_for_call().await;
        self.usable_session_token(session_token)
    }

    /// The token a call goes out with. A Verify Hub session that ran out (the machine slept,
    /// or Verify Hub did not answer in time) is renewed once first, so the call is not refused
    /// as if it lacked permission.
    async fn session_token_for_call(&self) -> String {
        let session_token = self.session_token.read().await.clone();
        let ran_out = verify_hub_session_expiry(&session_token).is_some_and(|expires| {
            buckyos_get_unix_timestamp() >= expires.saturating_sub(SESSION_USABLE_MARGIN_SECS)
        });
        if !ran_out || RENEWING.try_with(|_| ()).is_ok() {
            return session_token;
        }
        let _ = self.renew_token_from_verify_hub().await;
        self.session_token.read().await.clone()
    }

    fn usable_session_token(&self, session_token_str: String) -> String {
        let session_token = match RPCSessionToken::from_string(&session_token_str) {
            Ok(token) => token,
            Err(error) => {
                warn!(
                    "session token parse failed, fallback to raw token string: {}",
                    error
                );
                return session_token_str;
            }
        };
        if session_token.exp.is_some() {
            let exp = session_token.exp.unwrap();
            let now = buckyos_get_unix_timestamp();
            if now < exp.saturating_sub(SESSION_USABLE_MARGIN_SECS) {
                return session_token_str;
            } else {
                if session_token.iss.as_deref() != Some(VERIFY_HUB_TOKEN_ISSUER) {
                    if let (Some(device_private_key), Some(device_config)) = (
                        self.device_private_key.as_ref(),
                        self.device_config.as_ref(),
                    ) {
                        let subject_id =
                            match self.device_signed_login_subject(device_config.name.as_str()) {
                                Ok(subject_id) => subject_id,
                                Err(error) => {
                                    warn!("resolve device-signed login subject failed: {}", error);
                                    return "".to_string();
                                }
                            };
                        let jwt_result = generate_service_login_assertion(
                            subject_id,
                            self.app_id.as_str(),
                            device_config.name.as_str(),
                            device_private_key,
                        )
                        .map_err(|e| {
                            error!("generate session token failed! {}", e);
                        });
                        if jwt_result.is_ok() {
                            let (new_session_token_str, _new_session_token) = jwt_result.unwrap();
                            return new_session_token_str;
                        }
                    }
                }
                warn!("session-token expired!");
                return "".to_string();
            }
        }
        warn!("use a session-token without expiration, it will be a BUG?");
        return session_token_str;
    }

    pub fn get_data_folder(&self) -> Result<PathBuf> {
        match self.runtime_type {
            BuckyOSRuntimeType::AppClient => Err(self.unsupported_error("get_data_folder")),
            BuckyOSRuntimeType::AppService => Ok(self
                .buckyos_root_dir
                .join("data")
                .join(self.user_id.clone().ok_or_else(|| {
                    RPCErrors::ReasonError(
                        "AppService get_data_folder requires resolved user_id".to_string(),
                    )
                })?)
                .join(self.app_id.clone())),
            BuckyOSRuntimeType::FrameService
            | BuckyOSRuntimeType::KernelService
            | BuckyOSRuntimeType::Kernel => {
                Ok(self.buckyos_root_dir.join("data").join(self.app_id.clone()))
            }
        }
    }

    pub fn get_cache_folder(&self) -> Result<PathBuf> {
        match self.runtime_type {
            BuckyOSRuntimeType::AppClient => Err(self.unsupported_error("get_cache_folder")),
            BuckyOSRuntimeType::AppService => Ok(self
                .buckyos_root_dir
                .join("cache")
                .join(self.user_id.clone().ok_or_else(|| {
                    RPCErrors::ReasonError(
                        "AppService get_cache_folder requires resolved user_id".to_string(),
                    )
                })?)
                .join(self.app_id.clone())),
            BuckyOSRuntimeType::FrameService
            | BuckyOSRuntimeType::KernelService
            | BuckyOSRuntimeType::Kernel => Ok(self
                .buckyos_root_dir
                .join("cache")
                .join(self.app_id.clone())),
        }
    }

    pub fn get_local_cache_folder(&self) -> Result<PathBuf> {
        match self.runtime_type {
            BuckyOSRuntimeType::AppClient => Err(self.unsupported_error("get_local_cache_folder")),
            BuckyOSRuntimeType::AppService => Ok(self
                .buckyos_root_dir
                .join("tmp")
                .join(self.user_id.clone().ok_or_else(|| {
                    RPCErrors::ReasonError(
                        "AppService get_local_cache_folder requires resolved user_id".to_string(),
                    )
                })?)
                .join(self.app_id.clone())),
            BuckyOSRuntimeType::FrameService
            | BuckyOSRuntimeType::KernelService
            | BuckyOSRuntimeType::Kernel => {
                Ok(self.buckyos_root_dir.join("tmp").join(self.app_id.clone()))
            }
        }
    }

    // 获得与物理逻辑磁盘绑定的本地存储目录，存储的可靠性和特性由物理磁盘决定
    //目录原理上是  disk_id/service_instance_id/
    pub fn get_lcoal_storage_folder(&self, disk_id: Option<String>) -> Result<PathBuf> {
        if self.runtime_type == BuckyOSRuntimeType::KernelService
            || self.runtime_type == BuckyOSRuntimeType::FrameService
        {
            if disk_id.is_some() {
                let disk_id = disk_id.unwrap();
                return Ok(self
                    .buckyos_root_dir
                    .join("local")
                    .join(disk_id)
                    .join(self.app_id.clone()));
            } else {
                return Ok(self
                    .buckyos_root_dir
                    .join("local")
                    .join(self.app_id.clone()));
            }
        } else {
            Err(self.unsupported_error("get_lcoal_storage_folder"))
        }
    }

    pub fn get_root_pkg_env_path() -> PathBuf {
        get_buckyos_service_local_data_dir("node_daemon").join("root_pkg_env")
    }

    fn get_my_settings_path(&self) -> Result<String> {
        match self.runtime_type {
            BuckyOSRuntimeType::AppClient => Err(self.unsupported_error("get_my_settings_path")),
            BuckyOSRuntimeType::AppService => Ok(format!(
                "users/{}/apps/{}/settings",
                self.user_id.as_ref().ok_or_else(|| {
                    RPCErrors::ReasonError(
                        "AppService get_my_settings_path requires resolved user_id".to_string(),
                    )
                })?,
                self.app_id.as_str()
            )),
            BuckyOSRuntimeType::FrameService
            | BuckyOSRuntimeType::KernelService
            | BuckyOSRuntimeType::Kernel => {
                Ok(format!("services/{}/settings", self.app_id.as_str()))
            }
        }
    }

    pub async fn get_my_settings(&self) -> Result<serde_json::Value> {
        let system_config_client = self.get_system_config_client().await?;
        let settiing_path = self.get_my_settings_path()?;
        let result_value = system_config_client
            .get(settiing_path.as_str())
            .await
            .map_err(|e| {
                error!("get settings failed! err:{}", e);
                RPCErrors::ReasonError(format!("get settings failed! err:{}", e))
            })?;
        let settings: serde_json::Value = serde_json::from_str(result_value.value.as_str())
            .map_err(|e| {
                error!("parse settings failed! err:{}", e);
                RPCErrors::ReasonError(format!("parse settings failed! err:{}", e))
            })?;
        Ok(settings)
    }

    pub async fn update_my_settings(
        &self,
        json_path: &str,
        settings: serde_json::Value,
    ) -> Result<()> {
        let system_config_client = self.get_system_config_client().await?;
        let settiing_path = self.get_my_settings_path()?;
        let settings_str = serde_json::to_string(&settings).map_err(|e| {
            error!("serialize settings failed! err:{}", e);
            RPCErrors::ReasonError(format!("serialize settings failed! err:{}", e))
        })?;

        system_config_client
            .set_by_json_path(settiing_path.as_str(), json_path, settings_str.as_str())
            .await
            .map_err(|e| {
                error!("update settings failed! err:{}", e);
                RPCErrors::ReasonError(format!("update settings failed! err:{}", e))
            })?;

        Ok(())
    }

    pub async fn update_all_my_settings(&self, settings: serde_json::Value) -> Result<()> {
        let system_config_client = self.get_system_config_client().await?;
        let settiing_path = self.get_my_settings_path()?;
        let settings_str = serde_json::to_string(&settings).map_err(|e| {
            error!("serialize settings failed! err:{}", e);
            RPCErrors::ReasonError(format!("serialize settings failed! err:{}", e))
        })?;
        system_config_client
            .set(settiing_path.as_str(), settings_str.as_str())
            .await
            .map_err(|e| {
                error!("update settings failed! err:{}", e);
                RPCErrors::ReasonError(format!("update settings failed! err:{}", e))
            })?;
        Ok(())
    }

    pub fn get_my_sys_config_path(&self, config_name: &str) -> String {
        match self.runtime_type {
            BuckyOSRuntimeType::AppClient | BuckyOSRuntimeType::AppService => format!(
                "users/{}/apps/{}/{}",
                self.user_id.as_deref().unwrap_or(""),
                self.app_id.as_str(),
                config_name
            ),
            BuckyOSRuntimeType::FrameService
            | BuckyOSRuntimeType::KernelService
            | BuckyOSRuntimeType::Kernel => {
                format!("services/{}/{}", self.app_id.as_str(), config_name)
            }
        }
    }

    pub fn is_ood(&self) -> bool {
        if self.device_config.is_some() {
            let device_config = self.device_config.as_ref().unwrap();
            if device_config.device_type == "ood" {
                return true;
            }
        }

        return false;
    }

    pub async fn get_system_control_panel_client(&self) -> Result<ControlPanelClient> {
        let system_config_client = self.get_system_config_client().await?;
        let client = ControlPanelClient::from_shared(system_config_client);
        Ok(client)
    }

    /// Host of this runtime's node gateway (loopback, or the docker host
    /// gateway inside a container).
    pub fn get_local_gateway_host(&self) -> String {
        self.resolve_local_service_host()
    }

    fn resolve_local_service_host(&self) -> String {
        match self.runtime_type {
            BuckyOSRuntimeType::AppClient => self
                .resolve_appclient_gateway_host()
                .unwrap_or_else(|| "127.0.0.1".to_string()),
            BuckyOSRuntimeType::AppService | BuckyOSRuntimeType::FrameService => {
                let configured_host = env::var(BUCKYOS_HOST_GATEWAY_ENV).ok();
                resolve_container_gateway_host(configured_host.as_deref())
            }
            _ => "127.0.0.1".to_string(),
        }
    }

    /// A node of the runtime's Zone answers for the Zone on its own gateway,
    /// where nothing has to resolve the Zone's host name.
    fn resolve_appclient_gateway_host(&self) -> Option<String> {
        env::var(BUCKYOS_HOST_GATEWAY_ENV)
            .ok()
            .filter(|host| !host.trim().is_empty())
            .map(|host| resolve_container_gateway_host(Some(host.as_str())))
            .or_else(|| {
                (self.local_node_zone.as_ref() == Some(&self.zone_id))
                    .then(|| Ipv4Addr::LOCALHOST.to_string())
            })
    }

    fn get_appclient_service_url(&self, service_name: &str, https_only: bool) -> String {
        if let Some(host) = self.resolve_appclient_gateway_host() {
            return format!(
                "http://{}:{}/kapi/{}",
                host, self.node_gateway_port, service_name
            );
        }
        format!(
            "{}://{}/kapi/{}",
            if https_only { "https" } else { "http" },
            self.zone_id.to_host_name(),
            service_name
        )
    }

    /// Compute the URL used to reach the zone's `system_config` service for
    /// the current runtime type. Exposed so that callers (e.g. control_panel
    /// handlers that want to forward the caller's RPC session token) can
    /// construct a fresh `SystemConfigClient` with their own auth token.
    pub fn get_system_config_url(&self) -> String {
        match self.runtime_type {
            BuckyOSRuntimeType::AppClient => {
                self.get_appclient_service_url("system_config", self.force_https)
            }
            BuckyOSRuntimeType::AppService | BuckyOSRuntimeType::FrameService => {
                format!(
                    "http://{}:{}/kapi/system_config",
                    self.resolve_local_service_host(),
                    DEFAULT_NODE_GATEWAY_PORT
                )
            }
            BuckyOSRuntimeType::Kernel | BuckyOSRuntimeType::KernelService => {
                // 非 OOD Kernel（ZoneGateway / 普通 Node）本机不跑 system_config 服务，
                // 必须通过本机 cyfs-gateway 转发到 OOD。
                let port = if self.is_ood() {
                    3200
                } else {
                    DEFAULT_NODE_GATEWAY_PORT
                };
                format!(
                    "http://{}:{}/kapi/system_config",
                    self.resolve_local_service_host(),
                    port
                )
            }
        }
    }

    pub async fn get_system_config_client(&self) -> Result<Arc<SystemConfigClient>> {
        let url = self.get_system_config_url();

        //let url = self.get_zone_service_url("system_config",self.force_https)?;
        let authentication = self.authentication.read().await;
        if authentication.is_terminal() {
            return Err(authentication.error());
        }
        drop(authentication);
        let session_token = self.usable_session_token(self.session_token_for_call().await);
        let client = self
            .system_config_client
            .get_or_try_init(|| async {
                Ok(Arc::new(SystemConfigClient::new(
                    Some(url.as_str()),
                    Some(session_token.as_str()),
                )))
            })
            .await?;
        client
            .sync_session_token(Some(session_token.as_str()))
            .await
            .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;
        debug!("get system config client OK,url:{}", url);
        Ok(client.clone())
    }

    /// Returns whether the Zone-wide BuckyOS developer mode is currently enabled.
    pub async fn is_buckyos_dev_mode_enabled(&self) -> Result<bool> {
        self.get_system_config_client()
            .await?
            .is_buckyos_dev_mode_enabled()
            .await
            .map_err(|error| RPCErrors::ReasonError(error.to_string()))
    }

    /// Returns a short-session client bound to the runtime session token that is
    /// valid at the time this method is called.
    ///
    /// Do not cache the returned client in long-lived services. Acquire a new
    /// client from the runtime for each operation unless the caller explicitly
    /// owns and refreshes the client's token.
    pub async fn get_task_mgr_client(&self) -> Result<TaskManagerClient> {
        let krpc_client = self.get_zone_service_krpc_client("task-manager").await?;
        let client = TaskManagerClient::new(krpc_client);
        Ok(client)
    }

    /// Waits for a task without retaining a short-session TaskManager client.
    /// Every authoritative task read acquires a new client with the runtime's
    /// current session token.
    pub async fn wait_for_task_end_kevent(&self, task_id: &str) -> Result<Task> {
        const FIRST_SWEEP_INTERVAL: Duration = Duration::from_millis(500);
        const STEADY_SWEEP_INTERVAL: Duration = Duration::from_secs(30);

        let kevent = match self.get_kevent_client().await {
            Ok(client) => match client
                .create_event_reader(vec![task_mgr_task_event_path(task_id)])
                .await
            {
                Ok(reader) => Some((client, reader)),
                Err(err) => {
                    warn!(
                        "runtime.wait_for_task_end_kevent: subscribe failed (task_id={}): {}; polling only",
                        task_id, err
                    );
                    None
                }
            },
            Err(err) => {
                warn!(
                    "runtime.wait_for_task_end_kevent: get_kevent_client failed (task_id={}): {}; polling only",
                    task_id, err
                );
                None
            }
        };

        let task = self.get_task_mgr_client().await?.get_task(task_id).await?;
        if task.phase.is_terminal() {
            return Ok(task);
        }

        let mut interval = FIRST_SWEEP_INTERVAL;
        loop {
            match kevent.as_ref() {
                Some((_client, reader)) => {
                    let _ = reader.pull_event(Some(interval.as_millis() as u64)).await;
                }
                None => tokio::time::sleep(interval).await,
            }
            let task = self.get_task_mgr_client().await?.get_task(task_id).await?;
            if task.phase.is_terminal() {
                return Ok(task);
            }
            interval = if kevent.is_some() {
                STEADY_SWEEP_INTERVAL
            } else {
                FIRST_SWEEP_INTERVAL
            };
        }
    }

    /// Wait until the notification `notify_id` is closed (answered,
    /// dismissed, expired, canceled) or `deadline_ms` passes, and return its
    /// latest view either way. An `input` is followed through its task's
    /// kevent; polling backs it up.
    pub async fn wait_notify(&self, notify_id: &str, deadline_ms: u64) -> Result<NotifyView> {
        let first = self
            .get_msg_center_client()
            .await?
            .notify_get(notify_id)
            .await?;
        let reader = match first.task_id.as_deref() {
            Some(task_id) => match self.get_kevent_client().await {
                Ok(client) => client
                    .create_event_reader(vec![task_mgr_task_event_path(task_id)])
                    .await
                    .ok()
                    .map(|reader| (client, reader)),
                Err(_) => None,
            },
            None => None,
        };
        wait_notify_loop(
            || async {
                self.get_msg_center_client()
                    .await?
                    .notify_get(notify_id)
                    .await
            },
            deadline_ms,
            |d| {
                let reader = reader.as_ref();
                async move {
                    match reader {
                        Some((_client, reader)) => {
                            let _ = reader.pull_event(Some(d.as_millis() as u64)).await;
                        }
                        None => tokio::time::sleep(d).await,
                    }
                }
            },
        )
        .await
    }

    /// Answer an `input` as this runtime's user (or dismiss it); for a
    /// `notice` acknowledge or dismiss it. Returns the final view: when
    /// someone else answered first, theirs.
    pub async fn answer_notify(&self, notify_id: &str, answer: NotifyAnswer) -> Result<NotifyView> {
        let msg_center = self.get_msg_center_client().await?;
        let view = msg_center.notify_get(notify_id).await?;
        match view.kind {
            NotifyKind::Notice => {
                if answer.dismiss {
                    msg_center.notify_dismiss(notify_id).await
                } else {
                    msg_center.notify_ack(notify_id, None).await
                }
            }
            NotifyKind::Input => {
                let task_id = view.task_id.clone().ok_or_else(|| {
                    RPCErrors::ReasonError(format!("notification {notify_id} has no task"))
                })?;
                if view.status.is_closed() {
                    return Ok(view);
                }
                answer
                    .validate(&view.prompt)
                    .map_err(RPCErrors::ParseRequestError)?;
                let submitted_by = self
                    .user_id
                    .clone()
                    .or_else(|| self.app_owner_id.clone())
                    .unwrap_or_default();
                commit_notify_answer(
                    &self.get_task_mgr_client().await?,
                    &task_id,
                    &answer,
                    &submitted_by,
                    buckyos_get_unix_timestamp() * 1000,
                )
                .await?;
                msg_center.notify_get(notify_id).await
            }
        }
    }

    /// Returns a short-session Task Dispatch Center client. Acquire it again
    /// from the runtime for each operation instead of keeping it in long-lived
    /// state. The dispatcher shares the task-manager process/port (one
    /// deployment unit) but is a separate RPC surface, so the URL is resolved
    /// through the task-manager service entry and only the kapi path segment
    /// differs.
    pub async fn get_task_dispatcher_client(&self) -> Result<TaskDispatcherClient> {
        let url = self
            .get_zone_service_url(TASK_MANAGER_SERVICE_NAME, self.force_https)
            .await?;
        let url = url.replace(
            &format!("/kapi/{}", TASK_MANAGER_SERVICE_NAME),
            &format!("/kapi/{}", TASK_DISPATCHER_SERVICE_NAME),
        );
        let krpc_client = kRPC::new_with_timeout_secs(
            &url,
            Some(self.session_token_for_call().await),
            DEFAULT_KRPC_TIMEOUT_SECS,
        );
        Ok(TaskDispatcherClient::new(krpc_client))
    }

    /// The process-wide KEvent client, bound to this runtime's `app_id`.
    ///
    /// This is the only supported way to obtain one: the transport depends on
    /// where the process runs, and business code has no business knowing about
    /// `BUCKYOS_KEVENT_DAEMON_ADDR`, host gateways or ring-buffer paths.
    ///
    /// * `AppService` / `FrameService` run inside containers, cannot reach the
    ///   host's ring buffer, and therefore talk to node-daemon's native bridge.
    ///   (node-daemon is their loader, so it is always the right peer.)
    /// * Everything else runs beside node-daemon on the host and uses the
    ///   shared ring buffer.
    ///
    /// It is a *singleton*: each client owns a ring-dispatch thread or a set
    /// of TCP connections, so handing out a fresh one per call would leak a
    /// thread (or a connection) per caller — `wait_for_task_end_kevent` alone
    /// would burn one per wait.
    pub async fn get_kevent_client(&self) -> Result<KEventClient> {
        let client = self
            .kevent_client
            .get_or_try_init(|| async { self.build_kevent_client() })
            .await?;
        Ok(client.clone())
    }

    /// The HTTP side of this node's KEvent service.
    pub fn local_kevent_url(&self, path: &str) -> String {
        format!("http://{}:{}{}", self.resolve_local_service_host(), crate::KEVENT_SERVICE_MAIN_PORT, path)
    }

    fn build_kevent_client(&self) -> Result<KEventClient> {
        let source_node = self.app_id.as_str();
        match self.runtime_type {
            BuckyOSRuntimeType::AppService | BuckyOSRuntimeType::FrameService => {
                let configured_endpoint = env::var(BUCKYOS_KEVENT_DAEMON_ADDR_ENV).ok();
                let endpoint = resolve_kevent_daemon_endpoint(
                    configured_endpoint.as_deref(),
                    &self.resolve_local_service_host(),
                );
                info!(
                    "kevent client for {} uses daemon bridge at {}",
                    source_node, endpoint
                );
                KEventClient::new_daemon_bridge(source_node, endpoint)
                    .map_err(|err| RPCErrors::ReasonError(err.to_string()))
            }
            _ => KEventClient::new_shared_memory(source_node).map_err(|err| {
                RPCErrors::ReasonError(format!(
                    "kevent shared memory transport unavailable for {}: {}",
                    source_node, err
                ))
            }),
        }
    }

    /// Returns a short-session client. Acquire it again from the runtime for
    /// each operation instead of keeping it in long-lived state.
    pub async fn get_aicc_client(&self) -> Result<AiccClient> {
        let krpc_client = self
            .get_zone_service_krpc_client_with_default_timeout(
                AICC_SERVICE_SERVICE_NAME,
                Some(DEFAULT_AICC_KRPC_TIMEOUT_SECS),
            )
            .await?;
        let client = AiccClient::new(krpc_client);
        Ok(client)
    }

    /// Returns a short-session client of the bucket service (nfs-server).
    pub async fn get_bucket_client(&self) -> Result<crate::BucketClient> {
        let krpc_client = self
            .get_zone_service_krpc_client(NFS_SERVER_SERVICE_NAME)
            .await?;
        Ok(crate::BucketClient::new(krpc_client))
    }

    /// Returns a short-session client. Acquire it again from the runtime for
    /// each operation instead of keeping it in long-lived state.
    pub async fn get_msg_center_client(&self) -> Result<MsgCenterClient> {
        let krpc_client = self
            .get_zone_service_krpc_client(MSG_CENTER_SERVICE_NAME)
            .await?;
        let client = MsgCenterClient::new(krpc_client);
        Ok(client)
    }

    /// Returns a short-session client. Acquire it again from the runtime for
    /// each operation instead of keeping it in long-lived state.
    pub async fn get_msg_queue_client(&self) -> Result<MsgQueueClient> {
        let krpc_client = self.get_zone_service_krpc_client(KMSG_SERVICE_NAME).await?;
        Ok(MsgQueueClient::new_krpc(Box::new(krpc_client)))
    }

    /// Returns a short-session client. Acquire it again from the runtime for
    /// each operation instead of keeping it in long-lived state.
    pub async fn get_scheduler_client(&self) -> Result<SchedulerClient> {
        let krpc_client = self.get_zone_service_krpc_client("scheduler").await?;
        let client = SchedulerClient::new(krpc_client);
        Ok(client)
    }

    /// Returns a short-session client. Acquire it again from the runtime for
    /// each operation instead of keeping it in long-lived state.
    pub async fn get_workflow_service_client(&self) -> Result<WorkflowServiceClient> {
        let krpc_client = self
            .get_zone_service_krpc_client(WORKFLOW_SERVICE_NAME)
            .await?;
        Ok(WorkflowServiceClient::new(krpc_client))
    }

    pub async fn get_control_panel_client(&self) -> Result<ControlPanelClient> {
        let system_config_client = self.get_system_config_client().await?;
        let client = ControlPanelClient::from_shared(system_config_client);
        Ok(client)
    }

    /// Returns a short-session client. Acquire it again from the runtime for
    /// each operation instead of keeping it in long-lived state.
    pub async fn get_verify_hub_client(&self) -> Result<VerifyHubClient> {
        // Service discovery reads system-config with this runtime's session.
        // An App has none before its first exchange, and nobody has one once
        // it expired (the machine slept): the NodeGateway route needs neither.
        let krpc_client = if self.runtime_type == BuckyOSRuntimeType::AppService {
            self.gateway_verify_hub_client()
        } else {
            match self.get_zone_service_krpc_client("verify-hub").await {
                Err(error) if self.logs_in_with_device_key() => {
                    debug!("discover verify-hub failed, use the NodeGateway: {error}");
                    self.gateway_verify_hub_client()
                }
                discovered => discovered?,
            }
        };
        let client = VerifyHubClient::new(krpc_client);
        Ok(client)
    }

    fn gateway_verify_hub_client(&self) -> kRPC {
        kRPC::new_with_timeout_secs(
            &self.gateway_verify_hub_url(),
            None,
            DEFAULT_KRPC_TIMEOUT_SECS,
        )
    }

    fn gateway_verify_hub_url(&self) -> String {
        format!(
            "http://{}:{}/kapi/verify-hub",
            self.resolve_local_service_host(),
            self.node_gateway_port
        )
    }

    /// Returns a short-session client. Acquire it again from the runtime for
    /// each operation instead of keeping it in long-lived state.
    pub async fn get_repo_client(&self) -> Result<RepoClient> {
        let krpc_client = self
            .get_zone_service_krpc_client(REPO_SERVICE_SERVICE_NAME)
            .await?;
        Ok(RepoClient::new(krpc_client))
    }

    /// Returns a short-session client. Acquire it again from the runtime for
    /// each operation instead of keeping it in long-lived state.
    pub async fn get_opendan_client(&self) -> Result<OpenDanClient> {
        let krpc_client = self
            .get_zone_service_krpc_client(OPENDAN_SERVICE_NAME)
            .await?;
        Ok(OpenDanClient::new(krpc_client))
    }

    /// The `/ndn/` URL of an object: a process of this Zone reads through its
    /// NodeGateway; `zone` names another Zone, read at `https://<zone>`.
    pub fn ndn_read_url(&self, zone: Option<&str>, obj_id: &ndn_lib::ObjId, hint: Option<&ndn_lib::NdnHint>) -> String {
        let origin = match zone {
            Some(zone) => format!("https://{zone}"),
            None => format!("http://{}:{}", self.resolve_local_service_host(), self.node_gateway_port),
        };
        crate::ndn_read_url(&origin, &obj_id.to_string(), hint)
    }

    //return (url,is_local)
    pub async fn get_kernel_service_url(&self, service_name: &str) -> Result<(String, bool)> {
        // get service info from system_config
        if self.device_config.is_none() {
            warn!("access kernel service need set device_config");
            return Err(RPCErrors::ReasonError(
                "access kernel service need set device_config".to_string(),
            ));
        }
        let local_service_host = self.resolve_local_service_host();
        let control_panel_client = self.get_system_control_panel_client().await?;
        let service_info = control_panel_client.get_services_info(service_name).await?;
        // select best instance
        let local_node = service_info
            .node_list
            .get(self.device_config.as_ref().unwrap().name.as_str());
        if local_node.is_some() {
            let local_node = local_node.unwrap();
            if local_node.node_did == self.device_config.as_ref().unwrap().id {
                if local_node.state == ServiceInstanceState::Started {
                    if let Some(port) = Self::resolve_service_port(local_node, "www") {
                        //短路：直接连在本机的Service 服务的 实际端口，绕过node-gateway转发
                        return Ok((
                            format!(
                                "http://{}:{}/kapi/{}",
                                local_service_host, port, service_name
                            ),
                            true,
                        ));
                    }
                } else {
                    warn!(
                        "local node {} is not started",
                        local_node.node_did.to_string()
                    );
                }
            }
        } else {
            warn!(
                "local node {} is not found",
                self.device_config.as_ref().unwrap().name.as_str()
            );
        }

        //通过本机的node-gatewa 转发，局域网的即使可以直连也要通过rtcp,局域网的明文流量也并不安全。
        return Ok((
            format!(
                "http://{}:{}/kapi/{}",
                local_service_host, DEFAULT_NODE_GATEWAY_PORT, service_name
            ),
            false,
        ));
    }

    fn resolve_service_port(_node_info: &ServiceNode, _service_name: &str) -> Option<u16> {
        return _node_info.service_port.get(_service_name).cloned();
    }

    //if http_only is false, return the url with tunnel protocol
    //这里有一个隐含的假设：所有的Service通过http path就能区分
    //因为调整了hostname,所以通过二级域名区分appid在这里就看不到了
    pub async fn get_zone_service_url(
        &self,
        service_name: &str,
        https_only: bool,
    ) -> Result<String> {
        match self.runtime_type {
            BuckyOSRuntimeType::AppClient => {
                return Ok(self.get_appclient_service_url(service_name, https_only));
            }
            BuckyOSRuntimeType::AppService | BuckyOSRuntimeType::FrameService => {
                if [NFS_SERVER_SERVICE_NAME, AIWORKSPACE_SERVICE_NAME].contains(&service_name) {
                    return Ok(format!(
                        "http://{}:{}/kapi/{}",
                        self.resolve_local_service_host(),
                        self.node_gateway_port,
                        service_name
                    ));
                }
                let (result_url, _is_local) = self.get_kernel_service_url(service_name).await?;
                return Ok(result_url);

                // if is_local {
                //     return Ok(result_url);
                // }
                // return Ok(format!(
                //     "http://127.0.0.1:{}/kapi/{}",
                //     self.node_gateway_port, service_name
                // ));
            }
            BuckyOSRuntimeType::KernelService => {
                let (result_url, _is_local) = self.get_kernel_service_url(service_name).await?;
                return Ok(result_url);
            }
            BuckyOSRuntimeType::Kernel => {
                let (result_url, _is_local) = self.get_kernel_service_url(service_name).await?;
                return Ok(result_url);
            }
        }
    }

    /// Creates a short-session kRPC client with a snapshot of the runtime's
    /// current session token.
    ///
    /// Runtime token renewal does not update clients already returned by this
    /// method. Long-lived code must call this method for each operation. A
    /// caller may retain the client only when it explicitly manages the token
    /// or intentionally preserves a forwarded identity.
    pub async fn get_zone_service_krpc_client(&self, service_name: &str) -> Result<kRPC> {
        self.get_zone_service_krpc_client_with_default_timeout(service_name, None)
            .await
    }

    /// Creates a short-session kRPC client with the same token snapshot
    /// semantics as [`Self::get_zone_service_krpc_client`].
    pub async fn get_zone_service_krpc_client_with_default_timeout(
        &self,
        service_name: &str,
        default_timeout_secs: Option<u64>,
    ) -> Result<kRPC> {
        let authentication = self.get_authentication_status().await;
        if authentication.is_terminal() && service_name != VERIFY_HUB_SERVICE_NAME {
            return Err(authentication.error());
        }
        let url = self
            .get_zone_service_url(service_name, self.force_https)
            .await?;
        let session_token = self.session_token_for_call().await;
        let timeout_secs = default_timeout_secs.unwrap_or(DEFAULT_KRPC_TIMEOUT_SECS);

        let client = kRPC::new_with_timeout_secs(&url, Some(session_token), timeout_secs);
        Ok(client)
    }

    pub async fn get_chunklist_from_known_named_object(
        &self,
        obj_id: &ObjId,
        named_object: &Value,
    ) -> Result<Vec<ChunkId>> {
        //如果objid指向的是一个pkg_meta,则尝试解析是否为AppDoc,并根据其sub_pkg_list中的pkg_objid，逐个调用ndn-toolkit的get_named_object_from_known_named_object函数
        //先调用ndn-toolkit的get_named_object_from_known_named_object函数
        let store_mgr = self.get_named_store().await?;
        let mut chunk_ids = ndn_toolkit::tools::get_chunklist_from_known_named_object(
            &store_mgr,
            obj_id,
            named_object,
        )
        .await
        .map_err(|e| {
            RPCErrors::ReasonError(format!(
                "Failed to get chunklist from object {}: {}",
                obj_id, e
            ))
        })?;

        let app_doc = match serde_json::from_value::<crate::AppDoc>(named_object.clone()) {
            Ok(app_doc) => app_doc,
            Err(_) => return Ok(chunk_ids),
        };

        for (_, sub_pkg) in app_doc.pkg_list.iter() {
            let Some(sub_pkg_obj_id) = sub_pkg.pkg_objid.clone() else {
                continue;
            };

            let sub_pkg_json = if sub_pkg_obj_id.is_chunk() {
                Value::Null
            } else {
                let obj_str = store_mgr.get_object(&sub_pkg_obj_id).await.map_err(|e| {
                    RPCErrors::ReasonError(format!(
                        "Failed to load sub package object {} referenced by {}: {}",
                        sub_pkg_obj_id, obj_id, e
                    ))
                })?;
                serde_json::from_str::<Value>(obj_str.as_str())
                    .or_else(|_| load_named_object_from_obj_str(obj_str.as_str()))
                    .map_err(|e| {
                        RPCErrors::ReasonError(format!(
                            "Failed to parse sub package object {} referenced by {}: {}",
                            sub_pkg_obj_id, obj_id, e
                        ))
                    })?
            };

            chunk_ids.extend(
                ndn_toolkit::tools::get_chunklist_from_known_named_object(
                    &store_mgr,
                    &sub_pkg_obj_id,
                    &sub_pkg_json,
                )
                .await
                .map_err(|e| {
                    RPCErrors::ReasonError(format!(
                        "Failed to get chunklist from sub package {} referenced by {}: {}",
                        sub_pkg_obj_id, obj_id, e
                    ))
                })?,
            );
        }

        Ok(chunk_ids)
    }
}

/// The gateway in front of the service answered instead of it.
fn is_gateway_failure(detail: &RPCErrorDetail) -> bool {
    detail.code == "http_error"
        && detail
            .data
            .as_ref()
            .and_then(|data| data["status"].as_u64())
            .is_some_and(|status| matches!(status, 502..=504))
}

/// A refresh that failed this way rotated nothing: the server refused it or
/// was never reached.
fn is_refresh_unrotated(error: &RPCErrors) -> bool {
    match error {
        RPCErrors::HttpTransportError(error) => error.is_connect(),
        RPCErrors::Detailed(_)
        | RPCErrors::NoPermission(_)
        | RPCErrors::InvalidToken(_)
        | RPCErrors::TokenExpired(_) => true,
        _ => false,
    }
}

fn resolve_container_gateway_host(configured_host: Option<&str>) -> String {
    let host = configured_host
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_DOCKER_HOST_GATEWAY);
    resolve_host_to_ipv4_literal(host).unwrap_or_else(|| host.to_string())
}

fn resolve_kevent_daemon_endpoint(
    configured_endpoint: Option<&str>,
    fallback_host: &str,
) -> String {
    configured_endpoint
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}:{}", fallback_host, KEVENT_SERVICE_NATIVE_PORT))
}

fn resolve_host_to_ipv4_literal(host: &str) -> Option<String> {
    let host = host.trim();
    if host.is_empty() {
        return None;
    }
    if let Ok(ipv4) = host.parse::<Ipv4Addr>() {
        return Some(ipv4.to_string());
    }

    (host, 0)
        .to_socket_addrs()
        .ok()?
        .find_map(|addr| match addr.ip() {
            IpAddr::V4(ipv4) => Some(ipv4.to_string()),
            IpAddr::V6(_) => None,
        })
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "named_store_tests.rs"]
mod named_store_tests;
