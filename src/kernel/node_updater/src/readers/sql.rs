//! SQLite is never opened at its production path: even mode=ro may create -shm.
//! Copy the stopped main file and journal/WAL, then let SQLite recover the private copy.
use super::*;
use buckyos_api::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;

macro_rules! source_sql {
    ($path:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../", $path))
    };
}

type InstanceKey = (String, String);
fn key(service: &str, id: &str) -> InstanceKey {
    (service.into(), id.into())
}

pub(super) fn upgrades(ctx: &mut Context) -> Result<(), Failure> {
    let mut installed = BTreeMap::new();
    for (key, value) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(key) else {
            continue;
        };
        if let ["users", owner, "apps", app, "spec"] = key.split('/').collect::<Vec<_>>().as_slice() {
            let raw: serde_json::Value = config::decode(ctx, key, value)?;
            if raw["spec_config"]["rdb_upgrade"].is_null() {
                continue;
            }
            let spec: AppServiceSpec = config::decode(ctx, key, value)?;
            let id = &spec.app_instance_id;
            if id.owner_user_id() != *owner || id.app_id().as_str() != *app {
                return Err(ctx.unsupported(key, "inconsistent managed RDB identity"));
            }
            if !spec.is_installed() {
                continue;
            }
            let record_key = install_record_key(owner, id.app_id());
            if let Some(bytes) = ctx.snapshot.get(record_key.as_bytes()) {
                let record: InstallRecord = config::decode(ctx, &record_key, bytes)?;
                if record.state == InstallRecordState::Deploying
                    && record.target_deployment.as_ref() == Some(&spec.deployment)
                {
                    continue;
                }
            }
            installed.insert(app_upgrade_catalog_path(ctx.root, id)
                .map_err(|e| ctx.unsupported(key, e))?, spec.deployment);
            continue;
        }
        if !key.starts_with("system/scheduler/app_upgrade_snapshots/") {
            continue;
        }
        let snapshot: AppUpgradeSnapshot = config::decode(ctx, key, value)?;
        if snapshot.schema_version != APP_UPGRADE_SNAPSHOT_SCHEMA_VERSION
            || snapshot.key.upgrade_snapshot_key() != key
            || snapshot.target_deployment.app_instance_id != snapshot.key.app_instance_id
            || snapshot
                .prior_spec
                .as_ref()
                .is_some_and(|s| s.app_instance_id != snapshot.key.app_instance_id)
            || snapshot
                .prior_install_record
                .as_ref()
                .is_some_and(|r| r.app_instance_id != snapshot.key.app_instance_id)
        {
            return Err(ctx.unsupported(key, "invalid upgrade snapshot"));
        }
    }
    for owner_dir in ctx.entries(&ctx.root.join("data"))? {
        let Some(owner) = owner_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if matches!(owner, "home" | "srv" | "var" | "cache" | ".fsdb") {
            continue;
        }
        // nfs-server exports what is mounted here through a link, such as a NAS share. It holds no
        // app data: app_upgrade_catalog_path refuses an app whose directory is behind a link. So do
        // not follow it either, its target may be offline.
        let meta = fs::symlink_metadata(&owner_dir).map_err(|e| ctx.error(owner_dir.display(), e))?;
        if linked(&meta) || !meta.is_dir() {
            continue;
        }
        for dir in ctx.entries(&owner_dir)? {
            if !dir.is_dir() {
                continue;
            }
            let Some(app) = dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Ok(id) = format!("{app}@{owner}").parse::<AppInstanceId>() else {
                continue;
            };
            let folder = dir.join(".buckyos-rdb");
            if !folder
                .try_exists()
                .map_err(|e| ctx.error(folder.display(), e))?
            {
                continue;
            }
            let path = app_upgrade_catalog_path(ctx.root, &id)
                .map_err(|e| ctx.unsupported(dir.display(), e))?;
            if path.parent() != Some(folder.as_path()) {
                return Err(ctx.unsupported(dir.display(), "invalid RDB catalog identity"));
            }
            let catalog = Database::copy(ctx, &path)?
                .ok_or_else(|| ctx.error(path.display(), "RDB upgrade catalog is missing"))?;
            let expected = installed.remove(&path);
            let entries = app_upgrade_inventory(ctx.root, &id, &catalog.conn, expected.as_ref())
                .map_err(|e| ctx.unsupported(path.display(), e))?;
            for (copy, version, required) in entries {
                Database::check_app_catalog(ctx, &copy, Some(version), required)?;
            }
        }
    }
    if let Some(path) = installed.keys().next() {
        return Err(ctx.error(path.display(), "installed application is missing its RDB catalog"));
    }
    Ok(())
}

