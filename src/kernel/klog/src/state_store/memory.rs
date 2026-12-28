use super::KLogQueryBudget;
use super::store::*;
use crate::{KLogEntry, KLogError, KLogMetaEntry, KResult};
use std::collections::{BTreeMap, BTreeSet};
use tokio::sync::Mutex;

pub struct MemoryStateStore {
    expiry: Mutex<BTreeSet<(u64, String)>>,
    data: Mutex<KLogStateSnapshotData>,
}

impl Default for MemoryStateStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryStateStore {
    pub fn new() -> Self {
        Self {
            expiry: Mutex::new(BTreeSet::new()),
            data: Mutex::new(KLogStateSnapshotData {
                schema_version: KLOG_STATE_SCHEMA_VERSION,
                entries: Vec::new(),
                meta_entries: Vec::new(),
                request_dedup: BTreeMap::new(),
                state_machine_meta: None,
                next_log_id: 1,
            }),
        }
    }
}

#[async_trait::async_trait]
impl KLogStateStore for MemoryStateStore {
    async fn expired_requests(&self, clock_ms: u64, limit: usize) -> KResult<Vec<String>> {
        Ok(self
            .expiry
            .lock()
            .await
            .iter()
            .take_while(|(seen, _)| clock_ms.saturating_sub(*seen) > REQUEST_DEDUP_WINDOW_MS)
            .take(limit)
            .map(|(_, key)| key.clone())
            .collect())
    }
    async fn commit_apply(&self, update: KLogStateUpdate) -> KResult<()> {
        let mut state = self.data.lock().await;
        if let Some(item) = update.append {
            state.next_log_id = state.next_log_id.max(item.id.saturating_add(1));
            state.entries.retain(|entry| entry.id != item.id);
            state.entries.push(item);
        }
        if let Some(item) = update.put_meta {
            state.meta_entries.retain(|entry| entry.key != item.key);
            state.meta_entries.push(item);
        }
        if let Some(key) = update.delete_meta {
            state.meta_entries.retain(|entry| entry.key != key);
        }
        let mut expiry = self.expiry.lock().await;
        if let Some((key, record)) = update.request_dedup {
            if let Some(old) = state.request_dedup.get(&key) {
                expiry.remove(&(old.seen_at_ms, key.clone()));
            }
            expiry.insert((record.seen_at_ms, key.clone()));
            state.request_dedup.insert(key, record);
        }
        for key in update.delete_requests {
            if let Some(record) = state.request_dedup.remove(&key) {
                expiry.remove(&(record.seen_at_ms, key));
            }
        }
        let ids: BTreeSet<_> = update.delete_logs.iter().map(|item| item.id).collect();
        state.entries.retain(|item| !ids.contains(&item.id));
        state.state_machine_meta = Some(update.state_machine_meta);
        Ok(())
    }

