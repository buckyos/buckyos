use super::*;
use tokio::sync::RwLock;

#[cfg(all(test, target_os = "linux"))]
mod fd_limits;

const LAYOUT_HEADER: &str = "KLOG_STATE_LAYOUT_1\n";

#[derive(Debug, Clone)]
pub struct RocksDbStateStore {
    current: Arc<RwLock<Arc<RocksDbGeneration>>>,
    root: PathBuf,
    _lock: Arc<fs::File>,
    resources: Arc<SnapshotResources>,
    mode: RocksDbSnapshotMode,
    sync: bool,
}

fn sync_directory(path: &Path) -> KResult<()> {
    fs::File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(klog_err_io)
}

fn sync_tree(path: &Path, _resources: &SnapshotResources) -> KResult<()> {
    for entry in fs::read_dir(path).map_err(klog_err_io)? {
        let entry = entry.map_err(klog_err_io)?;
        if entry.file_type().map_err(klog_err_io)?.is_dir() {
            sync_tree(&entry.path(), _resources)?;
        } else {
            #[cfg(test)]
            _resources
                .sync_io(
                    "generation-sync",
                    entry.metadata().map_err(klog_err_io)?.len(),
                )
                .map_err(klog_err_io)?;
            fs::File::open(entry.path())
                .and_then(|f| f.sync_all())
                .map_err(|e| {
                    klog_err_with_context(
                        format!("Sync generation file {}", entry.path().display()),
                        e,
                    )
                })?;
        }
    }
    sync_directory(path)
}