pub(super) fn discover(ctx: &mut Context) -> Result<(), Failure> {
    let defaults = [
        (
            TASK_MANAGER_SERVICE_NAME,
            TASK_MANAGER_RDB_INSTANCE_ID,
            task_manager_default_rdb_instance_config(),
        ),
        (
            TASK_MANAGER_SERVICE_NAME,
            TASK_DISPATCHER_RDB_INSTANCE_ID,
            task_dispatcher_default_rdb_instance_config(),
        ),
        (
            MSG_CENTER_SERVICE_NAME,
            MSG_CENTER_RDB_INSTANCE_ID,
            msg_center_default_rdb_instance_config(),
        ),
        (
            REPO_SERVICE_SERVICE_NAME,
            REPO_SERVICE_RDB_INSTANCE_ID,
            repo_service_default_rdb_instance_config(),
        ),
        (
            "aicc",
            AICC_USAGE_LOG_RDB_INSTANCE_ID,
            aicc_usage_log_default_rdb_instance_config(),
        ),
        (
            HOMESTATION_SERVICE_NAME,
            HOMESTATION_RDB_INSTANCE_ID,
            homestation_default_rdb_instance_config(),
        ),
        (
            NFS_SERVER_SERVICE_NAME,
            BUCKET_INDEX_RDB_INSTANCE_ID,
            bucket_index_rdb_instance_config(),
        ),
    ];
    let mut claimed = BTreeSet::new();
    let mut app_databases = Vec::new();
    for (k, v) in &ctx.snapshot {
        let Ok(name) = std::str::from_utf8(k) else {
            continue;
        };
        let parts: Vec<_> = name.split('/').collect();
        let (owner, app) = match parts.as_slice() {
            ["services", id, "spec"] => (None, *id),
            ["users", u, "apps", id, "spec"] => (Some(*u), *id),
            _ => continue,
        };
        let raw = std::str::from_utf8(v).map_err(|e| ctx.unsupported(name, e))?;
        let configs = parse_spec_rdb_instances(name, raw).map_err(|e| ctx.unsupported(name, e))?;
        if let Some(user) = owner {
            let paths = app_rdb_paths(ctx.root, app, user, &configs)
                .map_err(|e| ctx.unsupported(name, e))?;
            for (instance, _, path) in paths {
                claim(ctx, &mut claimed, &path)?;
                if ctx.owned.contains(&path) {
                    continue;
                }
                app_databases.push((format!("App {app} of {user}, instance {instance}"), path));
            }
            continue;
        }
        let instances: BTreeMap<_, _> = configs.into_iter().collect();
        for (id, cfg) in &instances {
            let paths = offline_rdb_paths(ctx.root, app, None, id, cfg)
                .map_err(|e| ctx.unsupported(format!("{name}/{id}"), e))?;
            let known = defaults
                .iter()
                .find(|(service, instance, _)| *service == app && *instance == id);
            if let Some((_, _, expected)) = known {
                // These owners open named partitions with get_rdb_instance_in.
                // Others use get_rdb_instance, which accepts any single partition.
                if matches!(
                    id.as_str(),
                    TASK_MANAGER_RDB_INSTANCE_ID
                        | MSG_CENTER_RDB_INSTANCE_ID
                        | REPO_SERVICE_RDB_INSTANCE_ID
                ) {
                    if expected
                        .partitions
                        .iter()
                        .any(|p| !cfg.partitions.contains(p))
                    {
                        return Err(
                            ctx.unsupported(name, format!("missing required partition for {id}"))
                        );
                    }
                } else if paths.len() != 1 {
                    return Err(ctx.unsupported(name, format!("ambiguous partition for {id}")));
                }
            }
            for (_, path) in paths {
                claim(ctx, &mut claimed, &path)?;
                if known.is_some() {
                    ctx.rdb.entry(key(app, id)).or_default().push(path);
                } else if ctx.exists(&path)? {
                    return Err(
                        ctx.unsupported(path.display(), format!("no data reader for {name}/{id}"))
                    );
                }
            }
        }
    }
    for (service, id, cfg) in defaults {
        let k = key(service, id);
        if ctx.rdb.contains_key(&k) {
            continue;
        }
        // An interrupted install can leave the owned DB with missing binary/spec.
        let paths =
            offline_rdb_paths(ctx.root, service, None, id, &cfg).map_err(|e| ctx.error(id, e))?;
        for (_, path) in &paths {
            claim(ctx, &mut claimed, path)?;
        }
        ctx.rdb
            .insert(k, paths.into_iter().map(|(_, p)| p).collect());
    }
    for (instance, path) in app_databases {
        Database::check_app_catalog(ctx, &path, None, false).map_err(|mut failure| {
            failure.reason = format!("{} ({instance})", failure.reason);
            failure
        })?;
    }
    Ok(())
}

struct Database {
    src: PathBuf,
    staged: PathBuf,
    conn: Connection,
}

fn suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn claim(ctx: &Context, claimed: &mut BTreeSet<PathBuf>, path: &Path) -> Result<(), Failure> {
    for ext in ["", "-journal", "-wal", "-shm"] {
        if !claimed.insert(suffix(path, ext)) {
            return Err(ctx.unsupported(path.display(), "overlapping instance paths"));
        }
    }
    Ok(())
}

impl Database {
    fn copy(ctx: &mut Context, src: &Path) -> Result<Option<Self>, Failure> {
        let db = Self::recover(ctx, src, false)?;
        if let Some(db) = &db {
            db.verify(ctx)?;
        }
        Ok(db)
    }

    fn check_app_catalog(ctx: &mut Context, src: &Path, version: Option<u32>, required: bool) -> Result<(), Failure> {
        if let Some(db) = Self::recover(ctx, src, !required)? {
            if let Some(version) = version {
                let actual: i64 = db.conn.pragma_query_value(None, "user_version", |r| r.get(0))
                    .map_err(|e| ctx.error(src.display(), e))?;
                if actual != i64::from(version) {
                    return Err(ctx.unsupported(src.display(), "recorded RDB copy version does not match"));
                }
            }
            let result: String = db
                .conn
                .query_row("PRAGMA main.integrity_check('sqlite_schema')", [], |r| {
                    r.get(0)
                })
                .map_err(|_| {
                    ctx.error(src.display(), "cannot recover application SQLite catalog")
                })?;
            if result != "ok" {
                return Err(ctx.error(src.display(), "invalid application SQLite catalog"));
            }
        } else if required {
            return Err(ctx.error(src.display(), "required RDB copy is missing"));
        }
        Ok(())
    }

    fn recover(ctx: &mut Context, src: &Path, allow_empty: bool) -> Result<Option<Self>, Failure> {
        ctx.own(src)?;
        let exists = ctx.exists(src)?;
        let staged = ctx.copy_path();
        let mut has_recovery_data = false;
        for ext in ["-journal", "-wal", "-shm"] {
            let p = suffix(src, ext);
            ctx.own(&p)?;
            if ctx.exists(&p)? {
                if !exists {
                    return Err(
                        ctx.error(p.display(), "SQLite sidecar exists without main database")
                    );
                }
                let meta = fs::metadata(&p).map_err(|e| ctx.error(p.display(), e))?;
                if !meta.is_file() {
                    return Err(ctx.error(p.display(), "invalid SQLite sidecar"));
                }
                if ext != "-shm" {
                    has_recovery_data |= meta.len() > 0;
                    copy_tree(&p, &suffix(&staged, ext)).map_err(|e| ctx.error(p.display(), e))?;
                }
            }
        }
        if !exists {
            if !src.starts_with(ctx.root) {
                return Err(ctx.error(
                    src.display(),
                    "configured external database unavailable; mount its volume before updating",
                ));
            }
            return Ok(None);
        }
        let meta = fs::metadata(src).map_err(|e| ctx.error(src.display(), e))?;
        if allow_empty && meta.is_file() && meta.len() == 0 && !has_recovery_data {
            return Ok(None);
        }
        if !meta.is_file() || meta.len() < 100 {
            return Err(
                ctx.unsupported(src.display(), "existing file has no complete SQLite header")
            );
        }
        copy_tree(src, &staged).map_err(|e| ctx.error(src.display(), e))?;
        let conn = Connection::open_with_flags(&staged, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|e| ctx.error(src.display(), e))?;
        conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON")
            .map_err(|e| ctx.error(src.display(), e))?;
        Ok(Some(Self {
            src: src.to_owned(),
            staged,
            conn,
        }))
    }

