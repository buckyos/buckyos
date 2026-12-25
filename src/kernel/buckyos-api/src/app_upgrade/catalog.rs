use super::*;
use rusqlite::{params, TransactionBehavior};
use unicode_normalization::UnicodeNormalization;

const IO: &str = "upgrade_storage_unavailable";
const DIR: &str = ".buckyos-rdb";
const SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];

pub fn app_upgrade_catalog_path(root: &Path, id: &AppInstanceId) -> Checked<PathBuf> {
    let base = app_rdb_directory(id.owner_user_id(), id.app_id().as_str(), U).ok_or(DENIED)?;
    let dir = format!("{base}/{DIR}");
    validate_app_owned_path(root, &dir).map_err(|_| DENIED)?;
    let path = root.join(dir).join("catalog.sqlite");
    validate_app_sqlite_files(&path).map_err(|_| DENIED)?;
    Ok(path)
}

fn sidecar(path: &Path, ext: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(ext);
    PathBuf::from(s)
}

pub(super) fn footprint(path: &Path) -> Checked<u64> {
    let mut bytes = 0u64;
    for suffix in [""].into_iter().chain(SIDECARS) {
        let p = sidecar(path, suffix);
        if p.try_exists().map_err(|_| IO)? {
            bytes = bytes.saturating_add(fs::metadata(p).map_err(|_| IO)?.len());
        }
    }
    Ok(bytes)
}

fn exists(path: &Path) -> Checked<bool> {
    validate_app_sqlite_files(path).map_err(|_| DENIED)?;
    if path.try_exists().map_err(|_| IO)? {
        return Ok(true);
    }
    for ext in SIDECARS {
        if sidecar(path, ext).try_exists().map_err(|_| IO)? {
            return Err(MISSING);
        }
    }
    Ok(false)
}

fn open(path: &Path, flags: OpenFlags) -> Checked<Connection> {
    Connection::open_with_flags(
        path,
        flags | OpenFlags::SQLITE_OPEN_NOFOLLOW | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| IO)
}

pub(super) fn probe(path: &Path) -> Checked<Option<u32>> {
    if !exists(path)? {
        return Ok(None);
    }
    check_version(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map(Some)
}

fn check_version(path: &Path, flags: OpenFlags) -> Checked<u32> {
    let db = open(path, flags)?;
    let tx = db.unchecked_transaction().map_err(|_| IO)?;
    let version: i64 = tx
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| "unknown_database")?;
    let populated: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='table')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "unknown_database")?;
    if !populated || !(1..=i32::MAX as i64).contains(&version) {
        return Err("unknown_database");
    }
    Ok(version as u32)
}

