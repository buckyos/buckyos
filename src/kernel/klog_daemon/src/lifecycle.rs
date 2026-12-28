use klog::network::KNetworkServer;
use klog::rpc::KRpcServer;
use klog::{KRaftRef, health::KLogHealth};
use log::{error, info};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::{JoinHandle, JoinSet};

const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);

pub async fn run_server_lifecycle(
    network_server: KNetworkServer,
    rpc_server: Option<KRpcServer>,
    auto_join_task: Option<JoinHandle<()>>,
    raft: KRaftRef,
    health: Arc<KLogHealth>,
    maintenance: impl std::future::Future<Output = Result<(), String>> + Send + 'static,
) -> Result<(), String> {
    let mut servers = JoinSet::new();
    let mut shutdowns = Vec::new();
    let (tx, rx) = oneshot::channel();
    shutdowns.push(tx);
    servers.spawn(async move {
        tokio::select! { result = maintenance => result, _ = rx => Ok(()) }
    });
    let (tx, rx) = oneshot::channel();
    shutdowns.push(tx);
    servers.spawn(async move {
        network_server
            .run_with_shutdown(async move {
                let _ = rx.await;
            })
            .await
    });
    if let Some(server) = rpc_server {
        let (tx, rx) = oneshot::channel();
        shutdowns.push(tx);
        servers.spawn(async move {
            server
                .run_with_shutdown(async move {
                    let _ = rx.await;
                })
                .await
        });
    }
    supervise(
        servers,
        shutdowns,
        auto_join_task,
        raft,
        health,
        shutdown_signal(),
    )
    .await
}

async fn supervise(
    mut servers: JoinSet<Result<(), String>>,
    shutdowns: Vec<oneshot::Sender<()>>,
    auto_join_task: Option<JoinHandle<()>>,
    raft: KRaftRef,
    health: Arc<KLogHealth>,
    signal: impl std::future::Future<Output = ()>,
) -> Result<(), String> {
    let mut errors = Vec::new();
    tokio::select! {
        biased;
        reason = wait_for_raft_exit(&raft) => errors.push(reason),
        result = servers.join_next() => errors.push(format!("Service task exited unexpectedly: {result:?}")),
        _ = signal => info!("Shutdown signal received"),
    }
    health.start_draining();
    if let Some(handle) = &auto_join_task {
        handle.abort();
    }
    if let Some(reason) = errors.first() {
        error!("Stopping klog: {reason}");
    }
    for tx in shutdowns {
        let _ = tx.send(());
    }
    let drain = async {
        stop_auto_join_task(auto_join_task).await;
        while let Some(result) = servers.join_next().await {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => errors.push(error),
                Err(error) => errors.push(format!("HTTP task failed: {error}")),
            }
        }
    };
    if tokio::time::timeout(DRAIN_TIMEOUT, drain).await.is_err() {
        servers.abort_all();
        errors.push("HTTP drain timed out; pending server tasks aborted".into());
    }
    if let Err(error) = &raft.metrics().borrow().running_state {
        errors.push(format!("Raft stopped: {error}"));
    }
    match tokio::time::timeout(DRAIN_TIMEOUT, raft.shutdown()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => errors.push(format!("Raft shutdown failed: {error}")),
        Err(_) => errors.push("Raft shutdown timed out".into()),
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

async fn wait_for_raft_exit(raft: &KRaftRef) -> String {
    let mut metrics = raft.metrics();
    loop {
        {
            let current = metrics.borrow_and_update();
            if let Err(error) = &current.running_state {
                return format!("Raft Fatal: {error}");
            }
            if current.state == openraft::ServerState::Shutdown {
                return "Raft stopped unexpectedly".into();
            }
        }
        if metrics.changed().await.is_err() {
            return "Raft metrics channel closed unexpectedly".into();
        }
    }
}

pub async fn stop_auto_join_task(join_task: Option<JoinHandle<()>>) {
    if let Some(handle) = join_task {
        handle.abort();
        let _ = handle.await;
        info!("Auto-join task stopped");
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            error!("Failed to listen for ctrl-c shutdown signal: {}", e);
        } else {
            info!("Received ctrl-c shutdown signal");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
                info!("Received SIGTERM shutdown signal");
            }
            Err(e) => {
                error!("Failed to listen for SIGTERM shutdown signal: {}", e);
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod tests;
