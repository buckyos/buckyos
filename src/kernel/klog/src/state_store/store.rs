use super::{KLogQueryBudget, KLogQueryLimits, query_budget_error};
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

#[cfg(test)]
type SnapshotBuildGate = (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>);

pub type KLogSnapshotBuild = Box<dyn FnOnce() -> KResult<KLogStateSnapshot> + Send>;

pub struct KLogStateSnapshot {
    pub data: crate::snapshot_io::SnapshotPayload,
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
    fn snapshot_resources(&self) -> Option<Arc<crate::snapshot_io::SnapshotResources>> {
        None
    }
    async fn expired_requests(&self, clock_ms: u64, limit: usize) -> KResult<Vec<String>>;
    async fn commit_apply(&self, update: KLogStateUpdate) -> KResult<()>;
    async fn append(&self, entries: Vec<KLogEntry>) -> KResult<()>;
    async fn query(
        &self,
        query: KLogQuery,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Vec<KLogEntry>>;
    async fn get_meta(
        &self,
        key: &str,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Option<KLogMetaEntry>>;
    async fn list_meta(
        &self,
        prefix: Option<&str>,
        after: Option<&str>,
        limit: usize,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Vec<KLogMetaEntry>>;
    async fn build_snapshot(&self) -> KResult<KLogStateSnapshot>;
    async fn prepare_snapshot(&self) -> KResult<KLogSnapshotBuild> {
        let snapshot = self.build_snapshot().await?;
        Ok(Box::new(move || Ok(snapshot)))
    }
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

#[derive(Clone)]
pub struct KLogStateStoreManager {
    state_store: KLogStateStoreRef,
    query_limits: KLogQueryLimits,
    next_log_id: Arc<AtomicU64>,
    mutation: Arc<Mutex<()>>,
    snapshot_build: Arc<Mutex<()>>,
    #[cfg(test)]
    snapshot_build_gate: Arc<std::sync::Mutex<Option<SnapshotBuildGate>>>,
    readers: Arc<tokio::sync::Semaphore>,
}

impl std::fmt::Debug for KLogStateStoreManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KLogStateStoreManager")
            .field("next_log_id", &self.peek_next_log_id())
            .finish()
    }
}

impl KLogStateStoreManager {
    pub fn snapshot_resource_report(&self) -> Option<crate::snapshot_io::SnapshotResourceReport> {
        self.state_store.snapshot_resources().map(|r| r.report())
    }
    pub async fn new(state_store: KLogStateStoreRef) -> KResult<Self> {
        let backend = state_store.clone();
        let runtime = tokio::runtime::Handle::current();
        let next =
            tokio::task::spawn_blocking(move || runtime.block_on(backend.load_next_log_id()))
                .await
                .map_err(Self::task_error)??
                .unwrap_or(1);
        Ok(Self {
            state_store,
            query_limits: KLogQueryLimits::default(),
            next_log_id: Arc::new(AtomicU64::new(next)),
            mutation: Arc::new(Mutex::new(())),
            snapshot_build: Arc::new(Mutex::new(())),
            #[cfg(test)]
            snapshot_build_gate: Default::default(),
            readers: Arc::new(tokio::sync::Semaphore::new(4)),
        })
    }

    pub fn with_query_limits(mut self, limits: KLogQueryLimits) -> KResult<Self> {
        limits.validate().map_err(KLogError::InvalidFormat)?;
        self.query_limits = limits;
        Ok(self)
    }

    pub fn query_limits(&self) -> KLogQueryLimits {
        self.query_limits
    }

    async fn run_query<T, F, Fut>(&self, locked: bool, operation: F) -> KResult<T>
    where
        T: Send + 'static,
        F: FnOnce(Self, KLogQueryBudget) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = KResult<T>>,
    {
        let budget = KLogQueryBudget::new(self.query_limits);
        let _cancellation = budget.cancellation();
        let task = async {
            if locked {
                self.run_locked(move |this| operation(this, budget)).await
            } else {
                self.run_read(move |this| operation(this, budget)).await
            }
        };
        tokio::time::timeout(
            std::time::Duration::from_millis(self.query_limits.timeout_ms),
            task,
        )
        .await
        .map_err(|_| query_budget_error("elapsed_ms", self.query_limits.timeout_ms))?
    }

    pub async fn wait_io_idle(&self) -> KResult<()> {
        let _snapshot = self.snapshot_build.lock().await;
        let _mutation = self.mutation.lock().await;
        let _reads = self
            .readers
            .clone()
            .acquire_many_owned(4)
            .await
            .map_err(|e| KLogError::InvalidFormat(e.to_string()))?;
        Ok(())
    }

    fn task_error(error: tokio::task::JoinError) -> KLogError {
        let message = format!("State store blocking task failed: {error}");
        error!("{message}");
        KLogError::InvalidFormat(message)
    }

    async fn run_locked<T, F, Fut>(&self, operation: F) -> KResult<T>
    where
        T: Send + 'static,
        F: FnOnce(Self) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = KResult<T>>,
    {
        let guard = self.mutation.clone().lock_owned().await;
        let runtime = tokio::runtime::Handle::current();
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            runtime.block_on(operation(this))
        })
        .await
        .map_err(Self::task_error)?
    }

