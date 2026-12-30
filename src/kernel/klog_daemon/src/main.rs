mod admin;
mod cluster;
mod config;
mod constants;
mod identity;
mod lifecycle;
mod logging;
mod maintenance;

use cluster::{initialize_cluster_if_needed, spawn_auto_join_task};
use config::KLogRuntimeConfig;
use klog::logs::RocksDbLogStorage;
use klog::network::{KNetworkFactory, KNetworkServer};
use klog::rpc::KRpcServer;
use klog::state_machine::{KLogStateMachine, SnapshotManager};
use klog::state_store::{
    KLogStateStore, KLogStateStoreManager, RocksDbSnapshotMode, RocksDbStateStore,
};
use lifecycle::run_server_lifecycle;
use log::{error, info, warn};
use logging::init_logging;
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "admin") {
        match admin::run(args.into_iter().skip(1).collect()).await {
            Ok(value) => println!("{}", serde_json::to_string_pretty(&value).unwrap()),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if !args.is_empty() {
        eprintln!(
            "Daemon configuration uses KLOG_CONFIG_FILE or environment variables.\n{}",
            admin::USAGE
        );
        std::process::exit(1);
    }
    init_logging();

    let (cfg, source) = match KLogRuntimeConfig::load() {
        Ok(result) => result,
        Err(e) => {
            error!("Failed to load runtime config: {}", e);
            std::process::exit(1);
        }
    };
    info!("klog runtime config source: {}", source);

    if let Err(e) = run(cfg).await {
        error!("klog daemon failed: {}", e);
        std::process::exit(1);
    }
}

async fn run(cfg: KLogRuntimeConfig) -> Result<(), String> {
    let auth = klog::auth::KLogAuth::from_config(
        &cfg.security,
        &cfg.cluster_id,
        cfg.bootstrap_node_id,
        cfg.node_id,
    )?;
    let mut identity = identity::IdentityGuard::open(
        &cfg.data_dir,
        &cfg.cluster_id,
        cfg.node_id,
        cfg.bootstrap_node_id,
        &cfg.security.local_did,
    )?;

    info!(
        "klog startup config: node_id={}, raft_listen_addr={}, inter_node_listen_addr={}, admin_listen_addr={}, rpc_enabled={}, rpc_listen_addr={}, advertise_addr={}, advertise_port={}, advertise_inter_port={}, advertise_admin_port={}, rpc_advertise_port={}, data_dir={}, cluster_name={}, cluster_id={}, auto_bootstrap={}, state_store_sync_write={}, join_targets={:?}, join_blocking={}, join_target_role={}, join_retry(strategy={}, initial_interval_ms={}, max_interval_ms={}, multiplier={}, jitter_ratio={}, max_attempts={}, request_timeout_ms={}, shuffle_targets_each_round={}, config_change_conflict_extra_backoff_ms={}), raft(election_timeout_min_ms={}, election_timeout_max_ms={}, heartbeat_interval_ms={}, install_snapshot_timeout_ms={}, max_payload_entries={}, replication_lag_threshold={}, snapshot_policy={}, snapshot_max_chunk_size_bytes={}, max_in_snapshot_log_to_keep={}, purge_batch_size={}), admin_local_only={}, rpc_append(timeout_ms={}, body_limit_bytes={}, concurrency={}), rpc_query(timeout_ms={}, body_limit_bytes={}, concurrency={}), rpc_jsonrpc(timeout_ms={}, body_limit_bytes={}, concurrency={})",
        cfg.node_id,
        cfg.listen_addr,
        cfg.inter_node_listen_addr,
        cfg.admin_listen_addr,
        cfg.enable_rpc_server,
        cfg.rpc_listen_addr,
        cfg.advertise_addr,
        cfg.advertise_port,
        cfg.advertise_inter_port,
        cfg.advertise_admin_port,
        cfg.rpc_advertise_port,
        cfg.data_dir.display(),
        cfg.cluster_name,
        cfg.cluster_id,
        cfg.auto_bootstrap,
        cfg.state_store_sync_write,
        cfg.join_targets,
        cfg.join_blocking,
        cfg.join_target_role,
        cfg.join_retry.strategy,
        cfg.join_retry.initial_interval_ms,
        cfg.join_retry.max_interval_ms,
        cfg.join_retry.multiplier,
        cfg.join_retry.jitter_ratio,
        cfg.join_retry.max_attempts,
        cfg.join_retry.request_timeout_ms,
        cfg.join_retry.shuffle_targets_each_round,
        cfg.join_retry.config_change_conflict_extra_backoff_ms,
        cfg.raft.election_timeout_min_ms,
        cfg.raft.election_timeout_max_ms,
        cfg.raft.heartbeat_interval_ms,
        cfg.raft.install_snapshot_timeout_ms,
        cfg.raft.max_payload_entries,
        cfg.raft.replication_lag_threshold,
        cfg.raft.snapshot_policy,
        cfg.raft.snapshot_max_chunk_size_bytes,
        cfg.raft.max_in_snapshot_log_to_keep,
        cfg.raft.purge_batch_size,
        cfg.admin_local_only,
        cfg.rpc.append.timeout_ms,
        cfg.rpc.append.body_limit_bytes,
        cfg.rpc.append.concurrency,
        cfg.rpc.query.timeout_ms,
        cfg.rpc.query.body_limit_bytes,
        cfg.rpc.query.concurrency,
        cfg.rpc.jsonrpc.timeout_ms,
        cfg.rpc.jsonrpc.body_limit_bytes,
        cfg.rpc.jsonrpc.concurrency
    );
    if cfg.admin_local_only {
        warn!(
            "Admin APIs are restricted to loopback clients; remote cluster join/management requests will be rejected"
        );
    }

    let raft_log_path = cfg.data_dir.join("raft_log.rocks");
    let log_path = raft_log_path.clone();
    let sync_write = cfg.state_store_sync_write;
    let log_storage = tokio::task::spawn_blocking(move || {
        RocksDbLogStorage::open_with_sync(log_path, sync_write)
    })
    .await
    .map_err(|e| format!("Raft log open task failed: {e}"))?
    .map_err(|e| {
        format!(
            "Failed to open rocksdb raft log storage at {}: {e}",
            raft_log_path.display()
        )
    })?;
    info!(
        "Raft log storage ready: path={}, engine=rocksdb, sync_write={}",
        raft_log_path.display(),
        cfg.state_store_sync_write
    );

    let state_store_path = cfg.data_dir.join("state_store.rocks");
    let snapshot_resources = klog::snapshot_io::SnapshotResources::new(cfg.snapshots)?;
    let store_resources = snapshot_resources.clone();
    let store_path = state_store_path.clone();
    let state_store = tokio::task::spawn_blocking(move || {
        RocksDbStateStore::open_with_resources(
            store_path,
            RocksDbSnapshotMode::BackupEngine,
            sync_write,
            store_resources,
        )
    })
    .await
    .map_err(|e| format!("State store open task failed: {e}"))?
    .map_err(|e| {
        format!(
            "Failed to open state store at {}: {e}",
            state_store_path.display()
        )
    })?;
    info!(
        "State store ready: path={}, snapshot_mode={:?}, sync_write={}",
        state_store_path.display(),
        RocksDbSnapshotMode::BackupEngine,
        cfg.state_store_sync_write
    );
    identity.mark_stores_ready()?;
    let state_store = Arc::new(Box::new(state_store) as Box<dyn KLogStateStore>);
    let state_store_manager = Arc::new(
        KLogStateStoreManager::new(state_store)
            .await
            .map_err(|e| format!("Failed to initialize state store manager: {}", e))?
            .with_query_limits(cfg.query)
            .map_err(|e| format!("Configure query budgets: {e}"))?,
    );

    let snapshot_manager = Arc::new(SnapshotManager::with_resources(
        cfg.data_dir.clone(),
        snapshot_resources,
    ));
    snapshot_manager
        .cleanup_incomplete_snapshots()
        .await
        .map_err(|e| format!("Clean incomplete snapshots: {e}"))?;
    let state_machine = KLogStateMachine::new(state_store_manager.clone(), snapshot_manager)
        .await
        .map_err(|e| format!("Failed to initialize state machine: {}", e))?;

    let log_storage = log_storage.with_state_machine(state_machine.clone());

    let raft_config = cfg
        .raft
        .to_openraft_config(cfg.cluster_name.clone())
        .map_err(|e| format!("Invalid openraft config: {}", e))?;
    info!(
        "OpenRaft config ready: cluster_name={}, election_timeout={}..{}, heartbeat_interval={}",
        raft_config.cluster_name,
        raft_config.election_timeout_min,
        raft_config.election_timeout_max,
        raft_config.heartbeat_interval
    );

    let raft = openraft::Raft::new(
        cfg.node_id,
        Arc::new(raft_config),
        KNetworkFactory::new(cfg.node_id).with_request_client(auth.request_client()),
        log_storage.clone(),
        state_machine.clone(),
    )
    .await
    .map_err(|e| format!("Failed to create raft node {}: {}", cfg.node_id, e))?;
    let raft = Arc::new(raft);
    info!("Raft node created: node_id={}", cfg.node_id);

    let initialized = raft
        .is_initialized()
        .await
        .map_err(|e| format!("Read raft initialization state: {e}"))?;
    if identity.was_initialized() && !initialized {
        return Err(
            "Previously initialized klog node has empty Raft state; refusing bootstrap".into(),
        );
    }
    if initialized || initialize_cluster_if_needed(&cfg, &raft).await? {
        identity.mark_initialized()?;
    }
    let join_task = if initialized {
        None
    } else {
        spawn_auto_join_task(&cfg, auth.request_client())
    };

    let disk = klog::capacity::KLogDiskGuard::new(cfg.data_dir.clone(), cfg.disk.clone())?;
    disk.refresh().await;
    let health = klog::health::KLogHealth::new_with_disk(raft.clone(), auth.clone(), disk.clone());
    let maintenance = maintenance::run(
        raft.clone(),
        state_store_manager.clone(),
        disk,
        health.maintenance(),
        cfg.maintenance_interval_ms,
        cfg.maintenance_max_batches,
        cfg.maintenance_budget_ms,
    );
    let network_server = KNetworkServer::new(cfg.listen_addr.clone(), raft.clone())
        .with_inter_node_addr(cfg.inter_node_listen_addr.clone())
        .with_admin_addr(cfg.admin_listen_addr.clone())
        .with_state_store_manager(state_store_manager.clone())
        .with_admin_local_only(cfg.admin_local_only)
        .with_cluster_identity(cfg.cluster_name.clone(), cfg.cluster_id.clone())
        .with_bootstrap_node_id(cfg.bootstrap_node_id)
        .with_auth(auth.clone())
        .with_health(health.clone());
    info!(
        "Starting network server: raft_listen_addr={}, inter_node_listen_addr={}, admin_listen_addr={}",
        cfg.listen_addr, cfg.inter_node_listen_addr, cfg.admin_listen_addr
    );

    let rpc_server = if cfg.enable_rpc_server {
        info!(
            "Starting client RPC server: rpc_listen_addr={}",
            cfg.rpc_listen_addr
        );
        Some(
            KRpcServer::new(
                cfg.rpc_listen_addr.clone(),
                raft.clone(),
                state_store_manager.clone(),
            )
            .with_policy(cfg.rpc.into())
            .with_auth(auth.clone())
            .with_health(health.clone()),
        )
    } else {
        warn!("Client RPC server is disabled by config");
        None
    };

    let result = run_server_lifecycle(
        network_server,
        rpc_server,
        join_task,
        raft,
        health,
        maintenance,
    )
    .await;
    let storage_drain = async {
        state_machine.wait_snapshot_idle().await;
        state_store_manager
            .wait_io_idle()
            .await
            .map_err(|e| e.to_string())?;
        log_storage
            .wait_io_idle()
            .await
            .map_err(|e| e.to_string())?;
        Ok::<(), String>(())
    };
    match tokio::time::timeout(std::time::Duration::from_secs(5), storage_drain).await {
        Ok(Ok(())) => result,
        Ok(Err(error)) => Err(format!(
            "Storage drain failed: {error}; service result: {result:?}"
        )),
        Err(_) => Err(format!(
            "Storage drain timed out; service result: {result:?}"
        )),
    }
}
