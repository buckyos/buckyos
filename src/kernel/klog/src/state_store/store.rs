use crate::{
    KLogEntry, KLogError, KLogId, KLogLevel, KLogMetaEntry, KLogRequest, KLogResponse, KNode,
    KNodeId, KResult, KTypeConfig,
};
use openraft::{Entry, EntryPayload, StoredMembership};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Mutex;

pub const KLOG_STATE_SCHEMA_VERSION: u64 = 4;
pub const MAINTENANCE_BATCH_SIZE: usize = 128;
pub(crate) const REQUEST_DEDUP_WINDOW_MS: u64 = 5 * 60 * 1000;

pub struct KLogStateSnapshot {
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KLogRequestDedup {
    pub log_id: u64,
    pub seen_at_ms: u64,
    pub fingerprint: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KLogStateSnapshotData {
    pub schema_version: u64,
    pub entries: Vec<KLogEntry>,
    pub meta_entries: Vec<KLogMetaEntry>,
    pub request_dedup: BTreeMap<String, KLogRequestDedup>,
    pub state_machine_meta: Option<KLogStateMachineMeta>,
    pub next_log_id: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum KLogQueryOrder {
    #[default]
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KLogQuery {
    pub start_id: Option<u64>,
    pub end_id: Option<u64>,
    pub limit: usize,
    pub order: KLogQueryOrder,
    pub level: Option<KLogLevel>,
    pub source: Option<String>,
    pub attr_key: Option<String>,
    pub attr_value: Option<String>,
}

impl Default for KLogQuery {
    fn default() -> Self {
        Self {
            start_id: None,
            end_id: None,
            limit: 100,
            order: KLogQueryOrder::Asc,
            level: None,
            source: None,
            attr_key: None,
            attr_value: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KLogMaintenanceState {
    pub last_log_id: u64,
    pub retention_target: u64,
    pub retained_through: u64,
    pub dedup_removed: u64,
    pub logs_removed: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KLogStateMachineMeta {
    pub maintenance: KLogMaintenanceState,
    pub last_applied_log_id: Option<KLogId>,
    pub last_membership: StoredMembership<KNodeId, KNode>,
    pub dedup_clock_ms: u64,
    pub meta_revision: u64,
}

#[derive(Debug, Default)]
pub struct KLogStateUpdate {
    pub delete_requests: Vec<String>,
    pub delete_logs: Vec<KLogEntry>,
    pub state_machine_meta: KLogStateMachineMeta,
    pub append: Option<KLogEntry>,
    pub put_meta: Option<KLogMetaEntry>,
    pub delete_meta: Option<String>,
    pub request_dedup: Option<(String, KLogRequestDedup)>,
}

#[async_trait::async_trait]
pub trait KLogStateStore: Send + Sync {
    async fn expired_requests(&self, clock_ms: u64, limit: usize) -> KResult<Vec<String>>;
    async fn commit_apply(&self, update: KLogStateUpdate) -> KResult<()>;
    async fn append(&self, entries: Vec<KLogEntry>) -> KResult<()>;
    async fn query(&self, query: KLogQuery) -> KResult<Vec<KLogEntry>>;
    async fn get_meta(&self, key: &str) -> KResult<Option<KLogMetaEntry>>;
    async fn list_meta(
        &self,
        prefix: Option<&str>,
        after: Option<&str>,
        limit: usize,
    ) -> KResult<Vec<KLogMetaEntry>>;
    async fn build_snapshot(&self) -> KResult<KLogStateSnapshot>;
    async fn install_snapshot(
        &self,
        snapshot: KLogStateSnapshot,
        expected: Option<KLogStateMachineMeta>,
    ) -> KResult<()>;
    async fn load_next_log_id(&self) -> KResult<Option<u64>>;
    async fn save_next_log_id(&self, next_log_id: u64) -> KResult<()>;
    async fn load_state_machine_meta(&self) -> KResult<Option<KLogStateMachineMeta>>;
    async fn save_state_machine_meta(&self, meta: KLogStateMachineMeta) -> KResult<()>;
    async fn lookup_recent_request_id(
        &self,
        request_id: &str,
        now_ms: u64,
    ) -> KResult<Option<KLogRequestDedup>>;
}

pub type KLogStateStoreRef = Arc<Box<dyn KLogStateStore>>;

pub struct KLogStateStoreManager {
    state_store: KLogStateStoreRef,
    next_log_id: AtomicU64,
    mutation: Mutex<()>,
}

impl std::fmt::Debug for KLogStateStoreManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KLogStateStoreManager")
            .field("next_log_id", &self.peek_next_log_id())
            .finish()
    }
}

impl KLogStateStoreManager {
    pub async fn new(state_store: KLogStateStoreRef) -> KResult<Self> {
        let next = state_store.load_next_log_id().await?.unwrap_or(1);
        Ok(Self {
            state_store,
            next_log_id: AtomicU64::new(next),
            mutation: Mutex::new(()),
        })
    }

    pub async fn apply_entry(&self, entry: Entry<KTypeConfig>) -> KResult<KLogResponse> {
        let _guard = self.mutation.lock().await;
        let mut meta = self
            .state_store
            .load_state_machine_meta()
            .await?
            .unwrap_or_default();
        meta.last_applied_log_id = Some(entry.log_id);
        let mut update = KLogStateUpdate::default();
        let response = match entry.payload {
            EntryPayload::Normal(KLogRequest::AdvanceRetention {
                through,
                expected_target,
            }) => {
                let state = &mut meta.maintenance;
                if expected_target != state.retention_target
                    || through < state.retention_target
                    || through > state.last_log_id
                {
                    KLogResponse::RetentionConflict {
                        current_target: state.retention_target,
                        last_log_id: state.last_log_id,
                    }
                } else {
                    state.retention_target = through;
                    KLogResponse::Maintenance(state.clone())
                }
            }
            EntryPayload::Normal(KLogRequest::Maintain { accepted_at_ms }) => {
                meta.dedup_clock_ms = meta.dedup_clock_ms.max(accepted_at_ms);
                update.delete_requests = self
                    .state_store
                    .expired_requests(meta.dedup_clock_ms, MAINTENANCE_BATCH_SIZE)
                    .await?;
                let state = &mut meta.maintenance;
                if state.retained_through < state.retention_target {
                    update.delete_logs = self
                        .state_store
                        .query(KLogQuery {
                            end_id: Some(state.retention_target),
                            limit: MAINTENANCE_BATCH_SIZE,
                            ..Default::default()
                        })
                        .await?;
                    state.retained_through = if update.delete_logs.len() == MAINTENANCE_BATCH_SIZE {
                        update.delete_logs.last().unwrap().id
                    } else {
                        state.retention_target
                    };
                }
                state.dedup_removed = state
                    .dedup_removed
                    .saturating_add(update.delete_requests.len() as u64);
                state.logs_removed = state
                    .logs_removed
                    .saturating_add(update.delete_logs.len() as u64);
                KLogResponse::Maintenance(state.clone())
            }
            EntryPayload::Blank => KLogResponse::Empty,
            EntryPayload::Membership(membership) => {
                meta.last_membership = StoredMembership::new(Some(entry.log_id), membership);
                KLogResponse::Empty
            }
            EntryPayload::Normal(KLogRequest::AppendLog {
                mut item,
                accepted_at_ms,
                idempotency,
            }) => {
                meta.dedup_clock_ms = meta.dedup_clock_ms.max(accepted_at_ms);
                let dedup_key = match (
                    normalize_request_id(item.request_id.as_deref()),
                    idempotency.as_ref(),
                ) {
                    (Some(id), Some(context)) if !context.scope.is_empty() => Some(context.key(id)),
                    (None, None) => None,
                    _ => {
                        return Err(KLogError::InvalidFormat(
                            "Append idempotency context is inconsistent".into(),
                        ));
                    }
                };
                let existing = match dedup_key.as_deref() {
                    Some(key) => {
                        self.state_store
                            .lookup_recent_request_id(key, meta.dedup_clock_ms)
                            .await?
                    }
                    None => None,
                };
                if let Some(record) = existing {
                    if record.fingerprint == idempotency.as_ref().unwrap().fingerprint {
                        KLogResponse::AppendOk { id: record.log_id }
                    } else {
                        KLogResponse::IdempotencyConflict {
                            request_id: item.request_id.unwrap(),
                        }
                    }
                } else {
                    let next = meta
                        .maintenance
                        .last_log_id
                        .checked_add(1)
                        .ok_or_else(|| KLogError::InvalidFormat("Log ID exhausted".into()))?;
                    item.id = item.id.max(next);
                    update.request_dedup = dedup_key.map(|key| {
                        (
                            key,
                            KLogRequestDedup {
                                log_id: item.id,
                                seen_at_ms: meta.dedup_clock_ms,
                                fingerprint: idempotency.as_ref().unwrap().fingerprint,
                            },
                        )
                    });
                    let id = item.id;
                    meta.maintenance.last_log_id = meta.maintenance.last_log_id.max(id);
                    update.append = Some(item);
                    KLogResponse::AppendOk { id }
                }
            }

            EntryPayload::Normal(KLogRequest::PutMeta {
                mut item,
                expected_revision,
            }) => {
                let current = self.state_store.get_meta(&item.key).await?;
                let current_revision = current.as_ref().map(|v| v.revision);
                if let Some(expected) = expected_revision.filter(|expected| {
                    if *expected == 0 {
                        current.is_some()
                    } else {
                        current_revision != Some(*expected)
                    }
                }) {
                    KLogResponse::MetaConflict {
                        key: item.key,
                        expected_revision: expected,
                        current_revision,
                    }
                } else {
                    meta.meta_revision = next_meta_revision(meta.meta_revision)?;
                    item.revision = meta.meta_revision;
                    let result = KLogResponse::MetaPutOk {
                        key: item.key.clone(),
                        revision: item.revision,
                    };
                    update.put_meta = Some(item);
                    result
                }
            }
            EntryPayload::Normal(KLogRequest::DeleteMeta {
                key,
                expected_revision,
            }) => {
                let prev_meta = self.state_store.get_meta(&key).await?;
                let current_revision = prev_meta.as_ref().map(|item| item.revision);
                if let Some(expected) =
                    expected_revision.filter(|expected| current_revision.unwrap_or(0) != *expected)
                {
                    KLogResponse::MetaConflict {
                        key,
                        expected_revision: expected,
                        current_revision,
                    }
                } else {
                    if prev_meta.is_some() {
                        meta.meta_revision = next_meta_revision(meta.meta_revision)?;
                        update.delete_meta = Some(key.clone());
                    }
                    KLogResponse::MetaDeleteOk {
                        key,
                        existed: prev_meta.is_some(),
                        prev_meta,
                    }
                }
            }
        };
        let next = update.append.as_ref().map(|item| item.id.saturating_add(1));
        update.state_machine_meta = meta;
        self.state_store.commit_apply(update).await?;
        if let Some(next) = next {
            self.next_log_id.fetch_max(next, Ordering::SeqCst);
        }
        Ok(response)
    }

    pub async fn append(&self, entries: Vec<KLogEntry>) -> KResult<()> {
        let _guard = self.mutation.lock().await;
        let next = entries
            .iter()
            .map(|e| e.id.saturating_add(1))
            .max()
            .unwrap_or(1);
        self.state_store.append(entries).await?;
        self.next_log_id.fetch_max(next, Ordering::SeqCst);
        Ok(())
    }

    pub fn alloc_log_id(&self) -> u64 {
        self.next_log_id.fetch_add(1, Ordering::SeqCst)
    }
    pub fn peek_next_log_id(&self) -> u64 {
        self.next_log_id.load(Ordering::SeqCst)
    }
    pub fn prepare_append_entry(&self, mut item: KLogEntry) -> KLogEntry {
        if item.id == 0 {
            item.id = self.alloc_log_id();
        }
        item
    }

    pub async fn build_snapshot(&self) -> KResult<KLogStateSnapshot> {
        let _guard = self.mutation.lock().await;
        self.state_store.build_snapshot().await
    }

    pub async fn build_state_snapshot(&self) -> KResult<(KLogStateMachineMeta, KLogStateSnapshot)> {
        let _guard = self.mutation.lock().await;
        let meta = self
            .state_store
            .load_state_machine_meta()
            .await?
            .unwrap_or_default();
        let snapshot = self.state_store.build_snapshot().await?;
        Ok((meta, snapshot))
    }

    pub async fn capacity_state(&self, now_ms: u64) -> KResult<crate::capacity::KLogCapacityState> {
        let _guard = self.mutation.lock().await;
        let meta = self
            .state_store
            .load_state_machine_meta()
            .await?
            .unwrap_or_default();
        let evaluated_at_ms = now_ms.max(meta.dedup_clock_ms);
        let expired = self
            .state_store
            .expired_requests(evaluated_at_ms, MAINTENANCE_BATCH_SIZE + 1)
            .await?;
        Ok(crate::capacity::KLogCapacityState {
            last_applied: meta.last_applied_log_id,
            evaluated_at_ms,
            dedup_clock_ms: meta.dedup_clock_ms,
            retention_pending: meta.maintenance.retained_through
                < meta.maintenance.retention_target,
            retention: meta.maintenance,
            expired_requests_sampled: expired.len().min(MAINTENANCE_BATCH_SIZE),
            expired_requests_has_more: expired.len() > MAINTENANCE_BATCH_SIZE,
            sample_limit: MAINTENANCE_BATCH_SIZE,
        })
    }

    pub async fn maintenance_needed(&self, now_ms: u64) -> KResult<bool> {
        let _guard = self.mutation.lock().await;
        let meta = self
            .state_store
            .load_state_machine_meta()
            .await?
            .unwrap_or_default();
        Ok(
            meta.maintenance.retained_through < meta.maintenance.retention_target
                || !self
                    .state_store
                    .expired_requests(now_ms.max(meta.dedup_clock_ms), 1)
                    .await?
                    .is_empty(),
        )
    }

    pub async fn query_retained_entries(&self, query: KLogQuery) -> KResult<KLogQueryPage> {
        let _guard = self.mutation.lock().await;
        let retained_through = self
            .state_store
            .load_state_machine_meta()
            .await?
            .unwrap_or_default()
            .maintenance
            .retained_through;
        if retained_through > 0
            && (query.start_id.is_some_and(|id| id <= retained_through)
                || query.end_id.is_some_and(|id| id <= retained_through))
        {
            return Ok(KLogQueryPage::Trimmed { retained_through });
        }
        Ok(KLogQueryPage::Page {
            items: self.state_store.query(query).await?,
            retained_through,
        })
    }

    pub async fn query_entries(&self, query: KLogQuery) -> KResult<Vec<KLogEntry>> {
        self.state_store.query(query).await
    }

    pub async fn get_meta_entry(&self, key: &str) -> KResult<Option<KLogMetaEntry>> {
        self.state_store.get_meta(key).await
    }
    pub async fn list_meta_entries(
        &self,
        prefix: Option<&str>,
        limit: usize,
    ) -> KResult<Vec<KLogMetaEntry>> {
        self.state_store.list_meta(prefix, None, limit).await
    }
    pub async fn query_meta_page(
        &self,
        key: Option<&str>,
        prefix: Option<&str>,
        after: Option<&str>,
        limit: usize,
        expected_revision: Option<u64>,
    ) -> KResult<KLogMetaPage> {
        let _guard = self.mutation.lock().await;
        let revision = self
            .state_store
            .load_state_machine_meta()
            .await?
            .unwrap_or_default()
            .meta_revision;
        if expected_revision.is_some_and(|expected| expected != revision) {
            return Ok(KLogMetaPage::Stale { revision });
        }
        let items = if let Some(key) = key {
            self.state_store.get_meta(key).await?.into_iter().collect()
        } else {
            self.state_store.list_meta(prefix, after, limit).await?
        };
        Ok(KLogMetaPage::Page { items, revision })
    }

    pub async fn install_snapshot(&self, snapshot: KLogStateSnapshot) -> KResult<()> {
        self.install_state_snapshot(snapshot, None).await
    }
    pub async fn install_state_snapshot(
        &self,
        snapshot: KLogStateSnapshot,
        expected: Option<KLogStateMachineMeta>,
    ) -> KResult<()> {
        let _guard = self.mutation.lock().await;
        self.state_store
            .install_snapshot(snapshot, expected)
            .await?;
        let next = self.state_store.load_next_log_id().await?.unwrap_or(1);
        self.next_log_id.store(next, Ordering::SeqCst);
        Ok(())
    }
    pub async fn load_state_machine_meta(&self) -> KResult<Option<KLogStateMachineMeta>> {
        self.state_store.load_state_machine_meta().await
    }
    pub async fn save_state_machine_meta(&self, meta: KLogStateMachineMeta) -> KResult<()> {
        let _guard = self.mutation.lock().await;
        self.state_store.save_state_machine_meta(meta).await
    }
}

pub type KLogStateStoreManagerRef = Arc<KLogStateStoreManager>;

pub(crate) fn normalize_request_id(id: Option<&str>) -> Option<&str> {
    id.map(str::trim).filter(|s| !s.is_empty())
}

fn next_meta_revision(current: u64) -> KResult<u64> {
    current
        .checked_add(1)
        .ok_or_else(|| KLogError::InvalidFormat("Meta revision exhausted".into()))
}

#[derive(Debug)]
pub enum KLogMetaPage {
    Page {
        items: Vec<KLogMetaEntry>,
        revision: u64,
    },
    Stale {
        revision: u64,
    },
}

pub(crate) fn validate_snapshot_meta(
    actual: Option<&KLogStateMachineMeta>,
    expected: Option<&KLogStateMachineMeta>,
) -> KResult<()> {
    if let Some(expected) = expected {
        let actual = actual.cloned().unwrap_or_default();
        if actual.last_applied_log_id != expected.last_applied_log_id
            || actual.last_membership != expected.last_membership
        {
            let message = format!(
                "Snapshot state metadata mismatch: expected={expected:?}, actual={actual:?}"
            );
            error!("{}", message);
            return Err(KLogError::InvalidFormat(message));
        }
    }
    Ok(())
}

pub enum KLogQueryPage {
    Page {
        items: Vec<KLogEntry>,
        retained_through: u64,
    },
    Trimmed {
        retained_through: u64,
    },
}