fn valid_generation(name: &str) -> bool {
    name.strip_prefix("gen-")
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

fn check_directory(path: &Path) -> KResult<()> {
    if fs::symlink_metadata(path)
        .map_err(klog_err_io)?
        .file_type()
        .is_symlink()
    {
        return Err(klog_err("State directory must not be a symlink"));
    }
    Ok(())
}

impl RocksDbStateStore {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        Self::open_with_mode(path, RocksDbSnapshotMode::Checkpoint)
    }
    pub fn open_with_mode<P: AsRef<Path>>(
        path: P,
        mode: RocksDbSnapshotMode,
    ) -> Result<Self, String> {
        Self::open_with_mode_and_sync(path, mode, true)
    }
    pub fn open_with_mode_and_sync<P: AsRef<Path>>(
        path: P,
        mode: RocksDbSnapshotMode,
        sync: bool,
    ) -> Result<Self, String> {
        Self::open_with_resources(
            path,
            mode,
            sync,
            SnapshotResources::new(SnapshotLimits::default())?,
        )
    }
    pub fn open_with_resources<P: AsRef<Path>>(
        path: P,
        mode: RocksDbSnapshotMode,
        sync: bool,
        resources: Arc<SnapshotResources>,
    ) -> Result<Self, String> {
        Self::open_inner(path.as_ref(), mode, sync, resources).map_err(|e| e.to_string())
    }
    fn open_inner(
        root: &Path,
        mode: RocksDbSnapshotMode,
        sync: bool,
        resources: Arc<SnapshotResources>,
    ) -> KResult<Self> {
        fs::create_dir_all(root).map_err(klog_err_io)?;
        check_directory(root)?;
        let lock_path = root.join("STATE_LOCK");
        if fs::symlink_metadata(&lock_path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(klog_err("State lock must not be a symlink"));
        }
        let lock = Arc::new(
            fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(lock_path)
                .map_err(klog_err_io)?,
        );
        fs2::FileExt::try_lock_exclusive(lock.as_ref()).map_err(klog_err_io)?;
        if root.join("CURRENT").exists() {
            return Err(klog_err(
                "Unversioned experimental state layout; expected CURRENT_STATE layout 1",
            ));
        }
        let generations = root.join("generations");
        fs::create_dir_all(&generations).map_err(klog_err_io)?;
        check_directory(&generations)?;
        let pointer = root.join("CURRENT_STATE");
        let (name, existing) = match fs::symlink_metadata(&pointer) {
            Ok(m) => {
                if !m.is_file() || m.len() > 128 {
                    return Err(klog_err("Invalid state generation pointer"));
                }
                let text = fs::read_to_string(&pointer).map_err(klog_err_io)?;
                let name = text
                    .strip_prefix(LAYOUT_HEADER)
                    .filter(|n| valid_generation(n))
                    .ok_or_else(|| klog_err("Unsupported state layout or generation pointer"))?;
                (name.to_owned(), true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (format!("gen-{}", uuid::Uuid::now_v7()), false)
            }
            Err(e) => return Err(klog_err_io(e)),
        };
        if !existing
            && fs::read_dir(&generations)
                .map_err(klog_err_io)?
                .next()
                .is_some()
        {
            return Err(klog_err(
                "Missing CURRENT_STATE in non-empty generation directory; refusing to recreate state",
            ));
        }
        let path = generations.join(&name);
        if existing {
            check_directory(&path)?;
            if !path.join("CURRENT").is_file() {
                return Err(klog_err("Active state generation is missing"));
            }
        }
        let db = if existing {
            let db = open_rocksdb_with_cfs(&path, false).map_err(klog_err)?;
            validate_state_schema(&db, false).map_err(klog_err)?;
            db
        } else {
            create_rocksdb(&path).map_err(klog_err)?
        };
        let workspace = prepare_snapshot_workspace(root).map_err(klog_err)?;
        for entry in fs::read_dir(&generations).map_err(klog_err_io)? {
            let entry = entry.map_err(klog_err_io)?;
            let other = entry.file_name().to_string_lossy().to_string();
            if other != name && valid_generation(&other) {
                if entry.file_type().map_err(klog_err_io)?.is_dir() {
                    fs::remove_dir_all(entry.path()).map_err(klog_err_io)?;
                } else {
                    fs::remove_file(entry.path()).map_err(klog_err_io)?;
                }
            }
        }
        for entry in fs::read_dir(root).map_err(klog_err_io)? {
            let entry = entry.map_err(klog_err_io)?;
            if entry
                .file_name()
                .to_str()
                .and_then(|n| n.strip_prefix(".CURRENT_STATE-"))
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
                && !entry.file_type().map_err(klog_err_io)?.is_dir()
            {
                fs::remove_file(entry.path()).map_err(klog_err_io)?;
            }
        }
        if !existing {
            sync_tree(&path, &resources)?;
            sync_directory(&generations)?;
            Self::publish_pointer(root, &name, &resources)?;
            sync_directory(root)?;
        }
        let lifetime = SnapshotPath::new(
            path,
            resources.reserve(0, root).map_err(klog_err_io)?,
            false,
        );
        let inner = Self::generation(
            db,
            workspace,
            mode,
            sync,
            resources.clone(),
            lifetime,
            lock.clone(),
        );
        Ok(Self {
            current: Arc::new(RwLock::new(Arc::new(inner))),
            root: root.to_owned(),
            _lock: lock,
            resources,
            mode,
            sync,
        })
    }
    fn generation(
        db: DB,
        workspace: PathBuf,
        mode: RocksDbSnapshotMode,
        sync: bool,
        resources: Arc<SnapshotResources>,
        lifetime: Arc<SnapshotPath>,
        root_lock: Arc<fs::File>,
    ) -> RocksDbGeneration {
        RocksDbGeneration {
            db: Arc::new(db),
            workspace,
            snapshot_mode: mode,
            sync_write: sync,
            snapshot_builder: strategy_for_mode(mode),
            snapshot_installers: vec![Arc::new(EnumerateSnapshotStrategy)],
            lifetime: Some(lifetime),
            root_lock: Some(root_lock),
            resources,
            #[cfg(test)]
            fail_next_state_write: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(test)]
            fail_dedup_read: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(test)]
            fail_after_state_write: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }
    fn publish_pointer(root: &Path, name: &str, _resources: &SnapshotResources) -> KResult<()> {
        let temp = root.join(format!(".CURRENT_STATE-{}", uuid::Uuid::now_v7()));
        let result = (|| {
            #[cfg(test)]
            _resources
                .sync_io(
                    "pointer-create",
                    directory_bytes(&root.join("generations").join(name)).map_err(klog_err_io)?,
                )
                .map_err(klog_err_io)?;
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp)
                .map_err(klog_err_io)?;
            file.write_all(format!("{LAYOUT_HEADER}{name}").as_bytes())
                .map_err(klog_err_io)?;
            #[cfg(test)]
            _resources
                .sync_io("pointer-sync", file.metadata().map_err(klog_err_io)?.len())
                .map_err(klog_err_io)?;
            file.sync_all().map_err(klog_err_io)?;
            drop(file);
            fs::rename(&temp, root.join("CURRENT_STATE")).map_err(klog_err_io)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
    pub fn snapshot_mode(&self) -> RocksDbSnapshotMode {
        self.mode
    }
    pub fn snapshot_resources(&self) -> Arc<SnapshotResources> {
        self.resources.clone()
    }
    #[cfg(test)]
    pub(crate) fn test_index_counts(&self) -> KResult<(usize, usize, usize)> {
        self.current.try_read().unwrap().test_index_counts()
    }
    #[cfg(test)]
    pub(crate) fn fail_next_state_write(&self) {
        self.current.try_read().unwrap().fail_next_state_write();
    }
    #[cfg(test)]
    pub(crate) fn fail_next_dedup_read(&self) {
        self.current.try_read().unwrap().fail_next_dedup_read();
    }
    #[cfg(test)]
    pub(crate) fn fail_after_state_write(&self) {
        self.current.try_read().unwrap().fail_after_state_write();
    }

    async fn restore(
        &self,
        snapshot: KLogStateSnapshot,
        expected: Option<KLogStateMachineMeta>,
    ) -> KResult<()> {
        let limit = self.resources.limits.max_snapshot_bytes;
        if snapshot.data.len() > limit {
            return Err(klog_err("Snapshot exceeds byte limit"));
        }
        let name = format!("gen-{}", uuid::Uuid::now_v7());
        let path = self.root.join("generations").join(&name);
        let candidate = SnapshotPath::new(
            path.clone(),
            self.resources
                .reserve(
                    snapshot
                        .data
                        .len()
                        .saturating_mul(2)
                        .saturating_add(64 * 1024 * 1024)
                        .min(limit),
                    &self.root,
                )
                .map_err(klog_err_io)?,
            true,
        );
        let workspace = self.root.join(".snapshot-work");
        let stage_path = workspace.join(format!("stage-{}", uuid::Uuid::now_v7()));
        let stage = SnapshotPath::new(
            stage_path.clone(),
            self.resources
                .reserve(snapshot.data.len(), &self.root)
                .map_err(klog_err_io)?,
            true,
        );
        fs::create_dir(&stage_path).map_err(klog_err_io)?;
        let kind = read_file_archive(&snapshot.data, &stage_path, limit, &self.resources)?;
        let db = match kind {
            Some(true) => {
                let env = Env::new().map_err(klog_err_io)?;
                let opts = BackupEngineOptions::new(&stage_path).map_err(klog_err_io)?;
                let mut engine = BackupEngine::open(&opts, &env).map_err(klog_err_io)?;
                let mut opts = RestoreOptions::default();
                opts.set_keep_log_files(false);
                engine
                    .restore_from_latest_backup(&path, &path, &opts)
                    .map_err(klog_err_io)?;
                open_rocksdb_with_cfs(&path, false).map_err(klog_err)?
            }
            Some(false) => {
                fs::rename(&stage_path, &path).map_err(klog_err_io)?;
                open_rocksdb_with_cfs(&path, false).map_err(klog_err)?
            }
            None => create_rocksdb(&path).map_err(klog_err)?,
        };
        let next = Self::generation(
            db,
            workspace.clone(),
            self.mode,
            self.sync,
            self.resources.clone(),
            candidate.clone(),
            self._lock.clone(),
        );
        if kind.is_none() {
            let data = decode_snapshot_data(&snapshot.data.read_small().map_err(klog_err_io)?)?;
            next.replace_with_entries(data, expected.as_ref())?;
        }
        validate_state_schema(&next.db, false).map_err(klog_err)?;
        validate_snapshot_meta(
            next.read_persisted_state_machine_meta()?.as_ref(),
            expected.as_ref(),
        )?;
        validate_generation(&next.db)?;
        next.db.flush_wal(true).map_err(klog_err_io)?;
        for cf in [CF_LOGS, CF_META, CF_INDEX_LEVEL, CF_INDEX_SOURCE] {
            next.db
                .flush_cf(&next.db.cf_handle(cf).unwrap())
                .map_err(klog_err_io)?;
        }
        drop(next);
        #[cfg(test)]
        crash_at(&self.root, "quiesced");
        let bytes = directory_bytes(&path)
            .map_err(|e| klog_err_with_context("Measure candidate generation", e))?;
        candidate.shrink(bytes).map_err(klog_err_io)?;
        sync_tree(&path, &self.resources)?;
        sync_directory(path.parent().unwrap())?;
        let next = Self::generation(
            open_rocksdb_with_cfs(&path, false).map_err(klog_err)?,
            workspace,
            self.mode,
            self.sync,
            self.resources.clone(),
            candidate.clone(),
            self._lock.clone(),
        );
        drop(stage);
        let mut current = self.current.write().await;
        let old = current.lifetime.as_ref().unwrap().clone();
        let retired = self
            .resources
            .reserve_existing(
                directory_bytes(&old.path())
                    .map_err(|e| klog_err_with_context("Measure retiring generation", e))?,
            )
            .map_err(klog_err_io)?;
        #[cfg(test)]
        let next = {
            let mut next = next;
            if current.fail_next_state_write.swap(false, Ordering::SeqCst) {
                return Err(klog_err(
                    "Injected state batch failure before atomic commit",
                ));
            }
            next.fail_next_state_write = current.fail_next_state_write.clone();
            next.fail_dedup_read = current.fail_dedup_read.clone();
            next.fail_after_state_write = current.fail_after_state_write.clone();
            next
        };
        #[cfg(test)]
        crash_at(&self.root, "prepared");
        Self::publish_pointer(&self.root, &name, &self.resources)?;
        #[cfg(test)]
        crash_at(&self.root, "published");
        candidate.keep();
        old.replace_reservation(retired);
        *current = Arc::new(next);
        #[cfg(test)]
        let result = self
            .resources
            .sync_io("pointer-dir-sync", bytes)
            .map_err(klog_err_io)
            .and_then(|()| sync_directory(&self.root));
        #[cfg(not(test))]
        let result = sync_directory(&self.root);
        candidate.shrink(0).map_err(klog_err_io)?;
        if result.is_ok() {
            old.retire();
        } else {
            std::mem::forget(old);
        }
        result?;
        #[cfg(test)]
        crash_at(&self.root, "synced");
        #[cfg(test)]
        if current.fail_after_state_write.swap(false, Ordering::SeqCst) {
            return Err(klog_err("Injected failure after atomic state commit"));
        }
        Ok(())
    }
}

fn validate_generation(db: &DB) -> KResult<()> {
    let logs = db.cf_handle(CF_LOGS).unwrap();
    let level = db.cf_handle(CF_INDEX_LEVEL).unwrap();
    let source = db.cf_handle(CF_INDEX_SOURCE).unwrap();
    let meta = db.cf_handle(CF_META).unwrap();
    let mut max_id = 0;
    let mut levels = 0u64;
    let mut sources = 0u64;
    for item in db.iterator_cf(&logs, IteratorMode::Start) {
        let (key, value) = item.map_err(klog_err_io)?;
        let id = decode_entry_key(&key).ok_or_else(|| klog_err("Invalid snapshot log key"))?;
        if value.len() > crate::snapshot_io::MAX_INLINE_BYTES as usize {
            return Err(klog_err("Snapshot record exceeds 16 MiB"));
        }
        let (entry, used): (KLogEntry, _) = bincode::serde::decode_from_slice(
            &value,
            bincode::config::legacy().with_limit::<16777216>(),
        )
        .map_err(klog_err_io)?;
        if id != entry.id
            || used != value.len()
            || db
                .get_cf(&level, level_index_key(entry.level, id))
                .map_err(klog_err_io)?
                .as_deref()
                != Some(&[])
        {
            return Err(klog_err("Snapshot log/index mismatch"));
        }
        levels += 1;
        if let Some(name) = normalize_source(entry.source.as_deref()) {
            if db
                .get_cf(&source, source_index_key(name, id))
                .map_err(klog_err_io)?
                .as_deref()
                != Some(&[])
            {
                return Err(klog_err("Snapshot source index mismatch"));
            }
            sources += 1;
        }
        max_id = max_id.max(id);
    }
    for (cf, expected) in [(level, levels), (source, sources)] {
        let mut count = 0;
        for item in db.iterator_cf(&cf, IteratorMode::Start) {
            item.map_err(klog_err_io)?;
            count += 1;
        }
        if count != expected {
            return Err(klog_err("Snapshot contains extra index entries"));
        }
    }
    let next = db
        .get_cf(&meta, KEY_NEXT_LOG_ID_META)
        .map_err(klog_err_io)?
        .map(|v| decode_u64_be(&v))
        .transpose()?
        .unwrap_or(1);
    if next <= max_id {
        return Err(klog_err("Invalid snapshot next log ID"));
    }
    let mut dedup_count = 0;
    let mut expiry_count = 0;
    for item in db.iterator_cf(&meta, IteratorMode::Start) {
        let (key, value) = item.map_err(klog_err_io)?;
        if value.len() > crate::snapshot_io::MAX_INLINE_BYTES as usize {
            return Err(klog_err("Snapshot meta record exceeds 16 MiB"));
        }
        if let Some(request) = key.strip_prefix(KEY_REQUEST_DEDUP_PREFIX) {
            let (record, used): (KLogRequestDedup, _) = bincode::serde::decode_from_slice(
                &value,
                bincode::config::legacy().with_limit::<16777216>(),
            )
            .map_err(klog_err_io)?;
            let request = std::str::from_utf8(request).map_err(klog_err_io)?;
            if used != value.len()
                || db
                    .get_cf(&meta, expiry_key(record.seen_at_ms, request))
                    .map_err(klog_err_io)?
                    .as_deref()
                    != Some(&[])
            {
                return Err(klog_err("Snapshot dedup/expiry mismatch"));
            }
            dedup_count += 1;
        } else if key.starts_with(KEY_EXPIRY_PREFIX) {
            expiry_count += 1;
        } else if let Some(name) = key.strip_prefix(KEY_DATA_META_PREFIX) {
            let (entry, used): (KLogMetaEntry, _) = bincode::serde::decode_from_slice(
                &value,
                bincode::config::legacy().with_limit::<16777216>(),
            )
            .map_err(klog_err_io)?;
            if used != value.len() || entry.key.as_bytes() != name {
                return Err(klog_err("Snapshot meta key mismatch"));
            }
        }
    }
    if dedup_count != expiry_count {
        return Err(klog_err("Snapshot contains extra expiry entries"));
    }
    Ok(())
}

#[async_trait::async_trait]
impl KLogStateStore for RocksDbStateStore {
    fn snapshot_resources(&self) -> Option<Arc<SnapshotResources>> {
        Some(self.resources.clone())
    }
    async fn expired_requests(&self, clock_ms: u64, limit: usize) -> KResult<Vec<String>> {
        self.current
            .read()
            .await
            .expired_requests(clock_ms, limit)
            .await
    }
    async fn commit_apply(&self, update: KLogStateUpdate) -> KResult<()> {
        self.current.read().await.commit_apply(update).await
    }
    async fn append(&self, entries: Vec<KLogEntry>) -> KResult<()> {
        self.current.read().await.append(entries).await
    }
    async fn query(
        &self,
        query: KLogQuery,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Vec<KLogEntry>> {
        self.current.read().await.query(query, budget).await
    }
    async fn get_meta(
        &self,
        key: &str,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Option<KLogMetaEntry>> {
        self.current.read().await.get_meta(key, budget).await
    }
    async fn list_meta(
        &self,
        prefix: Option<&str>,
        after: Option<&str>,
        limit: usize,
        budget: &mut KLogQueryBudget,
    ) -> KResult<Vec<KLogMetaEntry>> {
        self.current
            .read()
            .await
            .list_meta(prefix, after, limit, budget)
            .await
    }
    async fn build_snapshot(&self) -> KResult<KLogStateSnapshot> {
        self.prepare_snapshot().await?()
    }
    async fn prepare_snapshot(&self) -> KResult<KLogSnapshotBuild> {
        let current = self.current.read().await;
        match self.mode {
            RocksDbSnapshotMode::Enumerate => {
                let snapshot = current.build_snapshot().await?;
                Ok(Box::new(move || Ok(snapshot)))
            }
            mode => current.prepare_file_archive(mode == RocksDbSnapshotMode::BackupEngine),
        }
    }
    async fn install_snapshot(
        &self,
        snapshot: KLogStateSnapshot,
        expected: Option<KLogStateMachineMeta>,
    ) -> KResult<()> {
        self.restore(snapshot, expected).await
    }
    async fn load_next_log_id(&self) -> KResult<Option<u64>> {
        self.current.read().await.load_next_log_id().await
    }
    async fn save_next_log_id(&self, id: u64) -> KResult<()> {
        self.current.read().await.save_next_log_id(id).await
    }
    async fn load_state_machine_meta(&self) -> KResult<Option<KLogStateMachineMeta>> {
        self.current.read().await.load_state_machine_meta().await
    }
    async fn save_state_machine_meta(&self, meta: KLogStateMachineMeta) -> KResult<()> {
        self.current
            .read()
            .await
            .save_state_machine_meta(meta)
            .await
    }
    async fn lookup_recent_request_id(
        &self,
        id: &str,
        now: u64,
    ) -> KResult<Option<KLogRequestDedup>> {
        self.current
            .read()
            .await
            .lookup_recent_request_id(id, now)
            .await
    }
}

#[cfg(test)]
fn crash_at(root: &Path, phase: &str) {
    if std::env::var("KLOG_CRASH_ROOT").is_ok_and(|p| Path::new(&p) == root)
        && std::env::var("KLOG_CRASH_PHASE").is_ok_and(|p| p == phase)
    {
        std::process::exit(73);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::common::{sample_state_entries, unique_test_path};

    async fn seed(store: &RocksDbStateStore, count: usize) -> anyhow::Result<()> {
        store
            .append(sample_state_entries().into_iter().take(count).collect())
            .await?;
        store
            .save_state_machine_meta(KLogStateMachineMeta {
                meta_revision: count as u64,
                ..Default::default()
            })
            .await?;
        Ok(())
    }

    async fn assert_count(store: &RocksDbStateStore, count: usize) -> anyhow::Result<()> {
        let rows = store
            .query(KLogQuery::default(), &mut KLogQueryBudget::unlimited())
            .await?;
        assert_eq!(rows.len(), count);
        assert_eq!(
            store
                .load_state_machine_meta()
                .await?
                .unwrap()
                .meta_revision,
            count as u64
        );
        validate_generation(&store.current.read().await.db)?;
        Ok(())
    }

    #[tokio::test]
    async fn generation_crash_publication_reopens_complete_state() -> anyhow::Result<()> {
        if let Ok(root) = std::env::var("KLOG_CRASH_ROOT") {
            let root = PathBuf::from(root);
            let source = RocksDbStateStore::open(root.with_extension("source"))
                .map_err(anyhow::Error::msg)?;
            seed(&source, 2).await?;
            let snapshot = source.build_snapshot().await?;
            let target = RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?;
            target.install_snapshot(snapshot, None).await?;
            panic!("crash point was not reached");
        }
        for phase in ["quiesced", "prepared", "published", "synced"] {
            let root = unique_test_path("generation_crash");
            let target = RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?;
            seed(&target, 1).await?;
            target.load_next_log_id().await?;
            drop(target);
            let status = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", "state_store::rocksdb::generation::tests::generation_crash_publication_reopens_complete_state", "--nocapture"])
                .env("KLOG_CRASH_ROOT", &root).env("KLOG_CRASH_PHASE", phase).status()?;
            assert_eq!(status.code(), Some(73));
            let target = RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?;
            assert_count(
                &target,
                if ["quiesced", "prepared"].contains(&phase) {
                    1
                } else {
                    2
                },
            )
            .await?;
            assert_eq!(fs::read_dir(root.join("generations"))?.count(), 1);
            assert_eq!(fs::read_dir(root.join(".snapshot-work"))?.count(), 0);
            drop(target);
            fs::remove_dir_all(&root)?;
            fs::remove_dir_all(root.with_extension("source"))?;
        }
        Ok(())
    }

    fn archive(path: &str, contents: &[u8]) -> Vec<u8> {
        use sha2::Digest;
        let mut result = CHECKPOINT_SNAPSHOT_PREFIX.to_vec();
        result.extend(1u32.to_be_bytes());
        result.extend((path.len() as u32).to_be_bytes());
        result.extend(path.as_bytes());
        result.extend((contents.len() as u64).to_be_bytes());
        result.extend(contents);
        result.extend(sha2::Sha256::digest(contents));
        result
    }

    #[tokio::test]
    async fn generation_rejects_malformed_archives_without_state_or_budget_leaks()
    -> anyhow::Result<()> {
        let root = unique_test_path("bad_stream_archive");
        let store = RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?;
        seed(&store, 1).await?;
        store.load_next_log_id().await?;
        let mut truncated = archive("CURRENT", b"manifest");
        truncated.pop();
        let mut corrupt = archive("CURRENT", b"manifest");
        *corrupt.last_mut().unwrap() ^= 1;
        let mut trailing = archive("CURRENT", b"manifest");
        trailing.push(0);
        let mut oversized = archive("CURRENT", b"");
        let offset = CHECKPOINT_SNAPSHOT_PREFIX.len() + 4 + 4 + "CURRENT".len();
        oversized[offset..offset + 8].copy_from_slice(&u64::MAX.to_be_bytes());
        let mut duplicate = archive("CURRENT", b"");
        let duplicate_record = duplicate[CHECKPOINT_SNAPSHOT_PREFIX.len() + 4..].to_vec();
        duplicate[CHECKPOINT_SNAPSHOT_PREFIX.len()..CHECKPOINT_SNAPSHOT_PREFIX.len() + 4]
            .copy_from_slice(&2u32.to_be_bytes());
        duplicate.extend(duplicate_record);
        for bytes in [
            archive("../outside", b"bad"),
            archive("/absolute", b"bad"),
            archive("a\\b", b"bad"),
            truncated,
            corrupt,
            trailing,
            oversized,
            duplicate,
        ] {
            assert!(
                store
                    .install_snapshot(KLogStateSnapshot { data: bytes.into() }, None)
                    .await
                    .is_err()
            );
            assert_count(&store, 1).await?;
            assert_eq!(store.resources.used(), 0);
            assert_eq!(fs::read_dir(root.join("generations"))?.count(), 1);
            assert_eq!(fs::read_dir(root.join(".snapshot-work"))?.count(), 0);
        }
        drop(store);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn generation_shared_budget_failure_preserves_state_and_releases_candidates()
    -> anyhow::Result<()> {
        let root = unique_test_path("restore_budget");
        let resources = SnapshotResources::new(SnapshotLimits {
            max_snapshot_bytes: 16 * 1024 * 1024,
            max_temporary_bytes: 16 * 1024 * 1024,
        })
        .unwrap();
        let target = RocksDbStateStore::open_with_resources(
            &root,
            RocksDbSnapshotMode::Checkpoint,
            true,
            resources.clone(),
        )
        .map_err(anyhow::Error::msg)?;
        seed(&target, 1).await?;
        target.load_next_log_id().await?;
        let error = target
            .install_snapshot(
                KLogStateSnapshot {
                    data: archive("CURRENT", b"test").into(),
                },
                None,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("budget exceeded"));
        assert_eq!(resources.used(), 0);
        assert_count(&target, 1).await?;
        assert_eq!(fs::read_dir(root.join("generations"))?.count(), 1);
        drop(target);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn generation_rejects_index_corruption_and_wrong_metadata_atomically()
    -> anyhow::Result<()> {
        let root = unique_test_path("restore_validation");
        let source = RocksDbStateStore::open(root.join("source")).map_err(anyhow::Error::msg)?;
        let target = RocksDbStateStore::open(root.join("target")).map_err(anyhow::Error::msg)?;
        seed(&source, 2).await?;
        seed(&target, 1).await?;
        target.load_next_log_id().await?;
        let expected = KLogStateMachineMeta {
            last_applied_log_id: Some(openraft::LogId::new(
                openraft::CommittedLeaderId::new(2, 2),
                99,
            )),
            ..Default::default()
        };
        assert!(
            target
                .install_snapshot(source.build_snapshot().await?, Some(expected))
                .await
                .is_err()
        );
        {
            let inner = source.current.read().await;
            inner
                .db
                .put_cf(&inner.db.cf_handle(CF_INDEX_LEVEL).unwrap(), b"bad", b"")?;
        }
        assert!(
            target
                .install_snapshot(source.build_snapshot().await?, None)
                .await
                .is_err()
        );
        assert_count(&target, 1).await?;
        assert_eq!(target.resources.used(), 0);
        drop(source);
        drop(target);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn generation_archive_reader_holds_directory_lock_after_store_is_dropped()
    -> anyhow::Result<()> {
        use std::io::Read;
        let root = unique_test_path("archive_lifetime");
        let store = RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?;
        seed(&store, 2).await?;
        let snapshot = store.build_snapshot().await?;
        let mut reader = snapshot.data.reader()?;
        let resources = store.snapshot_resources();
        drop(snapshot);
        drop(store);
        assert!(resources.used() > 0);
        assert!(RocksDbStateStore::open(&root).is_err());
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        assert!(bytes.starts_with(CHECKPOINT_SNAPSHOT_PREFIX));
        drop(reader);
        assert_eq!(resources.used(), 0);
        drop(RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn prepared_snapshot_pins_retired_generation_and_root_until_consumed_or_dropped()
    -> anyhow::Result<()> {
        for mode in [
            RocksDbSnapshotMode::Checkpoint,
            RocksDbSnapshotMode::BackupEngine,
        ] {
            for consume in [false, true] {
                let root = unique_test_path("prepared_snapshot_lifetime");
                let store = RocksDbStateStore::open_with_mode(root.join("db"), mode)
                    .map_err(anyhow::Error::msg)?;
                seed(&store, 2).await?;
                let resources = store.snapshot_resources();
                let old_path = store.current.read().await.lifetime.as_ref().unwrap().path();
                let prepared = store.prepare_snapshot().await?;
                let replacement = RocksDbStateStore::open(root.join("replacement"))
                    .map_err(anyhow::Error::msg)?;
                seed(&replacement, 1).await?;
                store
                    .install_snapshot(replacement.build_snapshot().await?, None)
                    .await?;
                assert_count(&store, 1).await?;
                assert!(old_path.exists());
                assert!(resources.used() > 0);
                drop(store);
                assert!(RocksDbStateStore::open(root.join("db")).is_err());
                if consume {
                    let snapshot = prepared()?;
                    assert!(!old_path.exists());
                    assert!(RocksDbStateStore::open(root.join("db")).is_err());
                    let replica = RocksDbStateStore::open(root.join("replica"))
                        .map_err(anyhow::Error::msg)?;
                    replica.install_snapshot(snapshot, None).await?;
                    assert_count(&replica, 2).await?;
                } else {
                    drop(prepared);
                    assert!(!old_path.exists());
                }
                assert_eq!(resources.used(), 0);
                assert_eq!(fs::read_dir(root.join("db/.snapshot-work"))?.count(), 0);
                let reopened =
                    RocksDbStateStore::open(root.join("db")).map_err(anyhow::Error::msg)?;
                assert_count(&reopened, 1).await?;
                drop((reopened, replacement));
                fs::remove_dir_all(root)?;
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn generation_reopen_rejects_missing_active_and_old_layout_without_recreating()
    -> anyhow::Result<()> {
        let root = unique_test_path("missing_generation");
        let store = RocksDbStateStore::open(&root).map_err(anyhow::Error::msg)?;
        assert!(RocksDbStateStore::open(&root).is_err());
        let path = store.current.read().await.lifetime.as_ref().unwrap().path();
        drop(store);
        let pointer = fs::read(root.join("CURRENT_STATE"))?;
        fs::remove_file(root.join("CURRENT_STATE"))?;
        assert!(RocksDbStateStore::open(&root).is_err());
        assert!(path.exists());
        fs::write(root.join("CURRENT_STATE"), pointer)?;
        fs::rename(&path, root.join("saved"))?;
        assert!(RocksDbStateStore::open(&root).is_err());
        assert!(!path.exists());
        fs::remove_dir_all(&root)?;
        fs::create_dir_all(&root)?;
        fs::write(root.join("CURRENT"), b"old experimental layout")?;
        assert!(RocksDbStateStore::open(&root).is_err());
        assert_eq!(fs::read(root.join("CURRENT"))?, b"old experimental layout");
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
