use super::request::{
    KLogAdminRequestType, KLogAppendRequest, KLogClusterStateResponse, KLogDataRequestType,
    KLogMetaChangesRequest, KLogMetaCompactRequest, KLogMetaCompactResponse, KLogMetaDeleteRequest,
    KLogMetaPutRequest, KLogMetaQueryRequest, KLogQueryRequest, RaftRequest, RaftRequestType,
    RaftResponse,
};
use crate::error::{KLogErrorCode, KLogErrorEnvelope, KLogServiceError, generate_trace_id};
use crate::service::{KLogQueryService, KLogWriteService};
use crate::state_store::KLogStateStoreManagerRef;
use crate::{
    KClusterTransportConfig, KClusterTransportMode, KLogMetaTxRequest, KLogRequest, KLogResponse,
    KLogWriteQuorumPolicy, KNode, KNodeId, KRaftRef,
};
use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::error_handling::HandleErrorLayer;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use openraft::ChangeMembers;
use openraft::error::{ClientWriteError, RaftError};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tower::BoxError;
use tower::ServiceBuilder;
use tower::limit::ConcurrencyLimitLayer;
use tower::load_shed::LoadShedLayer;
use tower::timeout::TimeoutLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::TraceLayer;

const CONTROL_RPC_BODY_LIMIT_BYTES: usize = 1024 * 1024;
const SNAPSHOT_RPC_BODY_LIMIT_BYTES: usize = 8 * 1024 * 1024;
const ADMIN_RPC_BODY_LIMIT_BYTES: usize = 1024 * 1024;
const CONTROL_RPC_CONCURRENCY_LIMIT: usize = 128;
const SNAPSHOT_RPC_CONCURRENCY_LIMIT: usize = 8;
const ADMIN_RPC_CONCURRENCY_LIMIT: usize = 32;
const CONTROL_RPC_TIMEOUT_MS: u64 = 3_000;
const SNAPSHOT_RPC_TIMEOUT_MS: u64 = 30_000;
const ADMIN_RPC_TIMEOUT_MS: u64 = 5_000;
const CONFIG_CHANGE_CONFLICT_MARKER: &str = "undergoing a configuration change";

fn normalize_cluster_proxy_route_prefix(prefix: &str) -> Result<String, String> {
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return Err("cluster proxy route prefix must not be empty".to_string());
    }

    let with_leading_slash = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{}", trimmed)
    };

    let normalized = with_leading_slash.trim_end_matches('/').to_string();
    if normalized.is_empty() {
        return Ok("/".to_string());
    }
    Ok(normalized)
}

fn cluster_proxy_route(
    route_prefix: &str,
    plane: KClusterTransportModePlane,
    source_path: &str,
) -> Result<String, String> {
    let path_suffix = match plane {
        KClusterTransportModePlane::Raft => source_path.strip_prefix("/klog/"),
        KClusterTransportModePlane::InterNode => source_path.strip_prefix("/klog/data/"),
        KClusterTransportModePlane::Admin => source_path.strip_prefix("/klog/admin/"),
    }
    .ok_or_else(|| {
        format!(
            "invalid cluster proxy source path for plane {}: {}",
            plane.as_str(),
            source_path
        )
    })?;

    let normalized_prefix = normalize_cluster_proxy_route_prefix(route_prefix)?;
    if normalized_prefix == "/" {
        Ok(format!("/{{node_name}}/{}/{}", plane.as_str(), path_suffix))
    } else {
        Ok(format!(
            "{}/{{node_name}}/{}/{}",
            normalized_prefix,
            plane.as_str(),
            path_suffix
        ))
    }
}

#[derive(Debug, Clone, Copy)]
enum KClusterTransportModePlane {
    Raft,
    InterNode,
    Admin,
}

impl KClusterTransportModePlane {
    fn as_str(self) -> &'static str {
        match self {
            Self::Raft => "raft",
            Self::InterNode => "inter",
            Self::Admin => "admin",
        }
    }
}

