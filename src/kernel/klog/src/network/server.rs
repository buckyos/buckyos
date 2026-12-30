use super::request::{
    KLogAdminRequestType, KLogClusterStateResponse, KLogDataRequestType, KLogForwardAppendRequest,
    KLogMetaDeleteRequest, KLogMetaPutRequest, KLogMetaQueryRequest, KLogQueryRequest, RaftRequest,
    RaftRequestType, RaftResponse,
};
use crate::auth::{KLogAccess, KLogAuth, KLogAuthLayer, KLogPrincipal, authenticate};
use crate::error::{KLogErrorCode, KLogErrorEnvelope, KLogServiceError, generate_trace_id};
use crate::service::{KLogQueryService, KLogWriteService};
use crate::state_store::KLogStateStoreManagerRef;
use crate::{KNode, KNodeId, KRaftRef};
use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::error_handling::HandleErrorLayer;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Query, State};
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
use std::time::Duration;
use tokio::sync::Mutex;
use tower::BoxError;
use tower::ServiceBuilder;
use tower::limit::ConcurrencyLimitLayer;
use tower::load_shed::LoadShedLayer;
use tower::timeout::TimeoutLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::TraceLayer;

const CONTROL_RPC_BODY_LIMIT_BYTES: usize = 1 * 1024 * 1024;
const SNAPSHOT_RPC_BODY_LIMIT_BYTES: usize = 8 * 1024 * 1024;
const ADMIN_RPC_BODY_LIMIT_BYTES: usize = 1 * 1024 * 1024;
const CONTROL_RPC_CONCURRENCY_LIMIT: usize = 128;
const SNAPSHOT_RPC_CONCURRENCY_LIMIT: usize = 8;
const ADMIN_RPC_CONCURRENCY_LIMIT: usize = 32;
const CONTROL_RPC_TIMEOUT_MS: u64 = 3_000;
const SNAPSHOT_RPC_TIMEOUT_MS: u64 = 30_000;
const ADMIN_RPC_TIMEOUT_MS: u64 = 5_000;
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadyQuery {
    #[serde(default)]
    leader_only: bool,
}

