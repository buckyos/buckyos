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
        state_store
            .load_state_machine_meta()
            .await
            .map_err(|e| storage_error("Load state metadata", e))?;
        Ok(Self {
            state_store,
            snapshot_manager,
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
        let mut replies = Vec::new();
        for entry in entries {
            let log_id = entry.log_id;
            let response = self
                .state_store
                .apply_entry(entry)
                .await
                .map_err(|e| storage_error(&format!("Apply log {log_id}"), e))?;
            replies.push(response);
        }
        Ok(replies)
    }

    async fn get_snapshot_builder(&mut self) -> Self::SnapshotBuilder {
        self.clone()
    }
    async fn begin_receiving_snapshot(&mut self) -> StorageResult<Box<tokio::fs::File>> {
        self.snapshot_manager.begin_receiving_snapshot().await
    }

    async fn install_snapshot(
        &mut self,
        meta: &KSnapshotMeta,
        snapshot: Box<tokio::fs::File>,
    ) -> StorageResult<()> {
        info!(
            "Installing state snapshot: id={}, last_log_id={:?}",
            meta.snapshot_id, meta.last_log_id
        );
        let (staged, data) = self.snapshot_manager.stage_snapshot(meta, snapshot).await?;
        let result = self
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
            let _ = tokio::fs::remove_file(&staged).await;
            return Err(error);
        }
        self.snapshot_manager
            .publish_staged_snapshot(meta, &staged)
            .await?;
        info!("Installed state snapshot: id={}", meta.snapshot_id);
        Ok(())
    }

    async fn get_current_snapshot(&mut self) -> StorageResult<Option<Snapshot<KTypeConfig>>> {
        let applied = self.applied_state().await?.0;
        if let Some((path, snapshot)) = self
            .snapshot_manager
            .load_snapshot_at_or_before(applied)
            .await?
            && snapshot.meta.last_log_id == applied
        {
            let file = tokio::fs::File::open(&path)
                .await
                .map_err(|e| storage_error("Open state snapshot", e))?;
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
            return self.build_snapshot().await.map(Some);
        }
        Ok(None)
    }
}

impl RaftSnapshotBuilder<KTypeConfig> for KLogStateMachine {
    async fn build_snapshot(&mut self) -> StorageResult<Snapshot<KTypeConfig>> {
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
        let snapshot = KSnapshotData::new(meta, contents.data);
        let path = self
            .snapshot_manager
            .save_snapshot_to_file(&snapshot)
            .await?;
        let file = tokio::fs::File::open(&path)
            .await
            .map_err(|e| storage_error("Open built snapshot", e))?;
        let id = snapshot.meta.snapshot_id.clone();
        let manager = self.snapshot_manager.clone();
        tokio::spawn(async move {
            if let Err(error) = manager.clean_old_snapshots(&id).await {
                error!("Snapshot cleanup failed: {}", error);
            }
        });
        info!(
            "Built consistent state snapshot: id={}, last_log_id={:?}",
            snapshot.meta.snapshot_id, snapshot.meta.last_log_id
        );
        Ok(Snapshot {
            meta: snapshot.meta,
            snapshot: Box::new(file),
        })
    }
}
