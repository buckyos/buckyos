mod handles;
mod sqlite;
#[cfg(test)]
mod tests;
pub(crate) mod worker;

use crate::app_loader::{validate_app_launch_config, validate_app_rdb_config};
use async_trait::async_trait;
use axum::{
    extract::{ConnectInfo, DefaultBodyLimit, State},
    routing::post,
    Json, Router,
};
use buckyos_api::{
    app_upgrade_call, begin_app_upgrade, check_app_runtime_session, get_buckyos_api_runtime,
    validate_verify_hub_token_claims, AccessDenial, AppInstanceId, AppServiceInstanceConfig,
    AuthTarget, TokenPrincipalKind, TokenUse,
};
use buckyos_kit::{buckyos_get_unix_timestamp, get_buckyos_root_dir};
use kRPC::{RPCErrorDetail, RPCRequest, RPCResponse, RPCResult, RPCSessionToken};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, LazyLock,
};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, Notify, RwLock, Semaphore};

pub(crate) const ENV: &str = "BUCKYOS_RDB_ENDPOINT";
const DENIED: &str = "access_denied";
const UNAVAILABLE: &str = "rdb_unavailable";
type Reply = Result<Value, String>;

fn nonce() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}

fn session(token: &RPCSessionToken, id: &AppInstanceId) -> Result<u64, &'static str> {
    let claims = validate_verify_hub_token_claims(token, TokenUse::Session).map_err(|_| DENIED)?;
    if claims.principal_kind != TokenPrincipalKind::App
        || claims.target != AuthTarget::app(id.clone())
        || token.sub.as_deref() != Some(id.owner_user_id())
        || token.exp.unwrap_or_default() <= buckyos_get_unix_timestamp()
        || token.sudo
    {
        return Err(DENIED);
    }
    token
        .extra
        .get("session")
        .and_then(Value::as_u64)
        .ok_or(DENIED)
}

#[async_trait]
trait Authority: Send + Sync {
    async fn verify(&self, token: &str) -> Result<RPCSessionToken, &'static str>;
    async fn check(
        &self,
        config: &AppServiceInstanceConfig,
        launching: bool,
    ) -> Result<(), &'static str>;
}

struct Runtime;