#[derive(Debug, Deserialize)]
struct AddLearnerQuery {
    node_id: KNodeId,
    addr: String,
    port: u16,
    inter_port: Option<u16>,
    admin_port: Option<u16>,
    rpc_port: Option<u16>,
    blocking: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct ChangeMembershipQuery {
    voters: String,
    expected_membership: Option<u64>,
    retain: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RemoveLearnerQuery {
    node_id: KNodeId,
    expected_membership: Option<u64>,
}

#[derive(Clone)]
struct KNetworkServerState {
    state_store_manager: Option<KLogStateStoreManagerRef>,
    health: Arc<crate::health::KLogHealth>,
    membership_changes: Arc<Mutex<()>>,
    raft: KRaftRef,
    write_service: Option<KLogWriteService>,
    query_service: Option<KLogQueryService>,
    admin_local_only: bool,
    cluster_name: String,
    cluster_id: String,
    bootstrap_node_id: KNodeId,
    auth: Option<Arc<KLogAuth>>,
}

pub struct KNetworkServer {
    health: Option<std::sync::Arc<crate::health::KLogHealth>>,
    raft_addr: String,
    inter_node_addr: String,
    admin_addr: String,
    raft: KRaftRef,
    state_store_manager: Option<KLogStateStoreManagerRef>,
    admin_local_only: bool,
    cluster_name: String,
    cluster_id: String,
    bootstrap_node_id: KNodeId,
    auth: Option<Arc<KLogAuth>>,
}

impl KNetworkServer {
    pub fn new(addr: String, raft: KRaftRef) -> Self {
        Self {
            health: None,
            raft_addr: addr.clone(),
            inter_node_addr: addr.clone(),
            admin_addr: addr,
            raft,
            state_store_manager: None,
            admin_local_only: false,
            cluster_name: "klog".to_string(),
            cluster_id: "klog".to_string(),
            bootstrap_node_id: 1,
            auth: None,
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

    pub fn with_health(mut self, health: std::sync::Arc<crate::health::KLogHealth>) -> Self {
        self.health = Some(health);
        self
    }

    pub fn with_auth(mut self, auth: Arc<KLogAuth>) -> Self {
        self.auth = Some(auth);
        self
    }

    pub fn with_bootstrap_node_id(mut self, node_id: KNodeId) -> Self {
        self.bootstrap_node_id = node_id;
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

        let auth = self
            .auth
            .clone()
            .ok_or("Klog network authentication is required")?;
        let health = self
            .health
            .clone()
            .unwrap_or_else(|| crate::health::KLogHealth::new(self.raft.clone(), auth.clone()));
        let auth_layer = |access, body_limit| {
            axum::middleware::from_fn_with_state(
                KLogAuthLayer {
                    health: health.clone(),
                    auth: auth.clone(),
                    raft: self.raft.clone(),
                    access,
                    body_limit,
                },
                authenticate,
            )
        };
        let state = KNetworkServerState {
            state_store_manager: self.state_store_manager.clone(),
            health: health.clone(),
            auth: Some(auth.clone()),
            membership_changes: Arc::new(Mutex::new(())),
            raft: self.raft.clone(),
            write_service: self.state_store_manager.clone().map(|state_store_manager| {
                KLogWriteService::new("KNetworkServer", self.raft.clone(), state_store_manager)
                    .with_disk(health.disk())
                    .with_request_client(auth.request_client())
            }),
            query_service: self.state_store_manager.clone().map(|state_store_manager| {
                KLogQueryService::new("KNetworkServer", self.raft.clone(), state_store_manager)
                    .with_request_client(auth.request_client())
            }),
            admin_local_only: self.admin_local_only,
            cluster_name: self.cluster_name.clone(),
            cluster_id: self.cluster_id.clone(),
            bootstrap_node_id: self.bootstrap_node_id,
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
        let data_meta_query_path = KLogDataRequestType::MetaQuery.klog_path();
        let admin_add_learner_path = KLogAdminRequestType::AddLearner.klog_path();
        let admin_remove_learner_path = KLogAdminRequestType::RemoveLearner.klog_path();
        let admin_change_membership_path = KLogAdminRequestType::ChangeMembership.klog_path();
        let admin_cluster_state_path = KLogAdminRequestType::ClusterState.klog_path();

        let raft_control_routes = Router::new()
            .route(
                &append_entries_path,
                post(Self::handle_append_entries_request),
            )
            .route(&vote_path, post(Self::handle_vote_request))
            .route_layer(auth_layer(KLogAccess::Raft, CONTROL_RPC_BODY_LIMIT_BYTES))
            .route_layer(raft_control_rpc_middleware);
        let admin_routes = Router::new()
            .route(
                crate::recovery::RECOVERY_PATH,
                get(Self::handle_recovery_request),
            )
            .route(crate::health::HEALTH_PATH, get(Self::handle_health_request))
            .route(crate::health::READY_PATH, get(Self::handle_ready_request))
            .route(
                crate::capacity::CAPACITY_PATH,
                get(Self::handle_capacity_status),
            )
            .route(
                &KLogAdminRequestType::PromoteLearner.klog_path(),
                post(Self::handle_promote_learner_request),
            )
            .route(
                &admin_add_learner_path,
                post(Self::handle_add_learner_request),
            )
            .route(
                &admin_change_membership_path,
                post(Self::handle_change_membership_request),
            )
            .route(
                &admin_remove_learner_path,
                post(Self::handle_remove_learner_request),
            )
            .route(
                &admin_cluster_state_path,
                get(Self::handle_cluster_state_request),
            )
            .route(
                "/klog/admin/retention",
                get(Self::handle_retention_status).post(Self::handle_retention_advance),
            )
            .route_layer(auth_layer(KLogAccess::Admin, ADMIN_RPC_BODY_LIMIT_BYTES))
            .route_layer(admin_rpc_middleware);
        let inter_node_data_routes = Router::new()
            .route(&data_append_path, post(Self::handle_data_append_request))
            .route(&data_query_path, get(Self::handle_data_query_request))
            .route(&data_meta_put_path, post(Self::handle_meta_put_request))
            .route(
                &data_meta_delete_path,
                post(Self::handle_meta_delete_request),
            )
            .route(&data_meta_query_path, get(Self::handle_meta_query_request))
            .route_layer(auth_layer(
                KLogAccess::Forward,
                CONTROL_RPC_BODY_LIMIT_BYTES,
            ))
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
            .route_layer(auth_layer(KLogAccess::Raft, SNAPSHOT_RPC_BODY_LIMIT_BYTES))
            .route_layer(snapshot_rpc_middleware)
            .layer(DefaultBodyLimit::max(SNAPSHOT_RPC_BODY_LIMIT_BYTES));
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
            "KNetworkServer start: raft_addr={}, inter_node_addr={}, admin_addr={}, cluster_name={}, cluster_id={}, control_limit_bytes={}, snapshot_limit_bytes={}, admin_limit_bytes={}, control_concurrency={}, snapshot_concurrency={}, admin_concurrency={}, control_timeout_ms={}, snapshot_timeout_ms={}, admin_timeout_ms={}, admin_local_only={}, data_append_path={}, data_query_path={}, data_meta_put_path={}, data_meta_delete_path={}, data_meta_query_path={}, admin_add_learner_path={}, admin_remove_learner_path={}, admin_change_membership_path={}, admin_cluster_state_path={}",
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
            data_meta_query_path,
            admin_add_learner_path,
            admin_remove_learner_path,
            admin_change_membership_path,
            admin_cluster_state_path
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
        axum::Extension(principal): axum::Extension<KLogPrincipal>,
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

        if principal.node_id != Some(req.vote.leader_id.node_id) {
            return Self::error_response(
                StatusCode::FORBIDDEN,
                "Raft sender does not match signed node identity".into(),
            );
        }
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
        axum::Extension(principal): axum::Extension<KLogPrincipal>,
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

        if principal.node_id != Some(req.vote.leader_id.node_id) {
            return Self::error_response(
                StatusCode::FORBIDDEN,
                "Raft sender does not match signed node identity".into(),
            );
        }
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
        axum::Extension(principal): axum::Extension<KLogPrincipal>,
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

        if principal.node_id != Some(req.vote.leader_id.node_id) {
            return Self::error_response(
                StatusCode::FORBIDDEN,
                "Raft sender does not match signed node identity".into(),
            );
        }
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
        axum::Extension(principal): axum::Extension<KLogPrincipal>,
        Json(req): Json<KLogForwardAppendRequest>,
    ) -> Response {
        let Some(write_service) = state.write_service.as_ref() else {
            let msg = "KNetworkServer data append rejected: state store manager is not configured"
                .to_string();
            error!("{}", msg);
            return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg);
        };

        let origin = req.origin_did.as_deref().unwrap_or(&principal.did);
        if !state
            .auth
            .as_ref()
            .is_some_and(|auth| auth.may_write(origin))
        {
            return Self::error_response(
                StatusCode::FORBIDDEN,
                "Forwarded origin lacks write permission".into(),
            );
        }
        match write_service.append(&headers, req.request, origin).await {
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

    fn retention_raft_error(state: &KNetworkServerState, message: String) -> Response {
        let metrics = state.raft.metrics().borrow().clone();
        let hint = metrics.current_leader.and_then(|id| {
            metrics
                .membership_config
                .membership()
                .get_node(&id)
                .cloned()
        });
        Self::service_error_response(
            KLogServiceError::new(
                503,
                KLogErrorCode::LeaderUnavailable,
                message,
                generate_trace_id(),
            )
            .with_leader_hint(hint),
        )
    }

    async fn handle_capacity_status(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
    ) -> Response {
        if let Some(response) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "capacity")
        {
            return response;
        }
        let health = &state.health;
        let Some(manager) = &state.state_store_manager else {
            return Self::error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Missing capacity context".into(),
            );
        };
        let now = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            Ok(value) => value.as_millis() as u64,
            Err(error) => {
                return Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
            }
        };
        let capacity = manager.capacity_sample(now).await;
        let metrics = state.raft.metrics().borrow().clone();
        (
            StatusCode::OK,
            Json(crate::capacity::KLogCapacityReport {
                snapshots: manager.snapshot_resource_report(),
                node_id: metrics.id,
                current_leader: metrics.current_leader,
                state: capacity,
                disk: health.disk().report(),
                maintenance: health.maintenance().report(),
            }),
        )
            .into_response()
    }

    async fn handle_retention_status(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
    ) -> Response {
        if let Some(response) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "retention")
        {
            return response;
        }
        if let Err(error) = state.raft.ensure_linearizable().await {
            return Self::retention_raft_error(&state, error.to_string());
        }
        let Some(manager) = &state.state_store_manager else {
            return Self::error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Missing state store".into(),
            );
        };
        match manager.load_state_machine_meta().await {
            Ok(meta) => {
                (StatusCode::OK, Json(meta.unwrap_or_default().maintenance)).into_response()
            }
            Err(error) => {
                Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
            }
        }
    }

    async fn handle_retention_advance(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        Json(request): Json<crate::network::KLogRetentionRequest>,
    ) -> Response {
        if let Some(response) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "retention")
        {
            return response;
        }
        match state
            .raft
            .client_write(crate::KLogRequest::AdvanceRetention {
                through: request.through,
                expected_target: request.expected_target,
            })
            .await
        {
            Ok(response) => match response.data {
                crate::KLogResponse::Maintenance(status) => {
                    (StatusCode::OK, Json(status)).into_response()
                }
                crate::KLogResponse::RetentionConflict {
                    current_target,
                    last_log_id,
                } => Self::service_error_response(KLogServiceError::new(
                    412,
                    KLogErrorCode::VersionConflict,
                    format!(
                        "Invalid retention target or precondition: current_target={current_target}, last_log_id={last_log_id}"
                    ),
                    generate_trace_id(),
                )),
                other => Self::error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Unexpected retention response: {other:?}"),
                ),
            },
            Err(error) => Self::retention_raft_error(&state, error.to_string()),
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

        let _change = state.membership_changes.lock().await;
        let metrics = match Self::membership_state(&state, false).await {
            Ok(value) => value,
            Err(response) => return response,
        };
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
        };
        if node.id == 0
            || node.addr.trim().is_empty()
            || node.port == 0
            || node.inter_port == 0
            || node.admin_port == 0
        {
            return Self::error_response(
                StatusCode::BAD_REQUEST,
                "Invalid learner identity or endpoint".into(),
            );
        }
        if let Some(existing) = metrics.membership_config.membership().get_node(&node.id)
            && existing != &node
        {
            return Self::error_response(
                StatusCode::CONFLICT,
                format!("Node ID {} already belongs to another endpoint", node.id),
            );
        }
        info!(
            "KNetworkServer admin add-learner request: node_id={}, addr={}, raft_port={}, inter_port={}, admin_port={}, rpc_port={}, blocking={}",
            query.node_id,
            query.addr,
            query.port,
            node.inter_port,
            node.admin_port,
            node.rpc_port,
            blocking
        );