#[derive(Debug, Deserialize)]
struct AddLearnerQuery {
    node_id: KNodeId,
    addr: String,
    port: u16,
    inter_port: Option<u16>,
    admin_port: Option<u16>,
    rpc_port: Option<u16>,
    node_name: Option<String>,
    device_id: Option<String>,
    blocking: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct ChangeMembershipQuery {
    voters: String,
    retain: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RemoveLearnerQuery {
    node_id: KNodeId,
}

#[derive(Clone)]
struct KNetworkServerState {
    raft: KRaftRef,
    write_service: Option<KLogWriteService>,
    query_service: Option<KLogQueryService>,
    membership_change_inflight: Arc<AtomicBool>,
    admin_local_only: bool,
    cluster_name: String,
    cluster_id: String,
}

struct MembershipChangeGuard {
    inflight: Arc<AtomicBool>,
}

impl Drop for MembershipChangeGuard {
    fn drop(&mut self) {
        self.inflight.store(false, Ordering::Release);
    }
}

pub struct KNetworkServer {
    raft_addr: String,
    inter_node_addr: String,
    admin_addr: String,
    raft: KRaftRef,
    state_store_manager: Option<KLogStateStoreManagerRef>,
    admin_local_only: bool,
    cluster_name: String,
    cluster_id: String,
    transport: KClusterTransportConfig,
    write_quorum_policy: KLogWriteQuorumPolicy,
}

impl KNetworkServer {
    pub fn new(addr: String, raft: KRaftRef) -> Self {
        Self {
            raft_addr: addr.clone(),
            inter_node_addr: addr.clone(),
            admin_addr: addr,
            raft,
            state_store_manager: None,
            admin_local_only: false,
            cluster_name: "klog".to_string(),
            cluster_id: "klog".to_string(),
            transport: KClusterTransportConfig::default(),
            write_quorum_policy: KLogWriteQuorumPolicy::default(),
        }
    }

    pub fn with_state_store_manager(
        mut self,
        state_store_manager: KLogStateStoreManagerRef,
    ) -> Self {
        self.state_store_manager = Some(state_store_manager);
        self
    }

    pub fn with_inter_node_addr(mut self, inter_node_addr: String) -> Self {
        self.inter_node_addr = inter_node_addr;
        self
    }

    pub fn with_admin_addr(mut self, admin_addr: String) -> Self {
        self.admin_addr = admin_addr;
        self
    }

    pub fn with_admin_local_only(mut self, admin_local_only: bool) -> Self {
        self.admin_local_only = admin_local_only;
        self
    }

    pub fn with_cluster_identity(mut self, cluster_name: String, cluster_id: String) -> Self {
        self.cluster_name = cluster_name;
        self.cluster_id = cluster_id;
        self
    }

    pub fn with_cluster_transport_mode(mut self, transport_mode: KClusterTransportMode) -> Self {
        self.transport.mode = transport_mode;
        self
    }

    pub fn with_cluster_transport_config(mut self, transport: KClusterTransportConfig) -> Self {
        self.transport = transport;
        self
    }

    pub fn with_write_quorum_policy(mut self, policy: KLogWriteQuorumPolicy) -> Self {
        self.write_quorum_policy = policy;
        self
    }

    pub async fn run(&self) -> Result<(), String> {
        self.run_with_shutdown(std::future::pending::<()>()).await
    }

    pub async fn run_with_shutdown<F>(&self, shutdown: F) -> Result<(), String>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        if self.admin_addr == self.raft_addr {
            let msg = format!(
                "Invalid KNetworkServer config: admin_addr ({}) must not equal raft_addr ({})",
                self.admin_addr, self.raft_addr
            );
            error!("{}", msg);
            return Err(msg);
        }
        if self.admin_addr == self.inter_node_addr {
            let msg = format!(
                "Invalid KNetworkServer config: admin_addr ({}) must not equal inter_node_addr ({})",
                self.admin_addr, self.inter_node_addr
            );
            error!("{}", msg);
            return Err(msg);
        }

        let state = KNetworkServerState {
            raft: self.raft.clone(),
            write_service: self.state_store_manager.clone().map(|state_store_manager| {
                KLogWriteService::new("KNetworkServer", self.raft.clone(), state_store_manager)
                    .with_transport_config(self.transport.clone())
                    .with_write_quorum_policy(self.write_quorum_policy)
            }),
            query_service: self.state_store_manager.clone().map(|state_store_manager| {
                KLogQueryService::new("KNetworkServer", self.raft.clone(), state_store_manager)
                    .with_transport_config(self.transport.clone())
            }),
            membership_change_inflight: Arc::new(AtomicBool::new(false)),
            admin_local_only: self.admin_local_only,
            cluster_name: self.cluster_name.clone(),
            cluster_id: self.cluster_id.clone(),
        };

        let raft_control_rpc_middleware = ServiceBuilder::new()
            .layer(HandleErrorLayer::new(Self::handle_middleware_error))
            .layer(LoadShedLayer::new())
            .layer(ConcurrencyLimitLayer::new(CONTROL_RPC_CONCURRENCY_LIMIT))
            .layer(TimeoutLayer::new(Duration::from_millis(
                CONTROL_RPC_TIMEOUT_MS,
            )))
            .layer(RequestBodyLimitLayer::new(CONTROL_RPC_BODY_LIMIT_BYTES));
        let inter_node_rpc_middleware = ServiceBuilder::new()
            .layer(HandleErrorLayer::new(Self::handle_middleware_error))
            .layer(LoadShedLayer::new())
            .layer(ConcurrencyLimitLayer::new(CONTROL_RPC_CONCURRENCY_LIMIT))
            .layer(TimeoutLayer::new(Duration::from_millis(
                CONTROL_RPC_TIMEOUT_MS,
            )))
            .layer(RequestBodyLimitLayer::new(CONTROL_RPC_BODY_LIMIT_BYTES));
        let admin_rpc_middleware = ServiceBuilder::new()
            .layer(HandleErrorLayer::new(Self::handle_middleware_error))
            .layer(LoadShedLayer::new())
            .layer(ConcurrencyLimitLayer::new(ADMIN_RPC_CONCURRENCY_LIMIT))
            .layer(TimeoutLayer::new(Duration::from_millis(
                ADMIN_RPC_TIMEOUT_MS,
            )))
            .layer(RequestBodyLimitLayer::new(ADMIN_RPC_BODY_LIMIT_BYTES));

        let append_entries_path = RaftRequestType::AppendEntries.klog_path();
        let vote_path = RaftRequestType::Vote.klog_path();
        let data_append_path = KLogDataRequestType::Append.klog_path();
        let data_query_path = KLogDataRequestType::Query.klog_path();
        let data_meta_put_path = KLogDataRequestType::MetaPut.klog_path();
        let data_meta_delete_path = KLogDataRequestType::MetaDelete.klog_path();
        let data_meta_tx_path = KLogDataRequestType::MetaTx.klog_path();
        let data_meta_query_path = KLogDataRequestType::MetaQuery.klog_path();
        let data_meta_changes_path = KLogDataRequestType::MetaChanges.klog_path();
        let admin_add_learner_path = KLogAdminRequestType::AddLearner.klog_path();
        let admin_remove_learner_path = KLogAdminRequestType::RemoveLearner.klog_path();
        let admin_change_membership_path = KLogAdminRequestType::ChangeMembership.klog_path();
        let admin_cluster_state_path = KLogAdminRequestType::ClusterState.klog_path();
        let admin_meta_compact_path = KLogAdminRequestType::MetaCompact.klog_path();
        let proxy_append_entries_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::Raft,
            &append_entries_path,
        )?;
        let proxy_vote_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::Raft,
            &vote_path,
        )?;
        let proxy_data_append_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::InterNode,
            &data_append_path,
        )?;
        let proxy_data_query_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::InterNode,
            &data_query_path,
        )?;
        let proxy_data_meta_put_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::InterNode,
            &data_meta_put_path,
        )?;
        let proxy_data_meta_delete_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::InterNode,
            &data_meta_delete_path,
        )?;
        let proxy_data_meta_tx_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::InterNode,
            &data_meta_tx_path,
        )?;
        let proxy_data_meta_query_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::InterNode,
            &data_meta_query_path,
        )?;
        let proxy_data_meta_changes_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::InterNode,
            &data_meta_changes_path,
        )?;
        let proxy_admin_add_learner_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::Admin,
            &admin_add_learner_path,
        )?;
        let proxy_admin_remove_learner_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::Admin,
            &admin_remove_learner_path,
        )?;
        let proxy_admin_change_membership_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::Admin,
            &admin_change_membership_path,
        )?;
        let proxy_admin_cluster_state_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::Admin,
            &admin_cluster_state_path,
        )?;
        let proxy_admin_meta_compact_path = cluster_proxy_route(
            &self.transport.gateway_route_prefix,
            KClusterTransportModePlane::Admin,
            &admin_meta_compact_path,
        )?;

        let raft_control_routes = Router::new()
            .route(
                &append_entries_path,
                post(Self::handle_append_entries_request),
            )
            .route(
                &proxy_append_entries_path,
                post(Self::handle_append_entries_request),
            )
            .route(&vote_path, post(Self::handle_vote_request))
            .route(&proxy_vote_path, post(Self::handle_vote_request))
            .route_layer(raft_control_rpc_middleware);
        let admin_routes = Router::new()
            .route(
                &admin_add_learner_path,
                post(Self::handle_add_learner_request),
            )
            .route(
                &proxy_admin_add_learner_path,
                post(Self::handle_add_learner_request),
            )
            .route(
                &admin_change_membership_path,
                post(Self::handle_change_membership_request),
            )
            .route(
                &proxy_admin_change_membership_path,
                post(Self::handle_change_membership_request),
            )
            .route(
                &admin_remove_learner_path,
                post(Self::handle_remove_learner_request),
            )
            .route(
                &proxy_admin_remove_learner_path,
                post(Self::handle_remove_learner_request),
            )
            .route(
                &admin_cluster_state_path,
                get(Self::handle_cluster_state_request),
            )
            .route(
                &proxy_admin_cluster_state_path,
                get(Self::handle_cluster_state_request),
            )
            .route(
                &admin_meta_compact_path,
                post(Self::handle_meta_compact_request),
            )
            .route(
                &proxy_admin_meta_compact_path,
                post(Self::handle_meta_compact_request),
            )
            .route_layer(admin_rpc_middleware);
        let inter_node_data_routes = Router::new()
            .route(&data_append_path, post(Self::handle_data_append_request))
            .route(
                &proxy_data_append_path,
                post(Self::handle_data_append_request),
            )
            .route(&data_query_path, get(Self::handle_data_query_request))
            .route(&proxy_data_query_path, get(Self::handle_data_query_request))
            .route(&data_meta_put_path, post(Self::handle_meta_put_request))
            .route(
                &proxy_data_meta_put_path,
                post(Self::handle_meta_put_request),
            )
            .route(
                &data_meta_delete_path,
                post(Self::handle_meta_delete_request),
            )
            .route(
                &proxy_data_meta_delete_path,
                post(Self::handle_meta_delete_request),
            )
            .route(&data_meta_tx_path, post(Self::handle_meta_tx_request))
            .route(&proxy_data_meta_tx_path, post(Self::handle_meta_tx_request))
            .route(&data_meta_query_path, get(Self::handle_meta_query_request))
            .route(
                &proxy_data_meta_query_path,
                get(Self::handle_meta_query_request),
            )
            .route(
                &data_meta_changes_path,
                get(Self::handle_meta_changes_request),
            )
            .route(
                &proxy_data_meta_changes_path,
                get(Self::handle_meta_changes_request),
            )
            .route_layer(inter_node_rpc_middleware);

        let snapshot_rpc_middleware = ServiceBuilder::new()
            .layer(HandleErrorLayer::new(Self::handle_middleware_error))
            .layer(LoadShedLayer::new())
            .layer(ConcurrencyLimitLayer::new(SNAPSHOT_RPC_CONCURRENCY_LIMIT))
            .layer(TimeoutLayer::new(Duration::from_millis(
                SNAPSHOT_RPC_TIMEOUT_MS,
            )))
            .layer(RequestBodyLimitLayer::new(SNAPSHOT_RPC_BODY_LIMIT_BYTES));

        let install_snapshot_path = RaftRequestType::InstallSnapshot.klog_path();
        let snapshot_routes = Router::new()
            .route(
                &install_snapshot_path,
                post(Self::handle_install_snapshot_request),
            )
            .route(
                &cluster_proxy_route(
                    &self.transport.gateway_route_prefix,
                    KClusterTransportModePlane::Raft,
                    &install_snapshot_path,
                )?,
                post(Self::handle_install_snapshot_request),
            )
            .route_layer(snapshot_rpc_middleware);
        let raft_app = Router::new()
            .merge(raft_control_routes)
            .merge(snapshot_routes)
            .layer(TraceLayer::new_for_http())
            .with_state(state.clone());
        let inter_node_app = Router::new()
            .merge(inter_node_data_routes)
            .layer(TraceLayer::new_for_http())
            .with_state(state.clone());
        let admin_app = Router::new()
            .merge(admin_routes)
            .layer(TraceLayer::new_for_http())
            .with_state(state);

        info!(
            "KNetworkServer start: raft_addr={}, inter_node_addr={}, admin_addr={}, cluster_name={}, cluster_id={}, control_limit_bytes={}, snapshot_limit_bytes={}, admin_limit_bytes={}, control_concurrency={}, snapshot_concurrency={}, admin_concurrency={}, control_timeout_ms={}, snapshot_timeout_ms={}, admin_timeout_ms={}, admin_local_only={}, data_append_path={}, data_query_path={}, data_meta_put_path={}, data_meta_delete_path={}, data_meta_tx_path={}, data_meta_query_path={}, admin_add_learner_path={}, admin_remove_learner_path={}, admin_change_membership_path={}, admin_cluster_state_path={}, admin_meta_compact_path={}",
            self.raft_addr,
            self.inter_node_addr,
            self.admin_addr,
            self.cluster_name.as_str(),
            self.cluster_id.as_str(),
            CONTROL_RPC_BODY_LIMIT_BYTES,
            SNAPSHOT_RPC_BODY_LIMIT_BYTES,
            ADMIN_RPC_BODY_LIMIT_BYTES,
            CONTROL_RPC_CONCURRENCY_LIMIT,
            SNAPSHOT_RPC_CONCURRENCY_LIMIT,
            ADMIN_RPC_CONCURRENCY_LIMIT,
            CONTROL_RPC_TIMEOUT_MS,
            SNAPSHOT_RPC_TIMEOUT_MS,
            ADMIN_RPC_TIMEOUT_MS,
            self.admin_local_only,
            data_append_path,
            data_query_path,
            data_meta_put_path,
            data_meta_delete_path,
            data_meta_tx_path,
            data_meta_query_path,
            admin_add_learner_path,
            admin_remove_learner_path,
            admin_change_membership_path,
            admin_cluster_state_path,
            admin_meta_compact_path
        );

        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let shutdown_tx_on_exit = shutdown_tx.clone();
        let raft_addr = self.raft_addr.clone();
        let inter_node_addr = self.inter_node_addr.clone();
        let admin_addr = self.admin_addr.clone();
        let shutdown_task = tokio::spawn(async move {
            shutdown.await;
            info!(
                "KNetworkServer shutdown signal received, raft_addr={}, inter_node_addr={}, admin_addr={}, stop accepting new connections and draining in-flight requests",
                raft_addr, inter_node_addr, admin_addr
            );
            let _ = shutdown_tx.send(true);
        });

        let mut listener_specs: BTreeMap<String, (Vec<&'static str>, Router)> = BTreeMap::new();
        Self::add_listener_spec(&mut listener_specs, &self.raft_addr, "raft", raft_app);
        Self::add_listener_spec(
            &mut listener_specs,
            &self.inter_node_addr,
            "inter-node",
            inter_node_app,
        );
        Self::add_listener_spec(&mut listener_specs, &self.admin_addr, "admin", admin_app);

        if listener_specs.len() == 1 {
            warn!(
                "KNetworkServer all listeners share same addr={}, serving raft/inter-node/admin on one listener",
                self.raft_addr
            );
        }

        let result =
            Self::run_listener_specs(listener_specs, shutdown_rx, shutdown_tx_on_exit).await;

        shutdown_task.abort();
        let _ = shutdown_task.await;
        result
    }

    async fn wait_shutdown_signal(mut rx: tokio::sync::watch::Receiver<bool>) {
        if *rx.borrow() {
            return;
        }
        while rx.changed().await.is_ok() {
            if *rx.borrow() {
                return;
            }
        }
    }

    fn add_listener_spec(
        specs: &mut BTreeMap<String, (Vec<&'static str>, Router)>,
        addr: &str,
        role: &'static str,
        app: Router,
    ) {
        match specs.remove(addr) {
            Some((mut roles, existing_app)) => {
                roles.push(role);
                specs.insert(addr.to_string(), (roles, existing_app.merge(app)));
            }
            None => {
                specs.insert(addr.to_string(), (vec![role], app));
            }
        }
    }

    async fn run_listener_specs(
        specs: BTreeMap<String, (Vec<&'static str>, Router)>,
        shutdown_rx: tokio::sync::watch::Receiver<bool>,
        shutdown_tx_on_exit: tokio::sync::watch::Sender<bool>,
    ) -> Result<(), String> {
        let mut tasks = tokio::task::JoinSet::new();
        for (addr, (roles, app)) in specs {
            let listener = tokio::net::TcpListener::bind(&addr).await.map_err(|e| {
                let msg = format!("KNetworkServer bind failed at {}: {}", addr, e);
                error!("{}", msg);
                msg
            })?;
            let shutdown_rx = shutdown_rx.clone();
            let role_label = roles.join("+");
            info!(
                "KNetworkServer listener ready: roles={}, addr={}",
                role_label, addr
            );
            tasks.spawn(async move {
                axum::serve(
                    listener,
                    app.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .with_graceful_shutdown(Self::wait_shutdown_signal(shutdown_rx))
                .await
                .map_err(|e| {
                    let msg = format!(
                        "KNetworkServer listener serve failed: roles={}, addr={}, err={}",
                        role_label, addr, e
                    );
                    error!("{}", msg);
                    msg
                })
            });
        }

        let mut first_completed = false;
        let mut errors = Vec::new();
        while let Some(done) = tasks.join_next().await {
            let result = match done {
                Ok(inner) => inner,
                Err(e) => Err(format!("KNetworkServer listener task join failed: {}", e)),
            };

            if !first_completed {
                first_completed = true;
                let _ = shutdown_tx_on_exit.send(true);
            }

            if let Err(e) = result {
                errors.push(e);
            }
        }

        if errors.is_empty() {
            Ok(())
        } else if errors.len() == 1 {
            Err(errors.remove(0))
        } else {
            Err(format!("multiple listeners failed: {}", errors.join(" | ")))
        }
    }

    async fn handle_middleware_error(err: BoxError) -> Response {
        let msg = format!("KNetworkServer middleware rejected request: {}", err);
        error!("{}", msg);

        if err.is::<tower::timeout::error::Elapsed>() {
            return Self::error_response(StatusCode::REQUEST_TIMEOUT, msg);
        }
        if err.is::<tower::load_shed::error::Overloaded>() {
            return Self::error_response(StatusCode::SERVICE_UNAVAILABLE, msg);
        }

        Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg)
    }

    async fn handle_append_entries_request(
        State(state): State<KNetworkServerState>,
        body: Bytes,
    ) -> Response {
        let req = match Self::decode_request(RaftRequestType::AppendEntries, &body) {
            Ok(req) => req,
            Err(resp) => return resp,
        };
        let req = match req {
            RaftRequest::AppendEntries(req) => req,
            other => {
                let msg = format!(
                    "KNetworkServer append-entries type check failed: got={}",
                    other.request_type().as_str()
                );
                error!("{}", msg);
                return Self::error_response(StatusCode::BAD_REQUEST, msg);
            }
        };

        debug!(
            "KNetworkServer append-entries request: entries={}, body_bytes={}",
            req.entries.len(),
            body.len()
        );

        match state.raft.append_entries(req).await {
            Ok(resp) => Self::encode_response(
                RaftRequestType::AppendEntries,
                RaftResponse::AppendEntries(resp),
            ),
            Err(e) => {
                error!("KNetworkServer append-entries raft call failed: {}", e);
                Self::encode_response(
                    RaftRequestType::AppendEntries,
                    RaftResponse::AppendEntriesError(e),
                )
            }
        }
    }

    async fn handle_install_snapshot_request(
        State(state): State<KNetworkServerState>,
        body: Bytes,
    ) -> Response {
        let req = match Self::decode_request(RaftRequestType::InstallSnapshot, &body) {
            Ok(req) => req,
            Err(resp) => return resp,
        };
        let req = match req {
            RaftRequest::InstallSnapshot(req) => req,
            other => {
                let msg = format!(
                    "KNetworkServer install-snapshot type check failed: got={}",
                    other.request_type().as_str()
                );
                error!("{}", msg);
                return Self::error_response(StatusCode::BAD_REQUEST, msg);
            }
        };

        debug!(
            "KNetworkServer install-snapshot request: snapshot_id={}, offset={}, chunk_bytes={}, done={}, body_bytes={}",
            req.meta.snapshot_id,
            req.offset,
            req.data.len(),
            req.done,
            body.len()
        );

        match state.raft.install_snapshot(req).await {
            Ok(resp) => Self::encode_response(
                RaftRequestType::InstallSnapshot,
                RaftResponse::InstallSnapshot(resp),
            ),
            Err(e) => {
                error!("KNetworkServer install-snapshot raft call failed: {}", e);
                Self::encode_response(
                    RaftRequestType::InstallSnapshot,
                    RaftResponse::InstallSnapshotError(e),
                )
            }
        }
    }

    async fn handle_vote_request(
        State(state): State<KNetworkServerState>,
        body: Bytes,
    ) -> Response {
        let req = match Self::decode_request(RaftRequestType::Vote, &body) {
            Ok(req) => req,
            Err(resp) => return resp,
        };
        let req = match req {
            RaftRequest::Vote(req) => req,
            other => {
                let msg = format!(
                    "KNetworkServer vote type check failed: got={}",
                    other.request_type().as_str()
                );
                error!("{}", msg);
                return Self::error_response(StatusCode::BAD_REQUEST, msg);
            }
        };

        debug!(
            "KNetworkServer vote request: vote={}, last_log_id={:?}, body_bytes={}",
            req.vote,
            req.last_log_id,
            body.len()
        );

        match state.raft.vote(req).await {
            Ok(resp) => Self::encode_response(RaftRequestType::Vote, RaftResponse::Vote(resp)),
            Err(e) => {
                error!("KNetworkServer vote raft call failed: {}", e);
                Self::encode_response(RaftRequestType::Vote, RaftResponse::VoteError(e))
            }
        }
    }

    async fn handle_data_append_request(
        State(state): State<KNetworkServerState>,
        headers: HeaderMap,
        Json(req): Json<KLogAppendRequest>,
    ) -> Response {
        let Some(write_service) = state.write_service.as_ref() else {
            let msg = "KNetworkServer data append rejected: state store manager is not configured"
                .to_string();
            error!("{}", msg);
            return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg);
        };

        match write_service.append(&headers, req).await {
            Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
            Err(err) => Self::service_error_response(err),
        }
    }

    async fn handle_data_query_request(
        State(state): State<KNetworkServerState>,
        headers: HeaderMap,
        Query(query): Query<KLogQueryRequest>,
    ) -> Response {
        let Some(query_service) = state.query_service.as_ref() else {
            let msg = "KNetworkServer data query rejected: state store manager is not configured"
                .to_string();
            error!("{}", msg);
            return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg);
        };

        match query_service.query(&headers, query).await {
            Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
            Err(err) => Self::service_error_response(err),
        }
    }

    async fn handle_meta_put_request(
        State(state): State<KNetworkServerState>,
        headers: HeaderMap,
        Json(req): Json<KLogMetaPutRequest>,
    ) -> Response {
        let Some(write_service) = state.write_service.as_ref() else {
            let msg = "KNetworkServer meta put rejected: state store manager is not configured"
                .to_string();
            error!("{}", msg);
            return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg);
        };

        match write_service.put_meta(&headers, req).await {
            Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
            Err(err) => Self::service_error_response(err),
        }
    }

    async fn handle_meta_delete_request(
        State(state): State<KNetworkServerState>,
        headers: HeaderMap,
        Json(req): Json<KLogMetaDeleteRequest>,
    ) -> Response {
        let Some(write_service) = state.write_service.as_ref() else {
            let msg = "KNetworkServer meta delete rejected: state store manager is not configured"
                .to_string();
            error!("{}", msg);
            return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg);
        };

        match write_service.delete_meta(&headers, req).await {
            Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
            Err(err) => Self::service_error_response(err),
        }
    }

    async fn handle_meta_tx_request(
        State(state): State<KNetworkServerState>,
        headers: HeaderMap,
        Json(req): Json<KLogMetaTxRequest>,
    ) -> Response {
        let Some(write_service) = state.write_service.as_ref() else {
            let msg = "KNetworkServer meta tx rejected: state store manager is not configured"
                .to_string();
            error!("{}", msg);
            return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg);
        };

        match write_service.exec_meta_tx(&headers, req).await {
            Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
            Err(err) => Self::service_error_response(err),
        }
    }

    async fn handle_meta_query_request(
        State(state): State<KNetworkServerState>,
        headers: HeaderMap,
        Query(query): Query<KLogMetaQueryRequest>,
    ) -> Response {
        let Some(query_service) = state.query_service.as_ref() else {
            let msg = "KNetworkServer meta query rejected: state store manager is not configured"
                .to_string();
            error!("{}", msg);
            return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg);
        };

        match query_service.query_meta(&headers, query).await {
            Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
            Err(err) => Self::service_error_response(err),
        }
    }

    async fn handle_meta_changes_request(
        State(state): State<KNetworkServerState>,
        headers: HeaderMap,
        Query(query): Query<KLogMetaChangesRequest>,
    ) -> Response {
        let Some(query_service) = state.query_service.as_ref() else {
            let msg = "KNetworkServer meta changes rejected: state store manager is not configured"
                .to_string();
            error!("{}", msg);
            return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg);
        };

        match query_service.query_meta_changes(&headers, query).await {
            Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
            Err(err) => Self::service_error_response(err),
        }
    }

    async fn handle_add_learner_request(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        Query(query): Query<AddLearnerQuery>,
    ) -> Response {
        if let Some(resp) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "add-learner")
        {
            return resp;
        }

        let blocking = query.blocking.unwrap_or(true);
        let node = KNode {
            id: query.node_id,
            addr: query.addr.clone(),
            port: query.port,
            inter_port: query.inter_port.unwrap_or(query.port),
            admin_port: query
                .admin_port
                .unwrap_or_else(|| query.inter_port.unwrap_or(query.port)),
            rpc_port: query.rpc_port.unwrap_or(query.port),
            node_name: query.node_name.as_ref().and_then(|v| {
                let trimmed = v.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }),
            device_id: query.device_id.as_ref().and_then(|v| {
                let trimmed = v.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }),
        };
        info!(
            "KNetworkServer admin add-learner request: node_id={}, node_name={:?}, device_id={:?}, addr={}, raft_port={}, inter_port={}, admin_port={}, rpc_port={}, blocking={}",
            query.node_id,
            node.node_name.as_deref(),
            node.device_id.as_deref(),
            query.addr,
            query.port,
            node.inter_port,
            node.admin_port,
            node.rpc_port,
            blocking
        );

        let _membership_guard =
            match Self::try_acquire_membership_change_guard(&state, "add-learner") {
                Ok(guard) => guard,
                Err(resp) => return resp,
            };
        // openraft keeps the existing entry and reports success when the id is
        // taken, so a different node reusing it would believe it has joined.
        let metrics = state.raft.metrics().borrow().clone();
        if metrics.current_leader == Some(metrics.id)
            && let Some(existing) = metrics
                .membership_config
                .membership()
                .get_node(&query.node_id)
            && !existing.is_same_node(&node)
        {
            let msg = format!(
                "KNetworkServer admin add-learner rejected: node identity mismatch, node_id={} is already used by {:?}, requested {:?}; remove the existing node first",
                query.node_id, existing, node
            );
            warn!("{}", msg);
            return Self::error_response(StatusCode::CONFLICT, msg);
        }
        match state.raft.add_learner(query.node_id, node, blocking).await {
            Ok(resp) => {
                let msg = format!(
                    "add-learner committed: node_id={}, log_id={}, membership={:?}",
                    query.node_id, resp.log_id, resp.membership
                );
                info!("KNetworkServer admin add-learner succeeded: {}", msg);
                (StatusCode::OK, msg).into_response()
            }
            Err(err) => Self::raft_client_write_error_response("add-learner", err),
        }
    }

    async fn handle_change_membership_request(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        Query(query): Query<ChangeMembershipQuery>,
    ) -> Response {
        if let Some(resp) = Self::reject_non_loopback_admin_access(
            state.admin_local_only,
            peer,
            "change-membership",
        ) {
            return resp;
        }

        let retain = query.retain.unwrap_or(true);
        let voter_ids = match parse_voter_ids_csv(&query.voters) {
            Ok(ids) => ids,
            Err(err) => {
                let msg = format!(
                    "KNetworkServer admin change-membership invalid voters '{}': {}",
                    query.voters, err
                );
                error!("{}", msg);
                return Self::error_response(StatusCode::BAD_REQUEST, msg);
            }
        };

        info!(
            "KNetworkServer admin change-membership request: voters={:?}, retain={}",
            voter_ids, retain
        );

        let metrics = state.raft.metrics();
        let metrics = metrics.borrow().clone();
        if metrics.current_leader == Some(metrics.id) && !voter_ids.contains(&metrics.id) {
            let msg = format!(
                "KNetworkServer admin change-membership rejected: cannot remove current leader {} from voters {:?}; transfer leadership or remove a non-leader first",
                metrics.id, voter_ids
            );
            warn!("{}", msg);
            return Self::error_response(StatusCode::CONFLICT, msg);
        }

        let _membership_guard =
            match Self::try_acquire_membership_change_guard(&state, "change-membership") {
                Ok(guard) => guard,
                Err(resp) => return resp,
            };
        match state
            .raft
            .change_membership(voter_ids.clone(), retain)
            .await
        {
            Ok(resp) => {
                let msg = format!(
                    "change-membership committed: voters={:?}, log_id={}, membership={:?}",
                    voter_ids, resp.log_id, resp.membership
                );
                info!("KNetworkServer admin change-membership succeeded: {}", msg);
                (StatusCode::OK, msg).into_response()
            }
            Err(err) => Self::raft_client_write_error_response("change-membership", err),
        }
    }

    async fn handle_remove_learner_request(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        Query(query): Query<RemoveLearnerQuery>,
    ) -> Response {
        if let Some(resp) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "remove-learner")
        {
            return resp;
        }

        info!(
            "KNetworkServer admin remove-learner request: node_id={}",
            query.node_id
        );
        let _membership_guard =
            match Self::try_acquire_membership_change_guard(&state, "remove-learner") {
                Ok(guard) => guard,
                Err(resp) => return resp,
            };
        let mut remove_nodes = BTreeSet::new();
        remove_nodes.insert(query.node_id);

        match state
            .raft
            .change_membership(ChangeMembers::RemoveNodes(remove_nodes), true)
            .await
        {
            Ok(resp) => {
                let msg = format!(
                    "remove-learner committed: node_id={}, log_id={}, membership={:?}",
                    query.node_id, resp.log_id, resp.membership
                );
                info!("KNetworkServer admin remove-learner succeeded: {}", msg);
                (StatusCode::OK, msg).into_response()
            }
            Err(err) => Self::raft_client_write_error_response("remove-learner", err),
        }
    }

    async fn handle_cluster_state_request(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
    ) -> Response {
        if let Some(resp) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "cluster-state")
        {
            return resp;
        }

        let metrics = state.raft.metrics();
        let metrics = metrics.borrow().clone();

        let membership = metrics.membership_config.membership();
        let voters = membership.voter_ids().collect::<Vec<_>>();
        let learners = membership.learner_ids().collect::<Vec<_>>();
        let nodes = metrics
            .membership_config
            .nodes()
            .map(|(id, node)| (*id, node.clone()))
            .collect();

        let body = KLogClusterStateResponse {
            node_id: metrics.id,
            cluster_name: state.cluster_name.clone(),
            cluster_id: state.cluster_id.clone(),
            server_state: format!("{:?}", metrics.state),
            current_leader: metrics.current_leader,
            raft_metrics: metrics.to_string(),
            current_term: metrics.current_term,
            vote: metrics.vote.to_string(),
            last_log_index: metrics.last_log_index,
            last_applied: metrics.last_applied.map(|log_id| log_id.to_string()),
            millis_since_quorum_ack: metrics.millis_since_quorum_ack,
            voters,
            learners,
            nodes,
        };

        info!(
            "KNetworkServer admin cluster-state request: node_id={}, cluster_name={}, cluster_id={}, server_state={}, current_leader={:?}, raft_metrics={}, current_term={}, vote={}, last_log_index={:?}, last_applied={:?}, millis_since_quorum_ack={:?}, voters={:?}, learners={:?}",
            body.node_id,
            body.cluster_name,
            body.cluster_id,
            body.server_state,
            body.current_leader,
            body.raft_metrics,
            body.current_term,
            body.vote,
            body.last_log_index,
            body.last_applied,
            body.millis_since_quorum_ack,
            body.voters,
            body.learners
        );

        (StatusCode::OK, axum::Json(body)).into_response()
    }

    async fn handle_meta_compact_request(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        Json(req): Json<KLogMetaCompactRequest>,
    ) -> Response {
        if let Some(resp) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "meta-compact")
        {
            return resp;
        }
        if req.revision == 0 {
            let msg = "KNetworkServer admin meta-compact rejected: revision must be greater than 0"
                .to_string();
            error!("{}", msg);
            return Self::error_response(StatusCode::BAD_REQUEST, msg);
        }

        info!(
            "KNetworkServer admin meta-compact request: revision={}",
            req.revision
        );
        match state
            .raft
            .client_write(KLogRequest::CompactMeta {
                revision: req.revision,
            })
            .await
        {
            Ok(resp) => match resp.data {
                KLogResponse::MetaCompactOk {
                    compacted_revision,
                    current_revision,
                } => {
                    info!(
                        "KNetworkServer admin meta-compact succeeded: compacted_revision={}, current_revision={}",
                        compacted_revision, current_revision
                    );
                    (
                        StatusCode::OK,
                        Json(KLogMetaCompactResponse {
                            compacted_revision,
                            current_revision,
                        }),
                    )
                        .into_response()
                }
                KLogResponse::MetaCompactRejected {
                    revision,
                    current_revision,
                } => {
                    let msg = format!(
                        "KNetworkServer admin meta-compact rejected: revision={}, current_revision={}",
                        revision, current_revision
                    );
                    warn!("{}", msg);
                    Self::error_response(StatusCode::BAD_REQUEST, msg)
                }
                KLogResponse::Err(err_msg) => {
                    let msg = format!(
                        "KNetworkServer admin meta-compact failed in state machine: revision={}, err={}",
                        req.revision, err_msg
                    );
                    error!("{}", msg);
                    Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg)
                }
                other => {
                    let msg = format!(
                        "KNetworkServer admin meta-compact unexpected response: response={:?}",
                        other
                    );
                    error!("{}", msg);
                    Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg)
                }
            },
            Err(err) => Self::raft_client_write_error_response("meta-compact", err),
        }
    }

    fn decode_request(expected: RaftRequestType, body: &[u8]) -> Result<RaftRequest, Response> {
        info!(
            "KNetworkServer decode request: rpc={}, body_bytes={}",
            expected.as_str(),
            body.len()
        );

        let req = RaftRequest::deserialize(body).map_err(|e| {
            let msg = format!(
                "KNetworkServer deserialize request failed: rpc={}, body_bytes={}, err={}",
                expected.as_str(),
                body.len(),
                e
            );
            error!("{}", msg);
            Self::error_response(StatusCode::BAD_REQUEST, msg)
        })?;

        if req.request_type().as_str() != expected.as_str() {
            let msg = format!(
                "KNetworkServer request type mismatch: expected={}, got={}",
                expected.as_str(),
                req.request_type().as_str()
            );
            error!("{}", msg);
            return Err(Self::error_response(StatusCode::BAD_REQUEST, msg));
        }

        Ok(req)
    }

    fn encode_response(rpc: RaftRequestType, resp: RaftResponse) -> Response {
        let bytes = match resp.serialize() {
            Ok(bytes) => bytes,
            Err(e) => {
                let msg = format!(
                    "KNetworkServer serialize response failed: rpc={}, err={}",
                    rpc.as_str(),
                    e
                );
                error!("{}", msg);
                return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg);
            }
        };

        info!(
            "KNetworkServer response ready: rpc={}, payload_bytes={}",
            rpc.as_str(),
            bytes.len()
        );

        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/octet-stream")],
            bytes,
        )
            .into_response()
    }

    fn raft_client_write_error_response(
        action: &str,
        err: RaftError<KNodeId, ClientWriteError<KNodeId, KNode>>,
    ) -> Response {
        if let Some(forward) = err.forward_to_leader::<KNode>() {
            let msg = format!(
                "KNetworkServer admin {} rejected on non-leader: leader_id={:?}, leader_node={:?}",
                action, forward.leader_id, forward.leader_node
            );
            warn!("{}", msg);
            return Self::error_response(StatusCode::CONFLICT, msg);
        }

        let msg = format!("KNetworkServer admin {} failed: {}", action, err);
        if msg.contains(CONFIG_CHANGE_CONFLICT_MARKER) {
            warn!("{}", msg);
            return Self::typed_error_response(
                StatusCode::CONFLICT,
                KLogErrorCode::ConfigChangeInProgress,
                msg,
            );
        }
        error!("{}", msg);
        Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg)
    }

    fn try_acquire_membership_change_guard(
        state: &KNetworkServerState,
        action: &str,
    ) -> Result<MembershipChangeGuard, Response> {
        match state.membership_change_inflight.compare_exchange(
            false,
            true,
            Ordering::Acquire,
            Ordering::Relaxed,
        ) {
            Ok(_) => Ok(MembershipChangeGuard {
                inflight: state.membership_change_inflight.clone(),
            }),
            Err(_) => {
                let msg = format!(
                    "KNetworkServer admin {} rejected: membership change already in progress",
                    action
                );
                warn!("{}", msg);
                Err(Self::typed_error_response(
                    StatusCode::CONFLICT,
                    KLogErrorCode::ConfigChangeInProgress,
                    msg,
                ))
            }
        }
    }

    fn reject_non_loopback_admin_access(
        admin_local_only: bool,
        peer: SocketAddr,
        action: &str,
    ) -> Option<Response> {
        if !admin_local_only || peer.ip().is_loopback() {
            return None;
        }

        let msg = format!(
            "KNetworkServer admin {} forbidden for non-loopback peer: {}",
            action, peer
        );
        warn!("{}", msg);
        Some(Self::error_response(StatusCode::FORBIDDEN, msg))
    }

    fn error_response(status: StatusCode, msg: String) -> Response {
        let trace_id = generate_trace_id();
        let envelope = KLogErrorEnvelope::from_http_status(status.as_u16(), msg, trace_id);
        (status, Json(envelope)).into_response()
    }

    fn typed_error_response(
        status: StatusCode,
        error_code: KLogErrorCode,
        msg: String,
    ) -> Response {
        let trace_id = generate_trace_id();
        let envelope = KLogErrorEnvelope::new(error_code, msg, trace_id);
        (status, Json(envelope)).into_response()
    }

    fn service_error_response(err: KLogServiceError) -> Response {
        let status =
            StatusCode::from_u16(err.http_status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(err.error)).into_response()
    }
}