    fn stage(self, ctx: &mut Context) -> Result<(), Failure> {
        self.conn.close().map_err(|(_, e)| ctx.error(self.src.display(), e))?;
        for ext in ["-journal", "-wal", "-shm"] {
            let target = suffix(&self.src, ext);
            if ctx.exists(&target)? {
                ctx.changes.push(Change { target, staged: None, permissions_from: None });
            }
        }
        ctx.changes.push(Change { target: self.src, staged: Some(self.staged), permissions_from: None });
        Ok(())
    }

    fn verify(&self, ctx: &Context) -> Result<(), Failure> {
        let result: String = self
            .conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(|e| ctx.error(self.src.display(), e))?;
        if result != "ok" {
            return Err(ctx.error(self.src.display(), result));
        }
        let violation = self
            .conn
            .query_row("PRAGMA foreign_key_check", [], |r| r.get::<_, String>(0))
            .optional()
            .map_err(|e| ctx.error(self.src.display(), e))?;
        if let Some(table) = violation {
            return Err(ctx.error(self.src.display(), format!("broken foreign key in {table}")));
        }
        Ok(())
    }
}

type Layout = BTreeMap<(String, String), String>;
fn layout(conn: &Connection) -> rusqlite::Result<Layout> {
    let mut stmt = conn.prepare(
        "SELECT type,name,sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*'",
    )?;
    let mut layout = Layout::new();
    for row in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (kind, name, sql) = row?;
        // SQLite retains token spelling and whitespace in sqlite_schema. The
        // service drivers differ in indentation and whether SQL comments survive.
        layout.insert((kind, name), canonical_sql(&sql));
    }
    Ok(layout)
}

fn canonical_sql(sql: &str) -> String {
    let mut out = String::new();
    let mut chars = sql.chars().peekable();
    let mut quote = None;
    let mut space = false;
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            out.push(c);
            if c == q {
                quote = None;
            }
        } else if c == '-' && chars.peek() == Some(&'-') {
            for next in chars.by_ref() {
                if next == '\n' {
                    break;
                }
            }
            space = true;
        } else if c.is_whitespace() {
            space = true;
        } else {
            if space
                && (c.is_alphanumeric() || c == '_')
                && out.ends_with(|last: char| last.is_alphanumeric() || last == '_')
            {
                out.push(' ');
            }
            space = false;
            if matches!(c, '\'' | '"' | '`') {
                quote = Some(c);
            }
            out.push(c);
        }
    }
    out
}

fn reference(ctx: &Context, ddl: &[&str]) -> Result<Layout, Failure> {
    let conn = Connection::open_in_memory().map_err(|e| ctx.error("compiled schema", e))?;
    for sql in ddl {
        conn.execute_batch(sql)
            .map_err(|e| ctx.error("compiled schema", e))?;
    }
    layout(&conn).map_err(|e| ctx.error("compiled schema", e))
}
fn check_layout(ctx: &Context, db: &Database, expected: &Layout) -> Result<(), Failure> {
    let actual = layout(&db.conn).map_err(|e| ctx.error(db.src.display(), e))?;
    if let Some((kind, name)) = expected
        .keys()
        .chain(actual.keys())
        .find(|k| expected.get(*k) != actual.get(*k))
    {
        return Err(ctx.unsupported(
            db.src.display(),
            format!("unrecognized layout: {kind} {name} differs from the target schema"),
        ));
    }
    Ok(())
}
fn verify_schema(
    ctx: &Context,
    db: &Database,
    target: i64,
    query: Option<&str>,
    expected: &Layout,
) -> Result<(), Failure> {
    let actual: i64 = if let Some(sql) = query {
        let marker = db
            .conn
            .query_row(sql, [], |r| r.get::<_, rusqlite::types::Value>(0))
            .map_err(|e| {
                ctx.unsupported(
                    db.src.display(),
                    format!("cannot read required schema marker, target {target}: {e}"),
                )
            })?;
        match marker {
            rusqlite::types::Value::Integer(n) => n,
            rusqlite::types::Value::Text(s) if s == target.to_string() => target,
            rusqlite::types::Value::Text(s) => {
                return Err(ctx.unsupported(
                    db.src.display(),
                    format!("actual schema {s:?}, target {target}"),
                ));
            }
            _ => {
                return Err(ctx.unsupported(
                    db.src.display(),
                    format!("invalid schema marker type, target {target}"),
                ))
            }
        }
    } else {
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| ctx.error(db.src.display(), e))?
    };
    if actual != target {
        return Err(ctx.unsupported(
            db.src.display(),
            format!("actual schema {actual}, target {target}"),
        ));
    }
    check_layout(ctx, db, expected)
}

fn stores(
    ctx: &mut Context,
    paths: Vec<PathBuf>,
    target: u64,
    query: Option<&str>,
    ddl: &[&str],
) -> Result<(), Failure> {
    let mut expected = None;
    for path in paths {
        if let Some(db) = Database::copy(ctx, &path)? {
            let schema = match expected.as_ref() {
                Some(s) => s,
                None => expected.insert(reference(ctx, ddl)?),
            };
            verify_schema(ctx, &db, target as i64, query, schema)?;
        }
    }
    Ok(())
}
fn rdb(
    ctx: &mut Context,
    service: &str,
    id: &str,
    target: u64,
    query: Option<&str>,
    ddl: &[&str],
) -> Result<(), Failure> {
    let paths = ctx
        .rdb
        .remove(&key(service, id))
        .ok_or_else(|| ctx.error(id, "unresolved registered instance"))?;
    stores(ctx, paths, target, query, ddl)
}