    async fn run_read<T, F, Fut>(&self, operation: F) -> KResult<T>
    where
        T: Send + 'static,
        F: FnOnce(Self) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = KResult<T>>,
    {
        let permit = self
            .readers
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| KLogError::InvalidFormat(e.to_string()))?;
        let runtime = tokio::runtime::Handle::current();
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            runtime.block_on(operation(this))
        })
        .await
        .map_err(Self::task_error)?
    }

    pub async fn apply_entry(&self, entry: Entry<KTypeConfig>) -> KResult<KLogResponse> {
        self.run_locked(move |this| async move {
            let mut meta = this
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
                    update.delete_requests = this
                        .state_store
                        .expired_requests(meta.dedup_clock_ms, MAINTENANCE_BATCH_SIZE)
                        .await?;
                    let state = &mut meta.maintenance;
                    if state.retained_through < state.retention_target {
                        update.delete_logs = this
                            .state_store
                            .query(
                                KLogQuery {
                                    end_id: Some(state.retention_target),
                                    limit: MAINTENANCE_BATCH_SIZE,
                                    ..Default::default()
                                },
                                &mut KLogQueryBudget::unlimited(),
                            )
                            .await?;
                        state.retained_through =
                            if update.delete_logs.len() == MAINTENANCE_BATCH_SIZE {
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
                        (Some(id), Some(context)) if !context.scope.is_empty() => {
                            Some(context.key(id))
                        }
                        (None, None) => None,
                        _ => {
                            return Err(KLogError::InvalidFormat(
                                "Append idempotency context is inconsistent".into(),
                            ));
                        }
                    };
                    let existing = match dedup_key.as_deref() {
                        Some(key) => {
                            this.state_store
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
                        let next =
                            meta.maintenance.last_log_id.checked_add(1).ok_or_else(|| {
                                KLogError::InvalidFormat("Log ID exhausted".into())
                            })?;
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
                    let current = this
                        .state_store
                        .get_meta(&item.key, &mut KLogQueryBudget::unlimited())
                        .await?;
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
                    let prev_meta = this
                        .state_store
                        .get_meta(&key, &mut KLogQueryBudget::unlimited())
                        .await?;
                    let current_revision = prev_meta.as_ref().map(|item| item.revision);
                    if let Some(expected) = expected_revision
                        .filter(|expected| current_revision.unwrap_or(0) != *expected)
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
            this.state_store.commit_apply(update).await?;
            if let Some(next) = next {
                this.next_log_id.fetch_max(next, Ordering::SeqCst);
            }
            Ok(response)
        })
        .await
    }

    pub async fn append(&self, entries: Vec<KLogEntry>) -> KResult<()> {
        self.run_locked(move |this| async move {
            let next = entries
                .iter()
                .map(|e| e.id.saturating_add(1))
                .max()
                .unwrap_or(1);
            this.state_store.append(entries).await?;
            this.next_log_id.fetch_max(next, Ordering::SeqCst);
            Ok(())
        })
        .await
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
        self.build_state_snapshot()
            .await
            .map(|(_, snapshot)| snapshot)
    }

    #[cfg(test)]
    pub(crate) fn pause_next_snapshot_build(
        &self,
        entered: Arc<tokio::sync::Notify>,
        resume: Arc<tokio::sync::Notify>,
    ) {
        *self.snapshot_build_gate.lock().unwrap() = Some((entered, resume));
    }

    pub async fn build_state_snapshot(&self) -> KResult<(KLogStateMachineMeta, KLogStateSnapshot)> {
        let started = std::time::Instant::now();
        let slot = self.snapshot_build.clone().lock_owned().await;
        let slot_wait = started.elapsed();
        let waiting = std::time::Instant::now();
        let guard = self.mutation.clone().lock_owned().await;
        let mutation_wait = waiting.elapsed();
        let locked = std::time::Instant::now();
        let runtime = tokio::runtime::Handle::current();
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let dispatched = locked.elapsed();
            let capture = runtime.block_on(async {
                let meta = this.state_store.load_state_machine_meta().await?.unwrap_or_default();
                let build = this.state_store.prepare_snapshot().await?;
                Ok::<_, KLogError>((meta, build))
            });
            let mutation_hold = locked.elapsed();
            drop(guard);
            info!("Snapshot build capture: slot_wait_ms={}, mutation_wait_ms={}, dispatch_ms={}, mutation_hold_ms={}, success={}", slot_wait.as_millis(), mutation_wait.as_millis(), dispatched.as_millis(), mutation_hold.as_millis(), capture.is_ok());
            let (meta, build) = capture?;
            #[cfg(test)]
            {
                let gate = this.snapshot_build_gate.lock().unwrap().take();
                if let Some((entered, resume)) = gate {
                    entered.notify_one();
                    runtime.block_on(tokio::time::timeout(std::time::Duration::from_secs(30), resume.notified()))
                        .map_err(|e| KLogError::InvalidFormat(format!("Snapshot test gate timed out: {e}")))?;
                }
            }
            let materialize = std::time::Instant::now();
            let result = build();
            info!("Snapshot build materialize: last_log_id={:?}, elapsed_ms={}, total_ms={}, success={}", meta.last_applied_log_id, materialize.elapsed().as_millis(), started.elapsed().as_millis(), result.is_ok());
            Ok((meta, result?))
        })
        .await
        .map_err(Self::task_error)?
    }

    pub async fn capacity_sample(&self, now_ms: u64) -> crate::capacity::KLogCapacitySample {
        use crate::capacity::{CAPACITY_SAMPLE_TIMEOUT_MS, KLogCapacitySample};
        let Ok(guard) = self.mutation.clone().try_lock_owned() else {
            return KLogCapacitySample::Busy;
        };
        let runtime = tokio::runtime::Handle::current();
        let this = self.clone();
        let mut task = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let result = runtime.block_on(this.read_capacity_state(now_ms));
            if let Err(error) = &result {
                warn!("Capacity state sampling failed: {error}");
            }
            result
        });
        match tokio::time::timeout(
            std::time::Duration::from_millis(CAPACITY_SAMPLE_TIMEOUT_MS),
            &mut task,
        )
        .await
        {
            Ok(Ok(Ok(state))) => KLogCapacitySample::Ready { state },
            Ok(Ok(Err(error))) => KLogCapacitySample::Error {
                message: error.to_string(),
            },
            Ok(Err(error)) => KLogCapacitySample::Error {
                message: Self::task_error(error).to_string(),
            },
            Err(_) => {
                task.abort();
                warn!("Capacity state sampling exceeded {CAPACITY_SAMPLE_TIMEOUT_MS}ms");
                KLogCapacitySample::TimedOut
            }
        }
    }

    pub async fn capacity_state(&self, now_ms: u64) -> KResult<crate::capacity::KLogCapacityState> {
        self.run_locked(move |this| async move { this.read_capacity_state(now_ms).await })
            .await
    }

    async fn read_capacity_state(
        &self,
        now_ms: u64,
    ) -> KResult<crate::capacity::KLogCapacityState> {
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
        self.run_locked(move |this| async move {
            let meta = this
                .state_store
                .load_state_machine_meta()
                .await?
                .unwrap_or_default();
            Ok(
                meta.maintenance.retained_through < meta.maintenance.retention_target
                    || !this
                        .state_store
                        .expired_requests(now_ms.max(meta.dedup_clock_ms), 1)
                        .await?
                        .is_empty(),
            )
        })
        .await
    }

    pub async fn query_retained_entries(&self, query: KLogQuery) -> KResult<KLogQueryPage> {
        self.run_query(true, move |this, mut budget| async move {
            budget.check()?;
            let retained_through = this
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
                items: this.state_store.query(query, &mut budget).await?,
                retained_through,
            })
        })
        .await
    }

    pub async fn query_entries(&self, query: KLogQuery) -> KResult<Vec<KLogEntry>> {
        self.run_query(false, move |this, mut budget| async move {
            budget.check()?;
            this.state_store.query(query, &mut budget).await
        })
        .await
    }

    pub async fn get_meta_entry(&self, key: &str) -> KResult<Option<KLogMetaEntry>> {
        let key = key.to_owned();
        self.run_query(false, move |this, mut budget| async move {
            budget.check()?;
            this.state_store.get_meta(&key, &mut budget).await
        })
        .await
    }
    pub async fn list_meta_entries(
        &self,
        prefix: Option<&str>,
        limit: usize,
    ) -> KResult<Vec<KLogMetaEntry>> {
        let prefix = prefix.map(str::to_owned);
        self.run_query(false, move |this, mut budget| async move {
            budget.check()?;
            this.state_store
                .list_meta(prefix.as_deref(), None, limit, &mut budget)
                .await
        })
        .await
    }
    pub async fn query_meta_page(
        &self,
        key: Option<&str>,
        prefix: Option<&str>,
        after: Option<&str>,
        limit: usize,
        expected_revision: Option<u64>,
    ) -> KResult<KLogMetaPage> {
        let key = key.map(str::to_owned);
        let prefix = prefix.map(str::to_owned);
        let after = after.map(str::to_owned);
        self.run_query(true, move |this, mut budget| async move {
            budget.check()?;
            let revision = this
                .state_store
                .load_state_machine_meta()
                .await?
                .unwrap_or_default()
                .meta_revision;
            if expected_revision.is_some_and(|expected| expected != revision) {
                return Ok(KLogMetaPage::Stale { revision });
            }
            budget.limit_response_items(limit);
            let mut items = if let Some(key) = &key {
                this.state_store
                    .get_meta(key, &mut budget)
                    .await?
                    .into_iter()
                    .collect()
            } else {
                this.state_store
                    .list_meta(
                        prefix.as_deref(),
                        after.as_deref(),
                        limit.saturating_add(1),
                        &mut budget,
                    )
                    .await?
            };
            let has_more = key.is_none() && items.len() > limit;
            if has_more {
                items.truncate(limit);
            }
            Ok(KLogMetaPage::Page {
                items,
                revision,
                has_more,
            })
        })
        .await
    }

    pub async fn install_snapshot(&self, snapshot: KLogStateSnapshot) -> KResult<()> {
        self.install_state_snapshot(snapshot, None).await
    }
    pub async fn install_state_snapshot(
        &self,
        snapshot: KLogStateSnapshot,
        expected: Option<KLogStateMachineMeta>,
    ) -> KResult<()> {
        self.run_locked(move |this| async move {
            this.state_store
                .install_snapshot(snapshot, expected)
                .await?;
            let next = this.state_store.load_next_log_id().await?.unwrap_or(1);
            this.next_log_id.store(next, Ordering::SeqCst);
            Ok(())
        })
        .await
    }
    pub async fn load_state_machine_meta(&self) -> KResult<Option<KLogStateMachineMeta>> {
        self.run_read(move |this| async move { this.state_store.load_state_machine_meta().await })
            .await
    }
    pub async fn save_state_machine_meta(&self, meta: KLogStateMachineMeta) -> KResult<()> {
        self.run_locked(
            move |this| async move { this.state_store.save_state_machine_meta(meta).await },
        )
        .await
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
        has_more: bool,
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

#[cfg(test)]
mod blocking_tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn blocking_io_cancelled_reads_retain_their_concurrency_slots() {
        let manager =
            KLogStateStoreManager::new(Arc::new(Box::new(super::super::MemoryStateStore::new())))
                .await
                .unwrap();
        let mut releases = Vec::new();
        for _ in 0..4 {
            let (entered, started) = tokio::sync::oneshot::channel();
            let (release, blocked) = std::sync::mpsc::channel();
            let task = tokio::spawn({
                let manager = manager.clone();
                async move {
                    manager
                        .run_read(move |_| async move {
                            let _ = entered.send(());
                            blocked.recv_timeout(Duration::from_secs(3)).unwrap();
                            Ok(())
                        })
                        .await
                }
            });
            started.await.unwrap();
            task.abort();
            let _ = task.await;
            releases.push(release);
        }
        let (entered, mut started) = tokio::sync::oneshot::channel();
        let fifth = tokio::spawn({
            let manager = manager.clone();
            async move {
                manager
                    .run_read(move |_| async move {
                        let _ = entered.send(());
                        Ok(())
                    })
                    .await
            }
        });
        let premature = tokio::time::timeout(Duration::from_millis(30), &mut started)
            .await
            .is_ok();
        let mut drain = tokio::spawn({
            let manager = manager.clone();
            async move { manager.wait_io_idle().await }
        });
        let drained_early = tokio::time::timeout(Duration::from_millis(30), &mut drain)
            .await
            .is_ok();
        for release in releases {
            let _ = release.send(());
        }
        if !drained_early {
            tokio::time::timeout(Duration::from_secs(2), drain)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        }
        assert!(!drained_early);
        if !premature {
            tokio::time::timeout(Duration::from_secs(2), started)
                .await
                .unwrap()
                .unwrap();
        }
        fifth.await.unwrap().unwrap();
        assert!(!premature);
    }
}