fn parse_voter_ids_csv(raw: &str) -> Result<Vec<KNodeId>, String> {
    let mut ids = BTreeSet::new();
    for token in raw.split(',') {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        let id = trimmed
            .parse::<KNodeId>()
            .map_err(|e| format!("invalid node id '{}': {}", trimmed, e))?;
        ids.insert(id);
    }

    if ids.is_empty() {
        return Err("empty voter set".to_string());
    }

    Ok(ids.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::{
        KClusterTransportModePlane, cluster_proxy_route, normalize_cluster_proxy_route_prefix,
        parse_voter_ids_csv,
    };

    #[test]
    fn test_cluster_proxy_route_builds_expected_paths() {
        assert_eq!(
            cluster_proxy_route(
                "/.cluster/klog/",
                KClusterTransportModePlane::Raft,
                "/klog/vote",
            )
            .unwrap(),
            "/.cluster/klog/{node_name}/raft/vote"
        );
        assert_eq!(
            cluster_proxy_route(
                ".cluster/klog",
                KClusterTransportModePlane::InterNode,
                "/klog/data/query",
            )
            .unwrap(),
            "/.cluster/klog/{node_name}/inter/query"
        );
        assert_eq!(
            cluster_proxy_route(
                "/.cluster/klog",
                KClusterTransportModePlane::Admin,
                "/klog/admin/cluster-state",
            )
            .unwrap(),
            "/.cluster/klog/{node_name}/admin/cluster-state"
        );
    }

    #[test]
    fn test_cluster_proxy_route_prefix_normalization() {
        assert_eq!(
            normalize_cluster_proxy_route_prefix(".cluster/klog/").unwrap(),
            "/.cluster/klog"
        );
        assert_eq!(normalize_cluster_proxy_route_prefix("/").unwrap(), "/");
    }

    #[test]
    fn test_parse_voter_ids_csv_ok() {
        let ids = parse_voter_ids_csv("1, 2,3,2").expect("parse voter ids");
        assert_eq!(ids, vec![1, 2, 3]);
    }

    #[test]
    fn test_parse_voter_ids_csv_empty_rejected() {
        let err = parse_voter_ids_csv(" ,  ").expect_err("empty voters should fail");
        assert!(err.contains("empty voter set"));
    }

    #[test]
    fn test_parse_voter_ids_csv_invalid_rejected() {
        let err = parse_voter_ids_csv("1,a").expect_err("invalid voter should fail");
        assert!(err.contains("invalid node id"));
    }
}