pub(super) fn tasks(ctx: &mut Context) -> Result<(), Failure> {
    rdb(
        ctx,
        TASK_MANAGER_SERVICE_NAME,
        TASK_MANAGER_RDB_INSTANCE_ID,
        TASK_MANAGER_RDB_SCHEMA_VERSION,
        Some(TASK_MANAGER_READ_PHYSICAL_SCHEMA),
        &[TASK_MANAGER_RDB_SCHEMA_SQLITE],
    )
}
pub(super) fn messages(ctx: &mut Context) -> Result<(), Failure> {
    let paths = ctx
        .rdb
        .remove(&key(MSG_CENTER_SERVICE_NAME, MSG_CENTER_RDB_INSTANCE_ID))
        .ok_or_else(|| ctx.error(MSG_CENTER_RDB_INSTANCE_ID, "unresolved registered instance"))?;
    for path in paths {
        let Some(db) = Database::copy(ctx, &path)? else {
            continue;
        };
        let expected = reference(
            ctx,
            &[
                MSG_CENTER_RDB_SCHEMA_SQLITE,
                source_sql!("frame/msg_center/src/groups.sql"),
                source_sql!("frame/msg_center/src/notify.sql"),
            ],
        )?;
        let version: i64 = db
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| ctx.error(db.src.display(), e))?;
        if version == MSG_CENTER_STORAGE_V13 {
            check_layout(ctx, &db, &expected)?;
            db.conn
                .pragma_update(None, "user_version", MSG_CENTER_STORAGE_V13 + 1)
                .map_err(|e| ctx.error(db.src.display(), e))?;
        }
        verify_schema(
            ctx,
            &db,
            MSG_CENTER_RDB_SCHEMA_VERSION as i64,
            None,
            &expected,
        )?;
        if version == MSG_CENTER_STORAGE_V13 {
            db.stage(ctx)?;
        }
    }
    Ok(())
}
pub(super) fn dispatcher(ctx: &mut Context) -> Result<(), Failure> {
    rdb(
        ctx,
        TASK_MANAGER_SERVICE_NAME,
        TASK_DISPATCHER_RDB_INSTANCE_ID,
        TASK_DISPATCHER_RDB_SCHEMA_VERSION,
        None,
        &[TASK_DISPATCHER_RDB_SCHEMA_SQLITE],
    )
}
pub(super) fn repo(ctx: &mut Context) -> Result<(), Failure> {
    rdb(
        ctx,
        REPO_SERVICE_SERVICE_NAME,
        REPO_SERVICE_RDB_INSTANCE_ID,
        REPO_SERVICE_RDB_SCHEMA_VERSION,
        None,
        &[REPO_SERVICE_RDB_SCHEMA_SQLITE],
    )
}
/// `check(key, value)` for every row of `sql`, which selects two text columns.
fn json_rows(
    ctx: &Context,
    db: &Database,
    sql: &str,
    mut check: impl FnMut(&str, &str) -> Result<(), String>,
) -> Result<(), Failure> {
    let failed = |e: rusqlite::Error| ctx.error(db.src.display(), e);
    let mut stmt = db.conn.prepare(sql).map_err(failed)?;
    let mut rows = stmt.query([]).map_err(failed)?;
    while let Some(row) = rows.next().map_err(failed)? {
        let (key, value) = match (row.get_ref(0), row.get_ref(1)) {
            (Ok(k), Ok(v)) => (k.as_str().ok(), v.as_str().ok()),
            (Err(e), _) | (_, Err(e)) => return Err(failed(e)),
        };
        let (Some(key), Some(value)) = (key, value) else {
            return Err(ctx.unsupported(db.src.display(), format!("{sql}: a value is not text")));
        };
        check(key, value).map_err(|e| ctx.unsupported(db.src.display(), e))?;
    }
    Ok(())
}

pub(super) fn aicc(ctx: &mut Context) -> Result<(), Failure> {
    // In-flight execution records are resumed; finished ones are only shown.
    const JSON: [(&str, &str, &str, &str); 5] = [
        (
            "aicc_execution_record",
            "task_id",
            "record_json",
            " WHERE state IN ('submitted','queued','running')",
        ),
        ("aicc_policy_definition", "policy_id", "body_json", ""),
        ("aicc_routing_layer", "subject", "content_json", ""),
        ("aicc_routing_group", "group_id", "content_json", ""),
        ("aicc_price_entry", "entry_key", "pricing_json", ""),
    ];
    let paths = ctx
        .rdb
        .remove(&key("aicc", AICC_USAGE_LOG_RDB_INSTANCE_ID))
        .ok_or_else(|| ctx.error(AICC_USAGE_LOG_RDB_INSTANCE_ID, "unresolved registered instance"))?;
    for path in paths {
        let Some(db) = Database::copy(ctx, &path)? else {
            continue;
        };
        let expected = reference(
            ctx,
            &[
                source_sql!("frame/aicc/src/storage/schema.sql"),
                source_sql!("frame/aicc/src/storage/policy.sql"),
                source_sql!("frame/aicc/src/storage/voice.sql"),
            ],
        )?;
        let converted = aicc_from_v11(ctx, &db, &expected)?;
        verify_schema(
            ctx,
            &db,
            ::aicc::STORAGE_SCHEMA_VERSION,
            Some("SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'"),
            &expected,
        )?;
        for (table, id, column, filter) in JSON {
            json_rows(
                ctx,
                &db,
                &format!("SELECT {id}, {column} FROM {table}{filter}"),
                |id, raw| {
                    ::aicc::validate_persisted_json(table, column, raw).map_err(|e| format!("{id}: {e}"))
                },
            )?;
        }
        if converted {
            db.stage(ctx)?;
        }
    }
    Ok(())
}