        if !state
            .auth
            .as_ref()
            .is_some_and(|auth| auth.has_node(query.node_id))
        {
            return Self::error_response(
                StatusCode::FORBIDDEN,
                "Learner node_id has no trusted signing identity".into(),
            );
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

        let _change = state.membership_changes.lock().await;
        let metrics = match Self::membership_state(&state, true).await {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Some(expected) = query.expected_membership else {
            return Self::error_response(
                StatusCode::PRECONDITION_REQUIRED,
                "expected_membership is required for replacing voters".into(),
            );
        };
        let version = metrics.membership_config.log_id().map(|id| id.index);
        if version != Some(expected) {
            return Self::service_error_response(KLogServiceError::new(
                StatusCode::CONFLICT.as_u16(),
                KLogErrorCode::VersionConflict,
                format!("Stale membership version: expected={expected}, current={version:?}"),
                generate_trace_id(),
            ));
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

        let groups = metrics.membership_config.membership().get_joint_config();
        if groups.len() == 2 && groups.last() != Some(&voter_ids.iter().copied().collect()) {
            return Self::service_error_response(KLogServiceError::new(
                StatusCode::CONFLICT.as_u16(),
                KLogErrorCode::VersionConflict,
                "Resuming joint membership must preserve its recorded target voters",
                generate_trace_id(),
            ));
        }
        for node_id in &voter_ids {
            if let Err(response) = Self::check_promotion_ready(&metrics, *node_id) {
                return response;
            }
        }
        info!(
            "KNetworkServer admin change-membership request: voters={:?}, retain={}",
            voter_ids, retain
        );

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

        let _change = state.membership_changes.lock().await;
        let metrics = match Self::membership_state(&state, false).await {
            Ok(value) => value,
            Err(response) => return response,
        };
        if let Some(expected) = query.expected_membership {
            let current = metrics.membership_config.log_id().map(|id| id.index);
            if current != Some(expected) {
                return Self::error_response(
                    StatusCode::CONFLICT,
                    format!("Stale membership version: expected={expected}, current={current:?}"),
                );
            }
        }
        if metrics
            .membership_config
            .membership()
            .voter_ids()
            .any(|id| id == query.node_id)
        {
            return Self::error_response(
                StatusCode::BAD_REQUEST,
                "remove-learner cannot remove a voter; change membership first".into(),
            );
        }
        if metrics
            .membership_config
            .membership()
            .get_node(&query.node_id)
            .is_none()
        {
            return (StatusCode::OK, "learner already absent").into_response();
        }
        info!(
            "KNetworkServer admin remove-learner request: node_id={}",
            query.node_id
        );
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

    async fn handle_promote_learner_request(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        Query(query): Query<RemoveLearnerQuery>,
    ) -> Response {
        if let Some(response) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "promote-learner")
        {
            return response;
        }
        let _change = state.membership_changes.lock().await;
        let metrics = match Self::membership_state(&state, false).await {
            Ok(value) => value,
            Err(response) => return response,
        };
        if let Some(expected) = query.expected_membership {
            let current = metrics.membership_config.log_id().map(|id| id.index);
            if current != Some(expected) {
                return Self::error_response(
                    StatusCode::CONFLICT,
                    format!("Stale membership version: expected={expected}, current={current:?}"),
                );
            }
        }
        if let Err(response) = Self::check_promotion_ready(&metrics, query.node_id) {
            return response;
        }
        if metrics
            .membership_config
            .membership()
            .voter_ids()
            .any(|id| id == query.node_id)
        {
            return (StatusCode::OK, "node is already voter").into_response();
        }
        match state
            .raft
            .change_membership(
                ChangeMembers::AddVoterIds(BTreeSet::from([query.node_id])),
                true,
            )
            .await
        {
            Ok(response) => (
                StatusCode::OK,
                format!(
                    "promote-learner committed: node_id={}, log_id={}",
                    query.node_id, response.log_id
                ),
            )
                .into_response(),
            Err(error) => Self::raft_client_write_error_response("promote-learner", error),
        }
    }

    async fn membership_state(
        state: &KNetworkServerState,
        allow_committed_joint: bool,
    ) -> Result<openraft::RaftMetrics<KNodeId, KNode>, Response> {
        if let Err(error) = state.raft.ensure_linearizable().await {
            let status = if error.forward_to_leader::<KNode>().is_some() {
                StatusCode::CONFLICT
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            };
            return Err(Self::error_response(
                status,
                format!("Membership operation requires current leader quorum: {error}"),
            ));
        }
        let metrics = state.raft.metrics().borrow().clone();
        let groups = metrics.membership_config.membership().get_joint_config();
        if (groups.len() != 1 && !(allow_committed_joint && groups.len() == 2))
            || *metrics.membership_config.log_id() > metrics.last_applied
        {
            return Err(Self::error_response(
                StatusCode::CONFLICT,
                "undergoing a configuration change".into(),
            ));
        }
        Ok(metrics)
    }

    fn check_promotion_ready(
        metrics: &openraft::RaftMetrics<KNodeId, KNode>,
        node_id: KNodeId,
    ) -> Result<(), Response> {
        let membership = metrics.membership_config.membership();
        if membership.voter_ids().any(|id| id == node_id) {
            return Ok(());
        }
        if !membership.learner_ids().any(|id| id == node_id) {
            return Err(Self::error_response(
                StatusCode::BAD_REQUEST,
                format!("Node {node_id} must be added as learner before promotion"),
            ));
        }
        let replicated = metrics
            .replication
            .as_ref()
            .and_then(|nodes| nodes.get(&node_id))
            .copied()
            .flatten();
        if replicated.is_none() || replicated < metrics.last_applied {
            return Err(Self::error_response(
                StatusCode::CONFLICT,
                format!("Learner {node_id} has not caught up to applied state"),
            ));
        }
        Ok(())
    }

    async fn handle_recovery_request(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
    ) -> Response {
        if let Some(response) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "recovery")
        {
            return response;
        }
        let before = state.raft.metrics().borrow().clone();
        let probe = if before.current_leader == Some(before.id)
            && before.state == openraft::ServerState::Leader
        {
            tokio::time::timeout(Duration::from_millis(800), state.raft.ensure_linearizable())
                .await
                .map_err(|_| "quorum_probe_timeout".to_string())
                .and_then(|result| result.map_err(|error| format!("quorum_unavailable: {error}")))
        } else {
            Err("probe_current_leader".into())
        };
        let metrics = state.raft.metrics().borrow().clone();
        let health = state.health.report();
        let unchanged = metrics.current_term == before.current_term
            && metrics.current_leader == before.current_leader
            && metrics.membership_config.log_id() == before.membership_config.log_id()
            && health.current_term == metrics.current_term
            && health.current_leader == metrics.current_leader
            && health.membership_log_id == *metrics.membership_config.log_id();
        let quorum_error = if !unchanged {
            Some("cluster_changed_during_probe".into())
        } else {
            probe.err()
        };
        let membership = metrics.membership_config.membership();
        let voter_groups = membership.get_joint_config().clone();
        let mut report = crate::recovery::KLogRecoveryReport {
            cluster_id: state.cluster_id.clone(),
            bootstrap_node_id: state.bootstrap_node_id,
            membership_version: metrics.membership_config.log_id().map(|id| id.index),
            required_quorums: voter_groups
                .iter()
                .map(|group| group.len() / 2 + 1)
                .collect(),
            membership_stable: unchanged
                && voter_groups.len() == 1
                && metrics.membership_config.log_id().is_some()
                && *metrics.membership_config.log_id() <= metrics.last_applied,
            voter_groups,
            learners: membership.learner_ids().collect(),
            nodes: metrics
                .membership_config
                .nodes()
                .map(|(id, node)| (*id, node.clone()))
                .collect(),
            leader_quorum_confirmed: quorum_error.is_none() && health.local_ready,
            quorum_error,
            health,
            actions: Vec::new(),
        };
        report.diagnose();
        (StatusCode::OK, Json(report)).into_response()
    }

    async fn handle_health_request(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
    ) -> Response {
        if let Some(response) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "health")
        {
            return response;
        }
        let report = state.health.report();
        let status = if report.live && !report.draining {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        (status, axum::Json(report)).into_response()
    }

    async fn handle_ready_request(
        State(state): State<KNetworkServerState>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        Query(query): Query<ReadyQuery>,
    ) -> Response {
        if let Some(response) =
            Self::reject_non_loopback_admin_access(state.admin_local_only, peer, "ready")
        {
            return response;
        }
        let report = state.health.readiness(query.leader_only).await;
        let status = if report.ready == Some(true) {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        (status, axum::Json(report)).into_response()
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
            bootstrap_node_id: state.bootstrap_node_id,
            membership_version: metrics.membership_config.log_id().map(|id| id.index),
            server_state: format!("{:?}", metrics.state),
            current_leader: metrics.current_leader,
            voters,
            learners,
            nodes,
        };

        info!(
            "KNetworkServer admin cluster-state request: node_id={}, cluster_name={}, cluster_id={}, server_state={}, current_leader={:?}, voters={:?}, learners={:?}",
            body.node_id,
            body.cluster_name,
            body.cluster_id,
            body.server_state,
            body.current_leader,
            body.voters,
            body.learners
        );

        (StatusCode::OK, axum::Json(body)).into_response()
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
        error!("{}", msg);
        Self::error_response(StatusCode::INTERNAL_SERVER_ERROR, msg)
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
    use super::parse_voter_ids_csv;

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