    async fn append(&self, entries: Vec<KLogEntry>) -> KResult<()> {
        let mut state = self.data.lock().await;
        for entry in entries {
            state.next_log_id = state.next_log_id.max(entry.id.saturating_add(1));
            state.entries.retain(|existing| existing.id != entry.id);
            state.entries.push(entry);
        }
        Ok(())
    }
    async fn query(
        &self,
        query: KLogQuery,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Vec<KLogEntry>> {
        budget.check()?;
        if query.limit == 0 {
            return Ok(Vec::new());
        }
        let state = self.data.lock().await;
        let logs = &state.entries;
        let source_filter = query
            .source
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let attr_key_filter = query
            .attr_key
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let attr_value_filter = query
            .attr_value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        if attr_key_filter.is_none() && attr_value_filter.is_some() {
            return Ok(Vec::new());
        }
        let mut entries = Vec::new();
        for e in logs {
            budget.scan_memory_item(e)?;
            if query.start_id.map(|start| e.id >= start).unwrap_or(true)
                && query.end_id.map(|end| e.id <= end).unwrap_or(true)
                && query.level.map(|level| e.level == level).unwrap_or(true)
                && source_filter
                    .map(|source| {
                        e.source
                            .as_deref()
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .map(|v| v == source)
                            .unwrap_or(false)
                    })
                    .unwrap_or(true)
                && attr_key_filter
                    .map(|key| {
                        e.attrs.get(key).is_some_and(|value| {
                            attr_value_filter
                                .map(|expect| value == expect)
                                .unwrap_or(true)
                        })
                    })
                    .unwrap_or(true)
            {
                entries.push(e);
            }
        }
        entries.sort_by_key(|e| e.id);
        if query.order == KLogQueryOrder::Desc {
            entries.reverse();
        }

        if entries.len() > query.limit {
            entries.truncate(query.limit);
        }

        entries
            .into_iter()
            .map(|item| {
                budget.emit(item)?;
                Ok(item.clone())
            })
            .collect()
    }

    async fn get_meta(
        &self,
        key: &str,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Option<KLogMetaEntry>> {
        budget.check()?;
        let state = self.data.lock().await;
        for item in &state.meta_entries {
            budget.scan_memory_item(item)?;
            if item.key == key.trim() {
                budget.emit(item)?;
                return Ok(Some(item.clone()));
            }
        }
        Ok(None)
    }

    async fn list_meta(
        &self,
        prefix: Option<&str>,
        after: Option<&str>,
        limit: usize,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Vec<KLogMetaEntry>> {
        budget.check()?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        let state = self.data.lock().await;
        let prefix = prefix.map(str::trim).filter(|s| !s.is_empty());
        let mut items = Vec::new();
        for item in &state.meta_entries {
            budget.scan_memory_item(item)?;
            if prefix.is_none_or(|p| item.key.starts_with(p))
                && after.is_none_or(|key| item.key.as_str() > key)
            {
                items.push(item);
            }
        }
        items.sort_by(|a, b| a.key.cmp(&b.key));
        items.truncate(limit);
        items
            .into_iter()
            .map(|item| {
                budget.emit(item)?;
                Ok(item.clone())
            })
            .collect()
    }
    async fn build_snapshot(&self) -> KResult<KLogStateSnapshot> {
        let mut state = self.data.lock().await.clone();
        state.entries.sort_by_key(|entry| entry.id);
        state.meta_entries.sort_by(|a, b| a.key.cmp(&b.key));
        let data = bincode::serde::encode_to_vec(&state, bincode::config::legacy())
            .map_err(|e| KLogError::InvalidFormat(e.to_string()))?;
        Ok(KLogStateSnapshot { data: data.into() })
    }
    async fn install_snapshot(
        &self,
        snapshot: KLogStateSnapshot,
        expected: Option<KLogStateMachineMeta>,
    ) -> KResult<()> {
        let (data, used): (KLogStateSnapshotData, usize) = bincode::serde::decode_from_slice(
            &snapshot
                .data
                .read_small()
                .map_err(|e| KLogError::InvalidFormat(e.to_string()))?,
            bincode::config::legacy(),
        )
        .map_err(|e| KLogError::InvalidFormat(e.to_string()))?;
        if data.schema_version != KLOG_STATE_SCHEMA_VERSION || used as u64 != snapshot.data.len() {
            return Err(KLogError::InvalidFormat(
                "Unsupported state snapshot schema or trailing bytes".into(),
            ));
        }
        validate_snapshot_meta(data.state_machine_meta.as_ref(), expected.as_ref())?;
        let mut state = self.data.lock().await;
        *self.expiry.lock().await = data
            .request_dedup
            .iter()
            .map(|(key, record)| (record.seen_at_ms, key.clone()))
            .collect();
        *state = data;
        Ok(())
    }
    async fn load_next_log_id(&self) -> KResult<Option<u64>> {
        Ok(Some(self.data.lock().await.next_log_id))
    }
    async fn save_next_log_id(&self, next: u64) -> KResult<()> {
        let mut state = self.data.lock().await;
        state.next_log_id = state.next_log_id.max(next);
        Ok(())
    }
    async fn load_state_machine_meta(&self) -> KResult<Option<KLogStateMachineMeta>> {
        Ok(self.data.lock().await.state_machine_meta.clone())
    }
    async fn save_state_machine_meta(&self, meta: KLogStateMachineMeta) -> KResult<()> {
        self.data.lock().await.state_machine_meta = Some(meta);
        Ok(())
    }
    async fn lookup_recent_request_id(
        &self,
        request_id: &str,
        now_ms: u64,
    ) -> KResult<Option<KLogRequestDedup>> {
        let state = self.data.lock().await;
        Ok(state
            .request_dedup
            .get(request_id.trim())
            .filter(|record| now_ms.saturating_sub(record.seen_at_ms) <= REQUEST_DEDUP_WINDOW_MS)
            .cloned())
    }
}