fn aicc_from_v11(ctx: &Context, db: &Database, expected: &Layout) -> Result<bool, Failure> {
    let version: Option<i64> = db
        .conn
        .query_row("SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'", [], |r| r.get(0))
        .ok();
    if version != Some(AICC_STORAGE_V11) {
        return Ok(false);
    }
    check_layout(ctx, db, expected)?;
    let failed = |e: rusqlite::Error| ctx.error(db.src.display(), e);
    let mut origins = BTreeMap::new();
    json_rows(
        ctx,
        db,
        "SELECT provider_instance_name, snapshot_json FROM aicc_provider_inventory_lkgs",
        |instance, raw| {
            let snapshot: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
            for model in snapshot["models"].as_array().into_iter().flatten() {
                if let (Some(id), Some(origin)) =
                    (model["provider_model_id"].as_str(), model["origin_model_id"].as_str())
                {
                    origins.insert((instance.to_owned(), id.to_owned()), origin.to_owned());
                }
            }
            Ok(())
        },
    )?;
    let mut records = Vec::new();
    json_rows(ctx, db, "SELECT task_id, record_json FROM aicc_execution_record", |task, raw| {
        let Ok(mut record) = serde_json::from_str::<serde_json::Value>(raw) else {
            return Ok(());
        };
        let Some(binding) = record.get_mut("binding").and_then(serde_json::Value::as_object_mut) else {
            return Ok(());
        };
        let (Some(instance), Some(model)) = (
            binding.get("provider_instance_name").and_then(serde_json::Value::as_str),
            binding.get("provider_model_id").and_then(serde_json::Value::as_str),
        ) else {
            return Ok(());
        };
        let origin = origins
            .get(&(instance.to_owned(), model.to_owned()))
            .cloned()
            .unwrap_or_else(|| model.to_owned());
        binding.insert("origin_model".into(), origin.into());
        records.push((task.to_owned(), record.to_string()));
        Ok(())
    })?;
    let transaction = db.conn.unchecked_transaction().map_err(failed)?;
    for (task, raw) in records {
        transaction
            .execute("UPDATE aicc_execution_record SET record_json=?1 WHERE task_id=?2", [raw, task])
            .map_err(failed)?;
    }
    transaction
        .execute(
            "UPDATE aicc_schema_meta SET schema_version=?1 WHERE schema_key='aicc'",
            [AICC_STORAGE_V11 + 1],
        )
        .map_err(failed)?;
    transaction.commit().map_err(failed)?;
    Ok(true)
}
pub(super) fn home(ctx: &mut Context) -> Result<(), Failure> {
    rdb(
        ctx,
        HOMESTATION_SERVICE_NAME,
        HOMESTATION_RDB_INSTANCE_ID,
        HOMESTATION_RDB_SCHEMA_VERSION,
        Some("SELECT value FROM meta WHERE key='schema_version'"),
        &[HOMESTATION_RDB_SCHEMA_SQLITE],
    )
}
pub(super) fn bucket(ctx: &mut Context) -> Result<(), Failure> {
    let paths = ctx
        .rdb
        .remove(&key(NFS_SERVER_SERVICE_NAME, BUCKET_INDEX_RDB_INSTANCE_ID))
        .ok_or_else(|| ctx.error(BUCKET_INDEX_RDB_INSTANCE_ID, "unresolved bucket index"))?;
    for path in paths {
        if let Some(db) = Database::copy(ctx, &path)? {
            let expected = reference(ctx, &[bucket_store::db::SCHEMA])?;
            let converted = bucket_from_v0(ctx, &db, &expected)?;
            verify_schema(ctx, &db, bucket_store::INDEX_SCHEMA_VERSION, None, &expected)?;
            ctx.editor
                .discover(&db.conn)
                .map_err(|e| ctx.error(path.display(), e))?;
            if converted {
                db.stage(ctx)?;
            }
        }
    }
    Ok(())
}

/// ver0 recorded no bucket instances and no key states; the current bindings are what is left to know.
fn bucket_from_v0(ctx: &Context, db: &Database, expected: &Layout) -> Result<bool, Failure> {
    let failed = |e: rusqlite::Error| ctx.error(db.src.display(), e);
    let version: i64 = db.conn.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(failed)?;
    if version != 0 {
        return Ok(false);
    }
    let mut ver0 = expected.clone();
    ver0.retain(|(_, name), _| !name.starts_with("bucket_instances") && !name.starts_with("bucket_key_states"));
    check_layout(ctx, db, &ver0)?;
    let tx = db.conn.unchecked_transaction().map_err(failed)?;
    tx.execute_batch(bucket_store::db::SCHEMA).map_err(failed)?;
    bucket_store::restart_instances(&tx, bucket_store::now_ms()).map_err(|e| ctx.error(db.src.display(), e))?;
    tx.pragma_update(None, "user_version", bucket_store::INDEX_SCHEMA_VERSION).map_err(failed)?;
    tx.commit().map_err(failed)?;
    Ok(true)
}
pub(super) fn families(ctx: &mut Context) -> Result<(), Failure> {
    stores(
        ctx,
        vec![ctx.root.join("data/var/verify-hub/sessions.db")],
        1,
        None,
        &[source_sql!("kernel/verify_hub/src/families.sql")],
    )
}
pub(super) fn workflow(ctx: &mut Context) -> Result<(), Failure> {
    stores(
        ctx,
        vec![ctx.root.join("data/srv/workflow/workflow.db")],
        1,
        None,
        &[source_sql!("kernel/workflow/src/workflow.sql")],
    )
}
pub(super) fn filedb(ctx: &mut Context) -> Result<(), Failure> {
    use nfs_filedb::*;
    let path = ctx.root.join("data/.fsdb/filedb.sqlite");
    let Some(db) = Database::copy(ctx, &path)? else {
        return Ok(());
    };
    let expected = reference(
        ctx,
        &[
            source_sql!("frame/nfs_server/src/filedb.sql"),
            source_sql!("frame/nfs_server/src/share/share.sql"),
            source_sql!("frame/nfs_server/src/ndm/ndm.sql"),
            source_sql!("frame/nfs_server/src/preview/preview.sql"),
            source_sql!("frame/nfs_server/src/archive/password.sql"),
        ],
    )?;
    let converted = filedb_from_v1(ctx, &db, &expected)?;
    verify_schema(ctx, &db, FILEDB_SCHEMA, None, &expected)?;
    // nfs-server reads these keys of `kv` and no other.
    json_rows(ctx, &db, "SELECT k, v FROM kv", |k, v| {
        match k {
            NFS_KV_MOUNTS => NfsMountTable::parse(v).map(drop),
            NFS_KV_SHARE_TOKEN_SECRET | NFS_KV_HANDLE_KEY => parse_nfs_kv_key(k, v).map(drop),
            NFS_KV_ACL_DEFAULTS_SEEDED => check_nfs_kv_acl_defaults_seeded(v),
            _ => Ok(()),
        }
        .map_err(|e| format!("kv {k}: {e}"))
    })?;
    if converted {
        db.stage(ctx)?;
    }
    Ok(())
}

