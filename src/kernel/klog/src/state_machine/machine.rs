use super::snapshot::{KSnapshotData, KSnapshotMeta, SnapshotManager, SnapshotManagerRef};
use crate::state_store::{KLogStateMachineMeta, KLogStateSnapshot, KLogStateStoreManagerRef};
use crate::{KLogId, KLogResponse, KNode, KNodeId, KTypeConfig, StorageResult};
use openraft::{
    Entry, OptionalSend, RaftSnapshotBuilder, Snapshot, SnapshotMeta, StorageError, StorageIOError,
    StoredMembership, storage::RaftStateMachine,
};

pub type KStoredMembership = StoredMembership<KNodeId, KNode>;

#[derive(Debug, Clone)]
pub struct KLogStateMachine {
    state_store: KLogStateStoreManagerRef,
    snapshot_manager: SnapshotManagerRef,
    snapshot_operation: std::sync::Arc<tokio::sync::Mutex<()>>,
    installation: std::sync::Arc<tokio::sync::RwLock<()>>,
    durable_state: tokio::sync::watch::Sender<Result<Option<KLogId>, String>>,
    snapshot_recovery_floor: Option<KLogId>,
    published_snapshot: std::sync::Arc<std::sync::Mutex<Option<KSnapshotData>>>,
}

fn storage_error(context: &str, error: impl std::fmt::Display) -> StorageError<KNodeId> {
    let message = format!("{context}: {error}");
    error!("{}", message);
    StorageError::IO {
        source: StorageIOError::write_state_machine(&std::io::Error::other(message)),
    }
}

impl KLogStateMachine {
    pub async fn new(
        state_store: KLogStateStoreManagerRef,
        snapshot_manager: SnapshotManagerRef,
    ) -> StorageResult<Self> {
        let applied = state_store
            .load_state_machine_meta()
            .await
            .map_err(|e| storage_error("Load state metadata", e))?
            .unwrap_or_default()
            .last_applied_log_id;
        let published_snapshot = snapshot_manager
            .load_snapshot_at_or_before(applied)
            .await?
            .map(|(_, snapshot)| snapshot);
        Ok(Self {
            state_store,
            snapshot_manager,
            snapshot_operation: std::sync::Arc::new(tokio::sync::Mutex::new(())),
            installation: std::sync::Arc::new(tokio::sync::RwLock::new(())),
            durable_state: tokio::sync::watch::channel(Ok(applied)).0,
            snapshot_recovery_floor: applied,
            published_snapshot: std::sync::Arc::new(std::sync::Mutex::new(published_snapshot)),
        })
    }
    fn record_durable_state(&self, result: Result<Option<KLogId>, String>) {
        self.durable_state.send_if_modified(|current| {
            if current.is_err() || (result.is_ok() && result <= *current) {
                return false;
            }
            *current = result;
            true
        });
    }

    pub(crate) async fn wait_durable_state(&self, log_id: KLogId) -> StorageResult<()> {
        let mut progress = self.durable_state.subscribe();
        loop {
            let current = progress.borrow_and_update().clone();
            match current {
                Ok(applied) if applied >= Some(log_id) => return Ok(()),
                Err(error) => {
                    return Err(storage_error("Refuse log purge after state failure", error));
                }
                _ => {}
            }
            progress
                .changed()
                .await
                .map_err(|e| storage_error("Wait for durable state", e))?;
        }
    }

    pub async fn wait_snapshot_idle(&self) {
        let _installation = self.installation.write().await;
        let _operation = self.snapshot_operation.lock().await;
    }

    async fn run_snapshot<T, F, Fut>(&self, operation: F) -> StorageResult<T>
    where
        T: Send + 'static,
        F: FnOnce(Self) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = StorageResult<T>> + Send + 'static,
    {
        let guard = self.snapshot_operation.clone().lock_owned().await;
        let this = self.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let result = operation(this.clone()).await;
            if let Err(error) = &result {
                this.record_durable_state(Err(error.to_string()));
            }
            result
        })
        .await
        .map_err(|e| {
            self.record_durable_state(Err(e.to_string()));
            storage_error("Snapshot task failed", e)
        })?
    }

    async fn build_consistent_snapshot(&self) -> StorageResult<Snapshot<KTypeConfig>> {
        let (state, contents) = self
            .state_store
            .build_state_snapshot()
            .await
            .map_err(|e| storage_error("Build consistent state snapshot", e))?;
        let meta = SnapshotMeta {
            last_log_id: state.last_applied_log_id,
            last_membership: state.last_membership,
            snapshot_id: SnapshotManager::generate_snapshot_id(state.last_applied_log_id.as_ref()),
        };
        let snapshot = KSnapshotData::new(meta.clone(), contents.data);
        let started = std::time::Instant::now();
        let result = self.snapshot_manager.save_snapshot_to_file(snapshot).await;
        info!(
            "Snapshot build publish: id={}, elapsed_ms={}, success={}",
            meta.snapshot_id,
            started.elapsed().as_millis(),
            result.is_ok()
        );
        result?;
        let published = self.snapshot_manager.load_published_snapshot(&meta).await?;
        let file = published.open_snapshot().await?;
        *self.published_snapshot.lock().unwrap() = Some(published);
        let started = std::time::Instant::now();
        if let Err(error) = self
            .snapshot_manager
            .clean_old_snapshots(&meta.snapshot_id)
            .await
        {
            error!("Snapshot cleanup failed: {error}");
        }
        info!(
            "Snapshot build cleanup: id={}, elapsed_ms={}",
            meta.snapshot_id,
            started.elapsed().as_millis()
        );
        info!(
            "Built consistent state snapshot: id={}, last_log_id={:?}",
            meta.snapshot_id, meta.last_log_id
        );
        self.record_durable_state(Ok(meta.last_log_id));
        Ok(Snapshot {
            meta,
            snapshot: Box::new(file),
        })
    }
}