pub(super) fn require(path: &Path, version: u32) -> Checked<()> {
    if probe(path)?.ok_or(MISSING)? != version {
        return Err("schema_mismatch");
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub copy: AppRdbCopy,
    pub connection: Option<String>,
    pub retain_until: Option<u64>,
    pub initialized: bool,
}

impl Entry {
    pub fn new(copy: AppRdbCopy, connection: Option<String>) -> Self {
        Self {
            initialized: connection.is_some(),
            copy,
            connection,
            retain_until: None,
        }
    }

    pub fn path(&self, root: &Path, id: &AppInstanceId) -> Checked<PathBuf> {
        let c = &self.copy;
        if c.partition != U
            || !(1..=i32::MAX as u32).contains(&c.version)
            || c.copy_id.len() != 64
            || !c
                .copy_id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(INVALID);
        }
        if let Some(template) = &self.connection {
            if legacy_copy(id, &c.name, c.version, template) != *c {
                return Err(INVALID);
            }
            let cfg = RdbInstanceConfig {
                backend: RdbBackend::Sqlite,
                version: c.version.into(),
                schema: HashMap::new(),
                connection: template.clone(),
                partitions: vec![U],
            };
            return Ok(resolve_app_rdb(
                root,
                id.app_id().as_str(),
                id.owner_user_id(),
                &HashMap::from([(c.name.clone(), cfg)]),
                &c.name,
                Some(U),
            )?
            .path);
        }
        let path =
            app_upgrade_catalog_path(root, id)?.with_file_name(format!("{}.sqlite", c.copy_id));
        validate_app_sqlite_files(&path).map_err(|_| DENIED)?;
        Ok(path)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Task {
    pub plan: AppUpgradePlan,
    pub status: AppUpgradeStatus,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    pub id: AppInstanceId,
    pub active: Option<Task>,
    pub pending: Option<Task>,
    pub copies: BTreeMap<String, Entry>,
}

impl Catalog {
    pub fn new(id: &AppInstanceId) -> Self {
        Self {
            id: id.clone(),
            active: None,
            pending: None,
            copies: BTreeMap::new(),
        }
    }

    pub fn entry(&self, c: &AppRdbCopy) -> Checked<&Entry> {
        self.copies
            .get(&c.copy_id)
            .filter(|e| &e.copy == c)
            .ok_or(INVALID)
    }

    pub fn dependencies(&self) -> impl Iterator<Item = &AppRdbCopy> {
        self.active
            .iter()
            .flat_map(|t| t.status.targets.iter().chain(&t.status.sources))
            .chain(
                self.pending
                    .iter()
                    .flat_map(|t| t.plan.resources.iter().filter_map(|r| r.current.as_ref())),
            )
            .chain(
                self.pending
                    .iter()
                    .filter(|t| t.status.phase == "preparing")
                    .flat_map(move |t| {
                        t.status
                            .sources
                            .iter()
                            .chain(t.status.targets.iter().filter(move |c| {
                                self.copies.get(&c.copy_id).is_some_and(|e| e.initialized)
                            }))
                    }),
            )
    }

    fn referenced(&self, key: &str) -> bool {
        self.dependencies().any(|c| c.copy_id == key)
            || self.pending.as_ref().is_some_and(|t| {
                t.status.phase == "preparing" && t.status.targets.iter().any(|c| c.copy_id == key)
            })
    }

    pub fn verify(&self, root: &Path) -> Checked<()> {
        let mut paths = HashSet::new();
        for (key, entry) in &self.copies {
            let path = entry.path(root, &self.id)?;
            if *key != entry.copy.copy_id || entry.retain_until.is_some() && self.referenced(key) {
                return Err(INVALID);
            }
            for ext in [""].into_iter().chain(SIDECARS) {
                let key = sidecar(&path, ext)
                    .to_string_lossy()
                    .to_lowercase()
                    .nfc()
                    .collect::<String>();
                if !paths.insert(PathBuf::from(key)) {
                    return Err("instance_path_conflict");
                }
            }
        }
        if paths
            .iter()
            .any(|p| p.ancestors().skip(1).any(|a| paths.contains(a)))
        {
            return Err("instance_path_conflict");
        }
        for t in self.active.iter().chain(&self.pending) {
            let s = &t.status;
            if t.plan.schema_version != 1
                || s.target_deployment.app_instance_id != self.id
                || s.task_id != s.target_deployment.task_id
                || t.plan.target_version != s.target_version
            {
                return Err(INVALID);
            }
            if s.phase != "failed" {
                let mut names = HashSet::new();
                for target in &s.targets {
                    self.entry(target)?;
                    if !names.insert(&target.name) || s.sources.contains(target) {
                        return Err(INVALID);
                    }
                }
                if names.len() != t.plan.resources.len()
                    || t.plan.resources.iter().any(|r| {
                        !s.targets
                            .iter()
                            .any(|c| c.name == r.name && c.version == r.target)
                    })
                {
                    return Err(INVALID);
                }
                for source in &s.sources {
                    self.entry(source)?;
                    if !t.plan.resources.iter().any(|r| r.sources.contains(source)) {
                        return Err(INVALID);
                    }
                }
            }
        }
        if self.active.as_ref().is_some_and(|t| {
            t.status.phase != "serving"
                || t.status.active_deployment.as_ref() != Some(&t.status.target_deployment)
        }) || self
            .pending
            .as_ref()
            .is_some_and(|t| !matches!(t.status.phase.as_str(), "preparing" | "failed"))
        {
            return Err(INVALID);
        }
        for c in self.dependencies() {
            self.entry(c)?;
        }
        Ok(())
    }

    pub fn verify_dependencies(&self, root: &Path) -> Checked<()> {
        for c in self.dependencies() {
            let path = self.entry(c)?.path(root, &self.id)?;
            if !exists(&path)? {
                return Err(MISSING);
            }
            if check_version(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)? != c.version {
                return Err("schema_mismatch");
            }
        }
        Ok(())
    }

    pub fn mark_retired(&mut self, now: u64) {
        let retired = self
            .copies
            .keys()
            .filter(|k| !self.referenced(k))
            .cloned()
            .collect::<Vec<_>>();
        for key in retired {
            self.copies
                .get_mut(&key)
                .unwrap()
                .retain_until
                .get_or_insert(now.saturating_add(86400));
        }
    }

    pub fn collect(&mut self, root: &Path, now: u64) -> Checked<()> {
        let retired = self
            .copies
            .iter()
            .filter(|(key, e)| e.retain_until.is_some_and(|t| t <= now) && !self.referenced(key))
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        for key in retired {
            let path = self.copies[&key].path(root, &self.id)?;
            for ext in SIDECARS.into_iter().chain([""]) {
                let file = sidecar(&path, ext);
                if file.try_exists().map_err(|_| IO)? {
                    fs::remove_file(file).map_err(|_| IO)?;
                }
            }
            self.copies.remove(&key);
        }
        Ok(())
    }

    pub fn status(&self, root: &Path) -> Checked<AppUpgradeStatus> {
        let mut s = self
            .pending
            .as_ref()
            .or(self.active.as_ref())
            .ok_or(INVALID)?
            .status
            .clone();
        s.retained_bytes = 0;
        for entry in self.copies.values() {
            if s.phase != "failed" && s.targets.contains(&entry.copy)
                || s.phase == "failed"
                    && self
                        .active
                        .as_ref()
                        .is_some_and(|t| t.status.targets.contains(&entry.copy))
            {
                continue;
            }
            s.retained_bytes = s
                .retained_bytes
                .saturating_add(footprint(&entry.path(root, &self.id)?)?);
        }
        Ok(s)
    }
}

fn load(db: &Connection, id: &AppInstanceId) -> Checked<(i64, Catalog)> {
    let version: i64 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|_| INVALID)?;
    if version != 1 {
        return Err(INVALID);
    }
    let (rev, payload): (i64, String) = db
        .query_row(
            "SELECT revision,payload FROM catalog WHERE slot=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| INVALID)?;
    let catalog: Catalog = serde_json::from_str(&payload).map_err(|_| INVALID)?;
    if &catalog.id != id || rev < 1 {
        return Err(INVALID);
    }
    Ok((rev, catalog))
}

fn catalog_exists(path: &Path) -> Checked<bool> {
    if exists(path)? {
        return Ok(true);
    }
    let folder = path.parent().ok_or(INVALID)?;
    if folder.try_exists().map_err(|_| IO)?
        && fs::read_dir(folder).map_err(|_| IO)?.next().is_some()
    {
        return Err(INVALID);
    }
    Ok(false)
}

pub(super) fn read(root: &Path, id: &AppInstanceId) -> Checked<Option<Catalog>> {
    let path = app_upgrade_catalog_path(root, id)?;
    if !catalog_exists(&path)? {
        return Ok(None);
    }
    let db = open(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let (_, cat) = load(&db, id)?;
    cat.verify(root)?;
    Ok(Some(cat))
}

pub(super) fn change<T>(
    root: &Path,
    id: &AppInstanceId,
    create: bool,
    f: impl FnOnce(&mut Catalog) -> Checked<T>,
) -> Checked<T> {
    let path = app_upgrade_catalog_path(root, id)?;
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE;
    if !catalog_exists(&path)? {
        if !create {
            return Err(STALE);
        }
        fs::create_dir_all(path.parent().unwrap()).map_err(|_| IO)?;
        app_upgrade_catalog_path(root, id)?;
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let mut db = open(&path, flags)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| IO)?;
    let mut version: i64 = tx
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|_| INVALID)?;
    let (revision, mut catalog) = if version == 0 && create {
        version = tx
            .pragma_query_value(None, "schema_version", |r| r.get(0))
            .map_err(|_| INVALID)?;
        let allowed = [""]
            .into_iter()
            .chain(SIDECARS)
            .map(|suffix| sidecar(&path, suffix))
            .collect::<Vec<_>>();
        if version != 0
            || fs::read_dir(path.parent().ok_or(INVALID)?)
                .map_err(|_| IO)?
                .any(|entry| entry.map_or(true, |file| !allowed.contains(&file.path())))
        {
            return Err(INVALID);
        }
        tx.execute_batch("CREATE TABLE catalog(slot INTEGER PRIMARY KEY CHECK(slot=1),revision INTEGER NOT NULL,payload TEXT NOT NULL); PRAGMA user_version=1;").map_err(|_|IO)?;
        (0, Catalog::new(id))
    } else {
        load(&tx, id)?
    };
    catalog.verify(root)?;
    let result = f(&mut catalog)?;
    catalog.verify(root)?;
    let payload = serde_json::to_string(&catalog).map_err(|_| INVALID)?;
    let n = if revision == 0 {
        tx.execute("INSERT INTO catalog VALUES(1,1,?1)", [payload])
    } else {
        tx.execute(
            "UPDATE catalog SET revision=revision+1,payload=?1 WHERE slot=1 AND revision=?2",
            params![payload, revision],
        )
    }
    .map_err(|_| IO)?;
    if n != 1 {
        return Err(STALE);
    }
    tx.commit().map_err(|_| IO)?;
    Ok(result)
}

pub fn read_app_upgrade_status(
    root: &Path,
    id: &AppInstanceId,
) -> Result<Option<AppUpgradeStatus>, String> {
    Ok(read(root, id)?.map(|c| c.status(root)).transpose()?)
}

pub fn app_upgrade_inventory(
    root: &Path,
    id: &AppInstanceId,
    db: &Connection,
    installed: Option<&DeploymentIdentity>,
) -> Checked<Vec<(PathBuf, u32, bool)>> {
    let (_, cat) = load(db, id)?;
    cat.verify(root)?;
    if let Some(expected) = installed {
        if cat.active.as_ref().map(|t| &t.status.target_deployment) != Some(expected)
            || cat
                .pending
                .as_ref()
                .is_some_and(|t| t.status.phase == "preparing")
        {
            return Err(STALE);
        }
    }
    cat.copies
        .values()
        .map(|e| {
            Ok((
                e.path(root, id)?,
                e.copy.version,
                cat.dependencies().any(|c| c == &e.copy),
            ))
        })
        .collect()
}