const FILEDB_SCHEMA: i64 = 2;

/// ver0 (1) had no folders granted to Apps, and shared nothing but paths. A folder credential of
/// that time names neither its issuer nor its App: it stays, and opens nothing.
fn filedb_from_v1(ctx: &Context, db: &Database, expected: &Layout) -> Result<bool, Failure> {
    let failed = |e: rusqlite::Error| ctx.error(db.src.display(), e);
    let version: i64 = db.conn.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(failed)?;
    if version != 1 {
        return Ok(false);
    }
    const GRANTS: &str = "CREATE TABLE grants(
        cap_id TEXT PRIMARY KEY, token_hash TEXT NOT NULL, subtree TEXT NOT NULL, ops_json TEXT NOT NULL,
        audience TEXT, expires_at INTEGER, max_uses INTEGER, revoked INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL)";
    let mut ver0 = expected.clone();
    ver0.remove(&("index".into(), "idx_share_ops_share".into()));
    ver0.insert(("table".into(), "grants".into()), canonical_sql(GRANTS));
    check_layout(ctx, db, &ver0)?;
    json_rows(ctx, db, "SELECT operation_id, input_json FROM share_operations", |id, v| {
        match serde_json::from_str::<serde_json::Value>(v) {
            Ok(v) if v["source"].is_object() && v.get("input_version").is_none() => Ok(()),
            _ => Err(format!("share_operations {id}: unrecognized input_json")),
        }
    })?;
    let tx = db.conn.unchecked_transaction().map_err(failed)?;
    tx.execute_batch(
        "ALTER TABLE grants ADD COLUMN issuer TEXT;
         ALTER TABLE grants ADD COLUMN app_instance TEXT;
         CREATE INDEX idx_share_ops_share ON share_operations(share_id);
         UPDATE share_operations SET input_json=json_set(input_json, '$.input_version', 2, '$.source_kind', 'path');",
    )
    .map_err(failed)?;
    tx.pragma_update(None, "user_version", FILEDB_SCHEMA).map_err(failed)?;
    tx.commit().map_err(failed)?;
    Ok(true)
}
pub(super) fn copy_jobs(ctx: &mut Context) -> Result<(), Failure> {
    stores(
        ctx,
        vec![ctx.root.join("data/.fsdb/copy.sqlite")],
        1,
        None,
        &[source_sql!("frame/nfs_server/src/copy.sql")],
    )
}

pub(super) fn index(ctx: &mut Context) -> Result<(), Failure> {
    let path = ctx.root.join("bin/pkgs/meta_index.db");
    let Some(db) = Database::copy(ctx, &path)? else {
        return Ok(());
    };
    package_lib::MetaIndexDb::open_existing_readonly(&db.staged)
        .map_err(|e| ctx.unsupported(path.display(), e))?;
    let refpath = ctx.copy_path();
    package_lib::MetaIndexDb::create_or_open(&refpath)
        .map_err(|e| ctx.error("PIKG target schema", e))?;
    let expected =
        layout(&Connection::open(refpath).map_err(|e| ctx.error("PIKG target schema", e))?)
            .map_err(|e| ctx.error("PIKG target schema", e))?;
    verify_schema(ctx, &db, 0, None, &expected)
}

#[derive(Deserialize)]
struct NamedConfig {
    #[serde(default = "one")]
    epoch: u64,
    stores: Vec<Store>,
}
#[derive(Deserialize)]
struct Store {
    #[serde(default)]
    store_id: Option<String>,
    #[serde(default)]
    device_did: String,
    #[serde(default = "weight")]
    weight: u32,
    #[serde(default = "enabled")]
    enabled: bool,
    #[serde(default)]
    readonly: bool,
    path: PathBuf,
}
fn one() -> u64 {
    1
}
fn weight() -> u32 {
    1
}
fn enabled() -> bool {
    true
}
#[derive(Deserialize)]
struct FsDaemonConfig {
    fs_meta_db_path: Option<PathBuf>,
}

// Called both before prepare and when checking a recovered transaction.
// Never enumerate an external directory or infer authorization from a suffix.
fn read_config<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
    crate::transaction::validate_path(path)?;
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(Some(serde_json::from_reader(file)?))
}

// Match native filesystem identities even when a persisted Windows config
// uses an ordinary drive path and the installer passes a canonical verbatim root.
// Validate before canonicalizing so a symlink, junction or ".." never grants access.
fn storage_db_path(root: &Path, path: &Path) -> anyhow::Result<PathBuf> {
    crate::transaction::validate_path(path)?;
    #[cfg(windows)]
    {
        use std::path::Prefix;
        anyhow::ensure!(
            matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))),
            "expected a local drive path: {}",
            path.display()
        );
        let canonical = crate::absolute_root(path)?;
        let canonical_root = crate::absolute_root(root)?;
        return Ok(match canonical.strip_prefix(&canonical_root) {
            Ok(relative) => root.join(relative),
            Err(_) => canonical,
        });
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        Ok(path.to_owned())
    }
}

fn fs_meta_path(root: &Path) -> anyhow::Result<PathBuf> {
    let file = root.join("etc/fs_daemon.json");
    let cfg: Option<FsDaemonConfig> = read_config(&file)?;
    let path = cfg
        .and_then(|c| c.fs_meta_db_path)
        .unwrap_or_else(|| root.join("var/fs_meta/fs_meta.db"));
    storage_db_path(root, &path)
}

