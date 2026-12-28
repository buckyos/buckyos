use klog::capacity::KLogDiskGuard;
use klog::state_store::KLogStateStoreManagerRef;
use klog::{KLogRequest, KRaftRef};
use log::{info, warn};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub async fn run(
    raft: KRaftRef,
    store: KLogStateStoreManagerRef,
    disk: Arc<KLogDiskGuard>,
    interval_ms: u64,
) -> Result<(), String> {
    let mut maintenance = tokio::time::interval(Duration::from_millis(interval_ms));
    let mut probe = tokio::time::interval(Duration::from_secs(1));
    maintenance.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    probe.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = probe.tick() => disk.refresh().await,
            _ = maintenance.tick() => {
                let metrics = raft.metrics().borrow().clone();
                if metrics.current_leader != Some(metrics.id) || metrics.state != openraft::ServerState::Leader { continue; }
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_millis() as u64;
                if !store.maintenance_needed(now).await.map_err(|e| format!("Inspect maintenance state: {e}"))? { continue; }
                match tokio::time::timeout(Duration::from_secs(2), raft.client_write(KLogRequest::Maintain { accepted_at_ms: now })).await {
                    Ok(Ok(response)) => info!("Klog maintenance committed: {:?}", response.data),
                    Ok(Err(error)) => warn!("Klog maintenance deferred: {error}"),
                    Err(_) => warn!("Klog maintenance result unknown after timeout; recheck replicated progress"),
                }
            }
        }
    }
}
