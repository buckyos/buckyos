use klog::capacity::{KLogDiskGuard, KLogMaintenanceMonitor};
use klog::state_store::KLogStateStoreManagerRef;
use klog::{KLogRequest, KRaftRef};
use log::{debug, warn};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub async fn run(
    raft: KRaftRef,
    store: KLogStateStoreManagerRef,
    disk: Arc<KLogDiskGuard>,
    monitor: Arc<KLogMaintenanceMonitor>,
    interval_ms: u64,
    max_batches: u64,
    budget_ms: u64,
) -> Result<(), String> {
    monitor.configure(interval_ms, max_batches, budget_ms);
    with_disk_probe(disk, async {
        loop {
            run_round(
                &raft,
                &store,
                &monitor,
                max_batches,
                Duration::from_millis(budget_ms),
            )
            .await?;
            tokio::time::sleep(Duration::from_millis(interval_ms)).await;
        }
    })
    .await
}

async fn with_disk_probe(
    disk: Arc<KLogDiskGuard>,
    maintenance: impl Future<Output = Result<(), String>>,
) -> Result<(), String> {
    let probe = async {
        let mut timer = tokio::time::interval(Duration::from_secs(1));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            timer.tick().await;
            disk.refresh().await;
        }
    };
    tokio::select! {
        result = maintenance => result,
        () = probe => Err("Disk probe ended unexpectedly".into()),
    }
}

async fn wait_for_write<T>(write: impl Future<Output = T>, monitor: &KLogMaintenanceMonitor) -> T {
    tokio::pin!(write);
    match tokio::time::timeout(Duration::from_secs(2), &mut write).await {
        Ok(result) => result,
        Err(_) => {
            monitor.slow_batch();
            warn!(
                "Klog maintenance is still pending after two seconds; waiting for the same proposal"
            );
            write.await
        }
    }
}

pub(crate) async fn run_round(
    raft: &KRaftRef,
    store: &KLogStateStoreManagerRef,
    monitor: &KLogMaintenanceMonitor,
    max_batches: u64,
    budget: Duration,
) -> Result<(), String> {
    let metrics = raft.metrics().borrow().clone();
    if metrics.current_leader != Some(metrics.id) || metrics.state != openraft::ServerState::Leader
    {
        return Ok(());
    }
    let term = metrics.current_term;
    let started = Instant::now();
    let mut batches = 0;
    monitor.start_round();
    let stop = loop {
        if batches >= max_batches {
            break "batch_limit";
        }
        if started.elapsed() >= budget {
            break "time_budget";
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_millis() as u64;
        if !store
            .maintenance_needed(now)
            .await
            .map_err(|e| format!("Inspect maintenance state: {e}"))?
        {
            break "idle";
        }
        let metrics = raft.metrics().borrow().clone();
        if metrics.current_leader != Some(metrics.id)
            || metrics.state != openraft::ServerState::Leader
            || metrics.current_term != term
        {
            break "leader_changed";
        }
        if started.elapsed() >= budget {
            break "time_budget";
        }
        monitor.start_batch();
        match wait_for_write(
            raft.client_write(KLogRequest::Maintain {
                accepted_at_ms: now,
            }),
            monitor,
        )
        .await
        {
            Ok(response) => {
                monitor.finish_batch(None);
                batches += 1;
                debug!("Klog maintenance committed: {:?}", response.data);
            }
            Err(error) => {
                monitor.finish_batch(Some(error.to_string()));
                warn!("Klog maintenance deferred: {error}");
                break "write_error";
            }
        }
        tokio::task::yield_now().await;
    };
    monitor.finish_round(batches, started.elapsed(), stop);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn capacity_pending_proposal_does_not_starve_disk_probe_or_resubmit() {
        let disk = KLogDiskGuard::new(std::env::temp_dir(), Default::default()).unwrap();
        disk.refresh().await;
        let monitor = Arc::new(KLogMaintenanceMonitor::default());
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (send, receive) = tokio::sync::oneshot::channel();
        let task = tokio::spawn({
            let disk = disk.clone();
            let monitor = monitor.clone();
            let calls = calls.clone();
            async move {
                with_disk_probe(disk, async {
                    monitor.start_batch();
                    let result = wait_for_write(
                        async {
                            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            receive.await.unwrap()
                        },
                        &monitor,
                    )
                    .await;
                    monitor.finish_batch(None);
                    result
                })
                .await
            }
        });
        tokio::time::sleep(Duration::from_millis(6200)).await;
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(monitor.report().slow_batches, 1);
        assert!(monitor.report().in_flight_ms.unwrap() >= 6000);
        assert!(disk.report().sample_age_ms.unwrap() < 2000);
        assert!(!disk.report().blocked);
        send.send(Ok(())).unwrap();
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(monitor.report().batches_committed, 1);
        assert!(monitor.report().in_flight_ms.is_none());
    }
}