fn named_db_path(root: &Path, store: &Store) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(!store.path.as_os_str().is_empty(), "empty Named Store path");
    anyhow::ensure!(
        !store
            .path
            .components()
            .any(|c| matches!(c, Component::ParentDir)),
        "unexpected '..' in Named Store path"
    );
    anyhow::ensure!(
        store.path.is_absolute()
            || store
                .path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
        "expected a relative store directory or an absolute local path"
    );
    let path = root
        .join("storage")
        .join(&store.path)
        .join("named_store.db");
    storage_db_path(root, &path)
}

pub fn configured_external_db(root: &Path, path: &Path) -> anyhow::Result<bool> {
    let path = storage_db_path(root, path)?;
    let allowed = |main: &Path| {
        !main.starts_with(root)
            && (main == path
                || ["-wal", "-shm", "-journal"]
                    .iter()
                    .any(|ext| suffix(main, ext) == path))
    };
    if allowed(&fs_meta_path(root)?) {
        return Ok(true);
    }
    let config: Option<NamedConfig> = read_config(&root.join("storage/named_store.json"))?;
    if let Some(cfg) = config {
        for store in &cfg.stores {
            if allowed(&named_db_path(root, store)?) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(super) fn named(ctx: &mut Context) -> Result<(), Failure> {
    let dir = ctx.root.join("storage");
    let file = dir.join("named_store.json");
    let Some(config) =
        read_config::<NamedConfig>(&file).map_err(|e| ctx.error(file.display(), e))?
    else {
        return Ok(());
    };
    if config.stores.is_empty() {
        return Err(ctx.unsupported(file.display(), "store list is empty"));
    }
    let mut expected = None;
    ctx.editor.epoch = config.epoch.max(1);
    for (index, mut store) in config.stores.into_iter().enumerate() {
        store.path = ctx.persisted(&store.path.to_string_lossy());
        let path = named_db_path(ctx.root, &store).map_err(|e| ctx.error(file.display(), e))?;
        let base = path.parent().unwrap().to_owned();
        let id = store.store_id.filter(|s| !s.is_empty()).unwrap_or_else(|| {
            store
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::to_string)
                .unwrap_or_else(|| format!("store-{}", index + 1))
        });
        let target = named_store::StoreTarget {
            store_id: id,
            device_did: store.device_did,
            capacity: None,
            used: None,
            readonly: store.readonly,
            enabled: store.enabled,
            weight: store.weight,
        };
        if ctx
            .editor
            .targets
            .iter()
            .any(|t| t.store_id == target.store_id)
        {
            return Err(ctx.unsupported(file.display(), "duplicate named store ID"));
        }
        ctx.editor.targets.push(target.clone());
        if let Some(db) = Database::copy(ctx, &path)? {
            if expected.is_none() {
                let template = ctx.copy_path();
                drop(
                    named_store::NamedLocalStoreDB::new(template.to_string_lossy().into_owned())
                        .map_err(|e| ctx.error("Named Store target schema", e))?,
                );
                let conn = Connection::open(template)
                    .map_err(|e| ctx.error("Named Store target schema", e))?;
                expected =
                    Some(layout(&conn).map_err(|e| ctx.error("Named Store target schema", e))?);
            }
            verify_schema(ctx, &db, 0, None, expected.as_ref().unwrap())?;
            if !ctx.editor.records.is_empty() {
                // Reading a NamedObject can update LRU state. Give the content
                // reader a disposable metadata DB distinct from the apply plan.
                let private = ctx.copy_path();
                db.conn
                    .backup(rusqlite::DatabaseName::Main, &private, None)
                    .map_err(|e| ctx.error(path.display(), e))?;
                ctx.editor.stores.push((target.store_id, base, private));
            }
        }
    }
    Ok(())
}

fn check_workspace_layout<'a>(
    ctx: &Context,
    db: &Database,
    base: &[&'a str],
    extensions: &[(&str, &'a str)],
) -> Result<(), Failure> {
    let mut ddl = base.to_vec();
    for &(name, extension) in extensions {
        let present: bool = db
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1)",
                [name],
                |row| row.get(0),
            )
            .map_err(|e| ctx.error(db.src.display(), e))?;
        if present {
            ddl.push(extension);
        }
    }
    check_layout(ctx, db, &reference(ctx, &ddl)?)
}

pub(super) fn workspaces(ctx: &mut Context) -> Result<(), Failure> {
    let data = ctx.root.join("data/aiworkspace");
    stores(
        ctx,
        vec![data.join("sessions.sqlite")],
        1,
        None,
        &[source_sql!(
            "frame/aiworkspace/store/src/session/sessions.sql"
        )],
    )?;
    stores(
        ctx,
        vec![data.join("users.sqlite")],
        1,
        None,
        &[source_sql!("frame/aiworkspace/store/src/users.sql")],
    )?;
    stores(
        ctx,
        vec![data.join("library.sqlite")],
        u64::from(aiworkspace_store::library::SCHEMA_VERSION),
        None,
        &[aiworkspace_store::library::DDL],
    )?;
    for dir in ctx.entries(&data.join("workspaces"))? {
        let id = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if id.starts_with(".tmp-") {
            return Err(ctx.error(
                dir.display(),
                "incomplete workspace operation requires recovery",
            ));
        }
        if !id.starts_with("ws_") {
            continue;
        }
        let id = id.to_owned();
        workspace_folder(ctx, &dir, Some(&id))?;
    }
    Ok(())
}

/// One Workspace folder (`doc.sqlite` and `local.sqlite`), in use or in the trash: an older document becomes the
/// current format; `id` is the Workspace the folder must hold, when its name says which.
fn workspace_folder(ctx: &mut Context, dir: &Path, id: Option<&str>) -> Result<(), Failure> {
    use aiworkspace_store::schema::{COMMAND_DDL, DOC_DDL, LOCAL_DDL, LOCAL_SCHEMA_VERSION, MACRO_DDL};
    let doc = Database::copy(ctx, &dir.join("doc.sqlite"))?
        .ok_or_else(|| ctx.unsupported(dir.display(), "workspace document missing"))?;
    let local = Database::copy(ctx, &dir.join("local.sqlite"))?
        .ok_or_else(|| ctx.unsupported(dir.display(), "workspace local DB missing"))?;
    let formulas = doc.conn.execute(
        // 1.1 to 1.4 only add (viewport placements; record references, people, option looks, trees, base dates;
        // a table's view part and display defaults), and 1.4 takes cell formulas away: an older document is 1.4
        // once its formula cells are empty
        "UPDATE workspace_meta SET value='1.4' WHERE key='format_version' AND value IN ('1.0', '1.1', '1.2')",
        [],
    ).map_err(|e| ctx.unsupported(dir.display(), e))? == 1;
    // 1.5 only adds pictures in rich texts
    let upgraded = doc.conn.execute(
        "UPDATE workspace_meta SET value='1.5' WHERE key='format_version' AND value='1.4'",
        [],
    ).map_err(|e| ctx.unsupported(dir.display(), e))? == 1;
    if formulas {
        aiworkspace_store::workspace::empty_formula_cells(&doc.conn).map_err(|e| ctx.unsupported(dir.display(), e))?;
    }
    // storage 8 only writes rich text changes shorter; what 7 wrote is read as it is
    let restamped = doc.conn.execute(
        "UPDATE workspace_meta SET value='8' WHERE key='storage_schema_version' AND value='7'",
        [],
    ).map_err(|e| ctx.unsupported(dir.display(), e))? == 1;
    let local_version: u32 = local.conn.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(|e| ctx.unsupported(dir.display(), e))?;
    let extended = matches!(local_version, 1 | 2);
    if local_version == 1 {
        check_layout(ctx, &local, &reference(ctx, &[LOCAL_DDL])?)?;
        local.conn.execute_batch(MACRO_DDL).map_err(|e| ctx.unsupported(dir.display(), e))?;
    } else if local_version == 2 {
        check_layout(ctx, &local, &reference(ctx, &[LOCAL_DDL, MACRO_DDL])?)?;
        local.conn.execute_batch(r#"
            UPDATE macro_releases SET state='stopped', ended_by='node_updater', ended_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE state IN ('ready','open','trial');
            UPDATE macro_schedules SET state='off', reason='{"code":"LEGACY_RELEASE"}' WHERE state='on';
            UPDATE runs SET state='interrupted',
                result_json=json_set(coalesce(result_json,'{}'), '$.error', json('{"code":"RUN_REVOKED","sub_code":"LEGACY_RELEASE","detail":"Upgrade the macro and grant commands before running it again"}'), '$.exec.claim_hash', null, '$.exec.tokens', json('{}'), '$.cancel', null)
                WHERE json_extract(params_json,'$.release_id') IS NOT NULL AND state IN ('running','queued','snapshotting','validating','interrupted','applying');
            UPDATE run_steps SET state='unknown' WHERE state='started';
        "#).map_err(|e| ctx.unsupported(dir.display(), e))?;
    }
    if extended {
        local.conn.execute_batch(COMMAND_DDL).and_then(|_| local.conn.pragma_update(None, "user_version", LOCAL_SCHEMA_VERSION)).map_err(|e| ctx.unsupported(dir.display(), e))?;
    }
    aiworkspace_store::workspace::validate_workspace_storage(&doc.conn, &local.conn)
        .map_err(|e| ctx.unsupported(dir.display(), e))?;
    let stored_id = doc
        .conn
        .query_row(
            "SELECT value FROM workspace_meta WHERE key='workspace_id'",
            [],
            |r| r.get::<_, String>(0),
        )
        .map_err(|e| ctx.unsupported(dir.display(), e))?;
    if id.is_some_and(|id| stored_id != id) {
        return Err(ctx.unsupported(dir.display(), "workspace identity mismatch"));
    }
    check_workspace_layout(
        ctx,
        &doc,
        &[DOC_DDL],
        &[("session_events", aiworkspace_store::session::EVENTS_DDL)],
    )?;
    check_layout(ctx, &local, &reference(ctx, &[LOCAL_DDL, MACRO_DDL, COMMAND_DDL])?)?;
    if upgraded || restamped {
        doc.stage(ctx)?;
    }
    if extended {
        local.stage(ctx)?;
    }
    Ok(())
}

/// `data/aiworkspace/trash`: a deleted Workspace (`<id>-<ms>`) and the copy a restore replaced (`restore_<random>`)
/// stay there 30 days, then aiworkspace opens each to release its objects; it opens only the current format.
pub(super) fn trash(ctx: &mut Context) -> Result<(), Failure> {
    for dir in ctx.entries(&ctx.root.join("data/aiworkspace/trash"))? {
        let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("").to_owned();
        let id = match aiworkspace_store::trash_entry(&name) {
            Some(aiworkspace_store::TrashEntry::Deleted { workspace_id, .. }) => Some(workspace_id),
            Some(aiworkspace_store::TrashEntry::Replaced) => None,
            // Never expires, so never opened: aiworkspace leaves it where it is.
            None => continue,
        };
        workspace_folder(ctx, &dir, id)?;
    }
    Ok(())
}

/// fs-daemon is optional. Its deployed config, when present, selects the metadata
/// file, including an explicitly configured file on another local volume.
pub(super) fn fsmeta(ctx: &mut Context) -> Result<(), Failure> {
    let path = fs_meta_path(ctx.root).map_err(|e| ctx.error("etc/fs_daemon.json", e))?;
    let Some(db) = Database::copy(ctx, &path)? else {
        return Ok(());
    };
    let reference = ctx.copy_path();
    // The owner starts temporary cleanup tasks even when creating an empty
    // reference store. Drop its entire runtime before verifying the template.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| ctx.error("fs_meta target schema", e))?;
    runtime.block_on(async {
        drop(
            fs_meta::fs_meta_service::FSMetaService::new(reference.to_string_lossy().into_owned())
                .map_err(|e| ctx.error("fs_meta target schema", e))?,
        );
        Ok::<_, Failure>(())
    })?;
    drop(runtime);
    let conn = Connection::open(reference).map_err(|e| ctx.error("fs_meta target schema", e))?;
    let expected = layout(&conn).map_err(|e| ctx.error("fs_meta target schema", e))?;
    verify_schema(ctx, &db, 0, None, &expected)
}