impl RaftStateMachine<KTypeConfig> for KLogStateMachine {
    type SnapshotBuilder = Self;

    async fn applied_state(&mut self) -> StorageResult<(Option<KLogId>, KStoredMembership)> {
        let meta = self
            .state_store
            .load_state_machine_meta()
            .await
            .map_err(|e| storage_error("Read applied state", e))?
            .unwrap_or_default();
        Ok((meta.last_applied_log_id, meta.last_membership))
    }

    async fn apply<I>(&mut self, entries: I) -> StorageResult<Vec<KLogResponse>>
    where
        I: IntoIterator<Item = Entry<KTypeConfig>> + OptionalSend,
        I::IntoIter: OptionalSend,
    {
        let _installation = self.installation.read().await;
        let mut replies = Vec::new();
        for entry in entries {
            let log_id = entry.log_id;
            let response = self.state_store.apply_entry(entry).await.map_err(|e| {
                self.record_durable_state(Err(e.to_string()));
                storage_error(&format!("Apply log {log_id}"), e)
            })?;
            self.record_durable_state(Ok(Some(log_id)));
            replies.push(response);
        }
        Ok(replies)
    }

    async fn get_snapshot_builder(&mut self) -> Self::SnapshotBuilder {
        self.clone()
    }
    async fn begin_receiving_snapshot(
        &mut self,
    ) -> StorageResult<Box<crate::snapshot_io::SnapshotFile>> {
        self.snapshot_manager.begin_receiving_snapshot().await
    }

    async fn install_snapshot(
        &mut self,
        meta: &KSnapshotMeta,
        snapshot: Box<crate::snapshot_io::SnapshotFile>,
    ) -> StorageResult<()> {
        let meta = meta.clone();
        let installation = self.installation.clone().write_owned().await;
        self.run_snapshot(move |this| async move {
            let _installation = installation;
            let meta = &meta;

            info!(
                "Installing state snapshot: id={}, last_log_id={:?}",
                meta.snapshot_id, meta.last_log_id
            );
            let (staged, data) = this.snapshot_manager.stage_snapshot(meta, snapshot).await?;
            let result = this
                .state_store
                .install_state_snapshot(
                    KLogStateSnapshot {
                        data: data.klog_data,
                    },
                    Some(KLogStateMachineMeta {
                        maintenance: Default::default(),
                        last_applied_log_id: meta.last_log_id,
                        last_membership: meta.last_membership.clone(),
                        dedup_clock_ms: 0,
                        meta_revision: 0,
                    }),
                )
                .await
                .map_err(|e| storage_error("Install state snapshot", e));
            if let Err(error) = result {
                return Err(error);
            }
            this.snapshot_manager
                .publish_staged_snapshot(meta, &staged)
                .await?;
            let published = this.snapshot_manager.load_published_snapshot(meta).await?;
            *this.published_snapshot.lock().unwrap() = Some(published);
            this.snapshot_manager
                .clean_old_snapshots(&meta.snapshot_id)
                .await?;
            this.record_durable_state(Ok(meta.last_log_id));
            info!("Installed state snapshot: id={}", meta.snapshot_id);
            Ok(())
        })
        .await
    }

    async fn get_current_snapshot(&mut self) -> StorageResult<Option<Snapshot<KTypeConfig>>> {
        let started = std::time::Instant::now();
        let _installation = self.installation.clone().read_owned().await;
        let applied = self
            .applied_state()
            .await
            .inspect_err(|error| {
                self.record_durable_state(Err(error.to_string()));
            })?
            .0;
        let published = self.published_snapshot.lock().unwrap().clone();
        if let Some(snapshot) = published
            && snapshot.meta.last_log_id <= applied
            && snapshot.meta.last_log_id >= self.snapshot_recovery_floor
        {
            let file = snapshot.open_snapshot().await.inspect_err(|error| {
                self.record_durable_state(Err(error.to_string()));
            })?;
            info!(
                "Reusing current snapshot: id={}, last_log_id={:?}, applied={:?}, source=published, elapsed_ms={}",
                snapshot.meta.snapshot_id,
                snapshot.meta.last_log_id,
                applied,
                started.elapsed().as_millis()
            );
            return Ok(Some(Snapshot {
                meta: snapshot.meta,
                snapshot: Box::new(file),
            }));
        }
        self.run_snapshot(move |mut this| async move {
            let applied = this.applied_state().await?.0;
            if let Some((_, snapshot)) = this
                .snapshot_manager
                .load_snapshot_at_or_before(applied)
                .await?
                && snapshot.meta.last_log_id >= this.snapshot_recovery_floor
            {
                let file = snapshot.open_snapshot().await?;
                *this.published_snapshot.lock().unwrap() = Some(snapshot.clone());
                info!("Reusing current snapshot: id={}, last_log_id={:?}, applied={:?}, recovery_floor={:?}", snapshot.meta.snapshot_id, snapshot.meta.last_log_id, applied, this.snapshot_recovery_floor);
                return Ok(Some(Snapshot {
                    meta: snapshot.meta,
                    snapshot: Box::new(file),
                }));
            }
            if applied.is_some() {
                info!(
                    "Rebuilding current snapshot from applied state {:?}",
                    applied
                );
                return this.build_consistent_snapshot().await.map(Some);
            }
            Ok(None)
        })
        .await
    }
}

impl RaftSnapshotBuilder<KTypeConfig> for KLogStateMachine {
    async fn build_snapshot(&mut self) -> StorageResult<Snapshot<KTypeConfig>> {
        self.run_snapshot(|this| async move { this.build_consistent_snapshot().await })
            .await
    }
}