#[async_trait]
impl Authority for Runtime {
    async fn verify(&self, token: &str) -> Result<RPCSessionToken, &'static str> {
        get_buckyos_api_runtime()
            .map_err(|_| UNAVAILABLE)?
            .verify_trusted_session_token(token)
            .await
            .map_err(|_| DENIED)
    }

    async fn check(
        &self,
        config: &AppServiceInstanceConfig,
        launching: bool,
    ) -> Result<(), &'static str> {
        let runtime = get_buckyos_api_runtime().map_err(|_| UNAVAILABLE)?;
        let device = runtime.device_config.as_ref().ok_or(UNAVAILABLE)?;
        let client = runtime
            .get_system_config_client()
            .await
            .map_err(|_| UNAVAILABLE)?;
        let current =
            check_app_runtime_session(&client, &config.node_execution_spec.app_instance_id)
                .await
                .map_err(|e| {
                    if AccessDenial::from_rpc_error(&e).is_some() {
                        DENIED
                    } else {
                        UNAVAILABLE
                    }
                })?;
        let check = if launching {
            validate_app_launch_config
        } else {
            validate_app_rdb_config
        };
        check(config, &current, &device.name).map_err(|_| DENIED)?;
        let id = &current.app_instance_id;
        if launching
            && current.spec_config.rdb_upgrade.is_some()
            && !buckyos_api::app_upgrade_catalog_path(&get_buckyos_root_dir(), id)?
                .try_exists()
                .map_err(|_| UNAVAILABLE)?
        {
            let key = buckyos_api::install_record_key(id.owner_user_id(), id.app_id());
            client.invalidate_cache(&key).await;
            let raw = client.get(&key).await.map_err(|_| UNAVAILABLE)?;
            let record: buckyos_api::InstallRecord =
                serde_json::from_str(&raw.value).map_err(|_| DENIED)?;
            if record.state != buckyos_api::InstallRecordState::Deploying
                || record.app_instance_id != *id
                || record.target_deployment.as_ref() != Some(&config.deployment)
            {
                return Err("required_copy_missing");
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Network {
    address: Ipv4Addr,
    mask: Ipv4Addr,
}

impl Network {
    fn private(native: bool) -> Result<Self, &'static str> {
        if !native && cfg!(target_os = "linux") {
            for interface in if_addrs::get_if_addrs().map_err(|_| UNAVAILABLE)? {
                if interface.name == "docker0" {
                    if let if_addrs::IfAddr::V4(addr) = interface.addr {
                        if addr.ip.is_private() && addr.netmask != Ipv4Addr::UNSPECIFIED {
                            return Ok(Self {
                                address: addr.ip,
                                mask: addr.netmask,
                            });
                        }
                    }
                }
            }
            return Err(UNAVAILABLE);
        }
        Ok(Self {
            address: Ipv4Addr::LOCALHOST,
            mask: Ipv4Addr::new(255, 0, 0, 0),
        })
    }

    fn allows(self, peer: IpAddr) -> bool {
        matches!(peer, IpAddr::V4(ip) if ip & self.mask == self.address & self.mask)
    }
}

struct Service {
    config: AppServiceInstanceConfig,
    root: PathBuf,
    authority: Box<dyn Authority>,
    network: Network,
    family: u64,
    handles: handles::Handles,
    requests: Semaphore,
    revoked: AtomicBool,
    draining: AtomicBool,
    drained: Notify,
    operations: RwLock<()>,
}

impl Service {
    async fn quiesce(&self) {
        if self
            .config
            .node_execution_spec
            .service_spec_config
            .rdb_upgrade
            .as_ref()
            .is_none_or(|plan| plan.declaration.is_none())
            || self.revoked.load(Ordering::Acquire)
        {
            return;
        }
        self.draining.store(true, Ordering::Release);
        let _ = tokio::time::timeout(Duration::from_secs(3), self.drained.notified()).await;
    }

    async fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
        self.drained.notify_one();
        let _drain = self.operations.write().await;
        self.handles.close().await;
    }

    async fn call(&self, request: RPCRequest) -> Reply {
        let _permit = self.requests.try_acquire().map_err(|_| "busy")?;
        if self.revoked.load(Ordering::Acquire) {
            return Err(DENIED.into());
        }
        let token = self
            .authority
            .verify(request.token.as_deref().ok_or(DENIED)?)
            .await?;
        let family = session(&token, &self.config.node_execution_spec.app_instance_id)?;
        if family != self.family {
            return Err(DENIED.into());
        }
        if let Err(error) = self.authority.check(&self.config, false).await {
            if error == DENIED {
                self.revoke().await;
            }
            return Err(error.into());
        }
        let transition = matches!(
            request.method.as_str(),
            "upgrade.ready"
                | "upgrade.fail"
                | "upgrade.progress"
                | "upgrade.release"
                | "upgrade.drained"
        );
        let _running = if transition {
            futures::future::Either::Left(self.operations.write().await)
        } else {
            futures::future::Either::Right(self.operations.read().await)
        };
        if self.revoked.load(Ordering::Acquire)
            || token.exp.unwrap_or_default() <= buckyos_get_unix_timestamp()
        {
            return Err(DENIED.into());
        }
        if transition || request.method == "upgrade.status" {
            return self.upgrade(&request.method, request.params).await;
        }
        self.handles
            .dispatch(&self.root, &self.config, &request.method, request.params)
            .await
    }

    async fn upgrade(&self, method: &str, params: Value) -> Reply {
        let draining = self.draining.load(Ordering::Acquire);
        match method {
            "upgrade.status" if params != json!({}) => return Err("invalid_request".into()),
            "upgrade.drained" => {
                if !draining || params != json!({"taskId":self.config.deployment.task_id}) {
                    return Err(DENIED.into());
                }
                if !self.handles.is_empty() {
                    return Err("busy".into());
                }
                self.revoked.store(true, Ordering::Release);
                self.drained.notify_one();
                return Ok(Value::Null);
            }
            "upgrade.ready" => {
                if draining || params != json!({"taskId":self.config.deployment.task_id}) {
                    return Err(DENIED.into());
                }
                let status =
                    app_upgrade_call(&self.root, &self.config, "upgrade.status", json!({}))?;
                if status["phase"] == "serving" {
                    return Ok(status);
                }
            }
            _ => {}
        }
        self.handles.guard_transition(method, &params).await?;
        let mut status = app_upgrade_call(&self.root, &self.config, method, params)?;
        if method == "upgrade.fail" {
            self.handles.close().await;
        }
        if draining && status.is_object() {
            status["phase"] = json!("draining");
        }
        Ok(status)
    }
}

async fn rpc(
    State(service): State<Arc<Service>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: axum::body::Bytes,
) -> Json<Value> {
    if !service.network.allows(peer.ip()) {
        return Json(json!({"error":DENIED, "code":DENIED}));
    }
    let Ok(request) = serde_json::from_slice::<RPCRequest>(&body) else {
        return Json(json!({"error":"invalid_request", "code":"invalid_request"}));
    };
    let seq = request.seq;
    let trace_id = request.trace_id.clone();
    let (result, detail) = match service.call(request).await {
        Ok(value) => (RPCResult::Success(value), None),
        Err(code) => {
            let retryable = matches!(
                code.as_str(),
                "busy" | UNAVAILABLE | "connection_limit" | "source_in_use"
            );
            let detail = RPCErrorDetail::new(&code, &code, Some(json!({"retryable":retryable})));
            (RPCResult::Failed(code), Some(detail))
        }
    };
    Json(
        RPCResponse {
            result,
            seq,
            trace_id,
        }
        .to_wire_value(detail.as_ref())
        .unwrap(),
    )
}

