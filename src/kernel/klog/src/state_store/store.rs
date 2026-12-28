use crate::{
    KLogEntry, KLogError, KLogId, KLogLevel, KLogMetaEntry, KLogRequest, KLogResponse, KNode,
    KNodeId, KResult, KTypeConfig,
};
use openraft::{Entry, EntryPayload, StoredMembership};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

pub const KLOG_STATE_SCHEMA_VERSION: u64 = 2;
pub(crate) const REQUEST_DEDUP_WINDOW_MS: u64 = 5 * 60 * 1000;

pub struct KLogStateSnapshot {
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KLogMetaPutResult {
    Stored(KLogMetaEntry),
    VersionConflict {
        expected_revision: u64,
        current_revision: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KLogRequestDedup {
    pub log_id: u64,
    pub seen_at_ms: u64,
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
pub struct KLogStateMachineMeta {
    pub last_applied_log_id: Option<KLogId>,
    pub last_membership: StoredMembership<KNodeId, KNode>,
    pub dedup_clock_ms: u64,
}

#[derive(Debug, Default)]
pub struct KLogStateUpdate {
    pub state_machine_meta: KLogStateMachineMeta,
    pub append: Option<KLogEntry>,
    pub put_meta: Option<KLogMetaEntry>,
    pub delete_meta: Option<String>,
    pub request_dedup: Option<(String, KLogRequestDedup)>,
}

#[async_trait::async_trait]
pub trait KLogStateStore: Send + Sync {
    async fn commit_apply(&self, update: KLogStateUpdate) -> KResult<()>;
    async fn append(&self, entries: Vec<KLogEntry>) -> KResult<()>;
    async fn query(&self, query: KLogQuery) -> KResult<Vec<KLogEntry>>;
    async fn put_meta(&self, item: KLogMetaEntry) -> KResult<KLogMetaEntry>;
    async fn delete_meta(&self, key: &str) -> KResult<Option<KLogMetaEntry>>;
    async fn get_meta(&self, key: &str) -> KResult<Option<KLogMetaEntry>>;
    async fn list_meta(&self, prefix: Option<&str>, limit: usize) -> KResult<Vec<KLogMetaEntry>>;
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
    async fn lookup_recent_request_id(&self, request_id: &str, now_ms: u64)
    -> KResult<Option<u64>>;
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
            EntryPayload::Blank => KLogResponse::Empty,
            EntryPayload::Membership(membership) => {
                meta.last_membership = StoredMembership::new(Some(entry.log_id), membership);
                KLogResponse::Empty
            }
            EntryPayload::Normal(KLogRequest::AppendLog {
                item,
                accepted_at_ms,
            }) => {
                meta.dedup_clock_ms = meta.dedup_clock_ms.max(accepted_at_ms);
                let existing = match normalize_request_id(item.request_id.as_deref()) {
                    Some(id) => {
                        self.state_store
                            .lookup_recent_request_id(id, meta.dedup_clock_ms)
                            .await?
                    }
                    None => None,
                };
                if let Some(id) = existing {
                    KLogResponse::AppendOk { id }
                } else {
                    update.request_dedup =
                        normalize_request_id(item.request_id.as_deref()).map(|id| {
                            (
                                id.to_string(),
                                KLogRequestDedup {
                                    log_id: item.id,
                                    seen_at_ms: meta.dedup_clock_ms,
                                },
                            )
                        });
                    let id = item.id;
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
                    KLogResponse::MetaPutConflict {
                        key: item.key,
                        expected_revision: expected,
                        current_revision,
                    }
                } else {
                    item.revision = current_revision.unwrap_or(0).saturating_add(1);
                    let result = KLogResponse::MetaPutOk {
                        key: item.key.clone(),
                        revision: item.revision,
                    };
                    update.put_meta = Some(item);
                    result
                }
            }
            EntryPayload::Normal(KLogRequest::DeleteMeta { key }) => {
                let prev_meta = self.state_store.get_meta(&key).await?;
                update.delete_meta = Some(key.clone());
                KLogResponse::MetaDeleteOk {
                    key,
                    existed: prev_meta.is_some(),
                    prev_meta,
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

    pub async fn find_recent_request_id(&self, request_id: &str) -> KResult<Option<u64>> {
        match normalize_request_id(Some(request_id)) {
            Some(id) => {
                self.state_store
                    .lookup_recent_request_id(id, now_millis())
                    .await
            }
            None => Ok(None),
        }
    }

    pub async fn append_prepared_entry(&self, item: KLogEntry) -> KResult<u64> {
        let _guard = self.mutation.lock().await;
        if let Some(request_id) = normalize_request_id(item.request_id.as_deref())
            && let Some(id) = self
                .state_store
                .lookup_recent_request_id(request_id, now_millis())
                .await?
        {
            return Ok(id);
        }
        let id = item.id;
        self.state_store.append(vec![item]).await?;
        self.next_log_id
            .fetch_max(id.saturating_add(1), Ordering::SeqCst);
        Ok(id)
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

    pub async fn query_entries(&self, query: KLogQuery) -> KResult<Vec<KLogEntry>> {
        self.state_store.query(query).await
    }
    pub async fn put_meta_entry(&self, item: KLogMetaEntry) -> KResult<KLogMetaEntry> {
        let _guard = self.mutation.lock().await;
        self.state_store.put_meta(item).await
    }
    pub async fn put_meta_entry_with_expected_revision(
        &self,
        item: KLogMetaEntry,
        expected_revision: Option<u64>,
    ) -> KResult<KLogMetaPutResult> {
        let _guard = self.mutation.lock().await;
        if let Some(expected) = expected_revision {
            let current = self.state_store.get_meta(&item.key).await?;
            let revision = current.as_ref().map(|v| v.revision);
            if if expected == 0 {
                current.is_some()
            } else {
                revision != Some(expected)
            } {
                return Ok(KLogMetaPutResult::VersionConflict {
                    expected_revision: expected,
                    current_revision: revision,
                });
            }
        }
        Ok(KLogMetaPutResult::Stored(
            self.state_store.put_meta(item).await?,
        ))
    }
    pub async fn delete_meta_key(&self, key: &str) -> KResult<Option<KLogMetaEntry>> {
        let _guard = self.mutation.lock().await;
        self.state_store.delete_meta(key).await
    }
    pub async fn get_meta_entry(&self, key: &str) -> KResult<Option<KLogMetaEntry>> {
        self.state_store.get_meta(key).await
    }
    pub async fn list_meta_entries(
        &self,
        prefix: Option<&str>,
        limit: usize,
    ) -> KResult<Vec<KLogMetaEntry>> {
        self.state_store.list_meta(prefix, limit).await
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

pub(crate) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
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
