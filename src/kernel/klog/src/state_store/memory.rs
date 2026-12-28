use super::store::*;
use crate::{KLogEntry, KLogError, KLogMetaEntry, KResult};
use std::collections::BTreeMap;
use tokio::sync::Mutex;

pub struct MemoryStateStore {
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
        if let Some((key, record)) = update.request_dedup {
            state.request_dedup.insert(key, record);
        }
        state.state_machine_meta = Some(update.state_machine_meta);
        Ok(())
    }

    async fn append(&self, entries: Vec<KLogEntry>) -> KResult<()> {
        let mut state = self.data.lock().await;
        let now = now_millis();
        for entry in entries {
            if let Some(key) = normalize_request_id(entry.request_id.as_deref()) {
                state.request_dedup.insert(
                    key.to_string(),
                    KLogRequestDedup {
                        log_id: entry.id,
                        seen_at_ms: now,
                    },
                );
            }
            state.next_log_id = state.next_log_id.max(entry.id.saturating_add(1));
            state.entries.retain(|existing| existing.id != entry.id);
            state.entries.push(entry);
        }
        Ok(())
    }
    async fn query(&self, query: KLogQuery) -> KResult<Vec<KLogEntry>> {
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
        let mut entries = logs
            .iter()
            .filter(|e| {
                query.start_id.map(|start| e.id >= start).unwrap_or(true)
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
            })
            .cloned()
            .collect::<Vec<_>>();
        drop(state);

        entries.sort_by_key(|e| e.id);
        if query.order == KLogQueryOrder::Desc {
            entries.reverse();
        }

        if entries.len() > query.limit {
            entries.truncate(query.limit);
        }

        Ok(entries)
    }

    async fn put_meta(&self, mut item: KLogMetaEntry) -> KResult<KLogMetaEntry> {
        let mut state = self.data.lock().await;
        item.revision = state
            .meta_entries
            .iter()
            .find(|entry| entry.key == item.key)
            .map(|entry| entry.revision)
            .unwrap_or(0)
            .saturating_add(1);
        state.meta_entries.retain(|entry| entry.key != item.key);
        state.meta_entries.push(item.clone());
        Ok(item)
    }
    async fn delete_meta(&self, key: &str) -> KResult<Option<KLogMetaEntry>> {
        let mut state = self.data.lock().await;
        Ok(state
            .meta_entries
            .iter()
            .position(|item| item.key == key)
            .map(|index| state.meta_entries.remove(index)))
    }
    async fn get_meta(&self, key: &str) -> KResult<Option<KLogMetaEntry>> {
        Ok(self
            .data
            .lock()
            .await
            .meta_entries
            .iter()
            .find(|item| item.key == key)
            .cloned())
    }
    async fn list_meta(&self, prefix: Option<&str>, limit: usize) -> KResult<Vec<KLogMetaEntry>> {
        let state = self.data.lock().await;
        let prefix = prefix.map(str::trim).filter(|s| !s.is_empty());
        let mut items: Vec<_> = state
            .meta_entries
            .iter()
            .filter(|item| prefix.is_none_or(|p| item.key.starts_with(p)))
            .cloned()
            .collect();
        items.sort_by(|a, b| a.key.cmp(&b.key));
        items.truncate(limit);
        Ok(items)
    }
    async fn build_snapshot(&self) -> KResult<KLogStateSnapshot> {
        let mut state = self.data.lock().await.clone();
        state.entries.sort_by_key(|entry| entry.id);
        state.meta_entries.sort_by(|a, b| a.key.cmp(&b.key));
        let data = bincode::serde::encode_to_vec(&state, bincode::config::legacy())
            .map_err(|e| KLogError::InvalidFormat(e.to_string()))?;
        Ok(KLogStateSnapshot { data })
    }
    async fn install_snapshot(
        &self,
        snapshot: KLogStateSnapshot,
        expected: Option<KLogStateMachineMeta>,
    ) -> KResult<()> {
        let (data, used): (KLogStateSnapshotData, usize) =
            bincode::serde::decode_from_slice(&snapshot.data, bincode::config::legacy())
                .map_err(|e| KLogError::InvalidFormat(e.to_string()))?;
        if data.schema_version != KLOG_STATE_SCHEMA_VERSION || used != snapshot.data.len() {
            return Err(KLogError::InvalidFormat(
                "Unsupported state snapshot schema or trailing bytes".into(),
            ));
        }
        validate_snapshot_meta(data.state_machine_meta.as_ref(), expected.as_ref())?;
        *self.data.lock().await = data;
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
    ) -> KResult<Option<u64>> {
        let state = self.data.lock().await;
        Ok(state
            .request_dedup
            .get(request_id.trim())
            .filter(|record| now_ms.saturating_sub(record.seen_at_ms) <= REQUEST_DEDUP_WINDOW_MS)
            .map(|record| record.log_id))
    }
}