struct Registration {
    service: Arc<Service>,
    task: tokio::task::JoinHandle<()>,
}

impl Registration {
    async fn stop(&self) {
        self.service.revoke().await;
        self.task.abort();
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.service.revoked.store(true, Ordering::Release);
        self.task.abort();
    }
}

type Slot = Arc<Mutex<Option<Registration>>>;
static ACTIVE: LazyLock<Mutex<HashMap<AppInstanceId, Slot>>> = LazyLock::new(Mutex::default);

async fn retire(slot: &mut Option<Registration>) {
    if let Some(registration) = slot {
        registration.service.quiesce().await;
        registration.stop().await;
    }
    *slot = None;
}

pub(crate) async fn revoke(id: &AppInstanceId) {
    let slot = ACTIVE.lock().await.get(id).cloned();
    if let Some(slot) = slot {
        let mut current = slot.lock().await;
        retire(&mut current).await;
        let mut active = ACTIVE.lock().await;
        if Arc::strong_count(&slot) == 2 {
            active.remove(id);
        }
    }
}

pub(crate) async fn registered(config: &AppServiceInstanceConfig) -> bool {
    let Some(slot) = ACTIVE
        .lock()
        .await
        .get(&config.node_execution_spec.app_instance_id)
        .cloned()
    else {
        return false;
    };
    let registration = slot.lock().await;
    registration.as_ref().is_some_and(|reg| {
        !reg.task.is_finished()
            && !reg.service.revoked.load(Ordering::Acquire)
            && reg.service.config.node_execution_spec == config.node_execution_spec
            && reg.service.config.deployment == config.deployment
            && reg.service.config.run_mode == config.run_mode
    })
}

pub(crate) async fn register(
    config: &AppServiceInstanceConfig,
    gateway: &str,
    family: u64,
) -> Result<String, &'static str> {
    let id = &config.node_execution_spec.app_instance_id;
    let slot = ACTIVE.lock().await.entry(id.clone()).or_default().clone();
    let mut current = slot.lock().await;
    retire(&mut current).await;
    let (url, registration) = listen(
        config.clone(),
        gateway,
        family,
        get_buckyos_root_dir(),
        Box::new(Runtime),
    )
    .await?;
    *current = Some(registration);
    Ok(url)
}

async fn listen(
    config: AppServiceInstanceConfig,
    gateway: &str,
    family: u64,
    root: PathBuf,
    authority: Box<dyn Authority>,
) -> Result<(String, Registration), &'static str> {
    let network = Network::private(gateway == "127.0.0.1")?;
    let listener = TcpListener::bind((network.address, 0))
        .await
        .map_err(|_| UNAVAILABLE)?;
    let port = listener.local_addr().map_err(|_| UNAVAILABLE)?.port();
    authority.check(&config, true).await?;
    begin_app_upgrade(&root, &config)?;
    let path = format!("/rdb/{}", nonce());
    let service = Arc::new(Service {
        config,
        root,
        authority,
        network,
        family,
        handles: handles::Handles::default(),
        requests: Semaphore::new(16),
        revoked: AtomicBool::new(false),
        draining: AtomicBool::new(false),
        drained: Notify::new(),
        operations: RwLock::new(()),
    });
    let router = Router::new()
        .route(&path, post(rpc))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .with_state(service.clone());
    let state = service.clone();
    let task = tokio::spawn(async move {
        let serve = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        );
        tokio::select! {
            _ = serve => {}
            _ = async {
                let mut interval = tokio::time::interval(Duration::from_secs(1));
                let mut cleanup = tokio::time::interval(Duration::from_secs(60));
                cleanup.tick().await;
                loop {
                    tokio::select! {
                        _ = interval.tick() => state.handles.expire().await,
                        _ = cleanup.tick() => {
                            let Ok(_guard) = state.operations.try_write() else { continue };
                            if let Err(reason) = buckyos_api::collect_app_upgrade_copies(&state.root, &state.config) {
                                log::warn!("cannot collect expired RDB copies for {}: {reason}", state.config.deployment.app_instance_id);
                            }
                        }
                    }
                }
            } => {}
        }
    });
    Ok((
        format!("http://{gateway}:{port}{path}"),
        Registration { service, task },
    ))
}