#[cfg(test)]
mod query_cancellation_tests {
    use super::*;
    use std::time::Duration;

    async fn manager(timeout_ms: u64) -> KLogStateStoreManager {
        KLogStateStoreManager::new(Arc::new(Box::new(super::super::MemoryStateStore::new())))
            .await
            .unwrap()
            .with_query_limits(KLogQueryLimits {
                timeout_ms,
                ..Default::default()
            })
            .unwrap()
    }

    #[tokio::test]
    async fn query_budget_cancelled_scan_releases_mutation_lock_and_reader_slot() {
        for locked in [false, true] {
            let manager = manager(1_000).await;
            let (entered, started) = tokio::sync::oneshot::channel();
            let (stopped, finished) = tokio::sync::oneshot::channel();
            let task = tokio::spawn({
                let manager = manager.clone();
                async move {
                    manager
                        .run_query(locked, move |_, budget| async move {
                            entered.send(()).unwrap();
                            loop {
                                if let Err(error) = budget.check() {
                                    stopped.send(error).unwrap();
                                    return Ok(());
                                }
                                std::thread::sleep(Duration::from_millis(1));
                            }
                        })
                        .await
                }
            });
            started.await.unwrap();
            task.abort();
            let _ = task.await;
            let error = tokio::time::timeout(Duration::from_secs(1), finished)
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(error, KLogError::QueryBudgetExceeded { resource, .. } if resource == "cancelled")
            );
            tokio::time::timeout(Duration::from_secs(1), manager.wait_io_idle())
                .await
                .unwrap()
                .unwrap();
            manager
                .save_state_machine_meta(KLogStateMachineMeta::default())
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn query_budget_deadline_includes_waiting_for_mutation_lock() {
        let manager = manager(20).await;
        let guard = manager.mutation.lock().await;
        let result = manager.query_retained_entries(KLogQuery::default()).await;
        assert!(
            matches!(result, Err(KLogError::QueryBudgetExceeded { resource, .. }) if resource == "elapsed_ms")
        );
        drop(guard);
        manager.wait_io_idle().await.unwrap();
        assert!(
            manager
                .query_entries(KLogQuery::default())
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn query_budget_does_not_restrict_raft_meta_apply() {
        let manager = manager(1_000)
            .await
            .with_query_limits(KLogQueryLimits {
                max_scan_rows: 1,
                max_response_bytes: 1024,
                ..Default::default()
            })
            .unwrap();
        for index in 1..=2 {
            let response = manager
                .apply_entry(Entry {
                    log_id: openraft::LogId::new(openraft::CommittedLeaderId::new(1, 1), index),
                    payload: EntryPayload::Normal(KLogRequest::PutMeta {
                        item: KLogMetaEntry {
                            key: "large".into(),
                            value: "x".repeat(4096),
                            updated_at: index,
                            updated_by: 1,
                            revision: 0,
                        },
                        expected_revision: None,
                    }),
                })
                .await
                .unwrap();
            assert!(
                matches!(response, KLogResponse::MetaPutOk { revision, .. } if revision == index)
            );
        }
        assert!(matches!(
            manager.get_meta_entry("large").await,
            Err(KLogError::QueryBudgetExceeded { .. })
        ));
        assert_eq!(
            manager
                .load_state_machine_meta()
                .await
                .unwrap()
                .unwrap()
                .meta_revision,
            2
        );
    }
}
