//! Import conversions for data restored into another root or onto another host
//! system (TODO §3.8). Each is registered next to its reader in readers.toml
//! (`convert`) and runs after the copy and before the migration.
use super::scope;
use super::Manifest;
use anyhow::{Context, Result};
use serde_json::Value;
use std::fs;
use std::path::Path;

pub struct Convert<'a> {
    pub root: &'a Path,
    pub manifest: &'a Manifest,
    pub warnings: &'a mut Vec<String>,
}

impl Convert<'_> {
    pub fn run(&mut self, id: &'static str, f: fn(&mut Convert<'_>) -> Result<()>) -> Result<()> {
        f(self).with_context(|| format!("{id} import conversion"))
    }

    /// The node moved to another root or host system: anything bound to the old
    /// host (uids, absolute directories) is rebuilt instead of reused.
    pub fn moved(&self) -> bool {
        self.manifest.source.root != scope::native(self.root)
            || super::platform_os(&self.manifest.source.platform) != std::env::consts::OS
    }

    fn relocate_value(&self, value: &mut Value) -> bool {
        match value.as_str().and_then(|s| scope::relocate(s, &self.manifest.source.root, self.root)) {
            Some(p) => {
                let new = scope::native(&p);
                let changed = value.as_str() != Some(new.as_str());
                *value = new.into();
                changed
            }
            None => false,
        }
    }
}

fn dirs(path: &Path) -> Vec<std::path::PathBuf> {
    let mut out: Vec<_> = fs::read_dir(path)
        .map(|d| {
            d.flatten()
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    super::write_atomic(path, &serde_json::to_vec(value)?)
}

/// OpenDAN data with absolute paths: session registry, workspaces, Goal skills.
pub fn agents(ctx: &mut Convert<'_>) -> Result<()> {
    sessions(ctx)?;
    agent_paths(ctx)
}

/// OpenDAN session registry entries keep the absolute session directory. Move
/// the ones under the old root; mark the ones left outside it unreachable.
fn sessions(ctx: &mut Convert<'_>) -> Result<()> {
    let from = ctx.manifest.source.root.clone();
    let mut moved = 0usize;
    let mut unreachable = Vec::new();
    for user in dirs(&ctx.root.join("data/home")) {
        for agent in dirs(&user.join("agents")) {
            let layout = libopendan::state::AgentLayout::new(&agent);
            let Ok(entries) = fs::read_dir(layout.sessions_dir()) else {
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            entries.sort();
            for entry in entries {
                let Some(id) = entry.file_stem().and_then(|s| s.to_str()).map(str::to_string) else {
                    continue;
                };
                if id.starts_with('.') || entry.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                let mut value: Value = serde_json::from_slice(&fs::read(&entry)?)
                    .with_context(|| format!("read {}", entry.display()))?;
                let Some(location) = value["location"].as_str().map(str::to_string) else {
                    continue;
                };
                match scope::relocate(&location, &from, ctx.root) {
                    Some(new) => {
                        let written = scope::native(&new);
                        if written != location {
                            value["location"] = written.into();
                            write_json(&entry, &value)?;
                            moved += 1;
                        }
                        // The binding names the old workdir and runtime uid; the
                        // session binds again on first use.
                        if ctx.moved() {
                            let binding = new
                                .join(libopendan::protocol::STATE_DIR)
                                .join(libopendan::protocol::BINDING_FILE);
                            if binding.exists() {
                                fs::remove_file(&binding)?;
                            }
                        }
                    }
                    None => {
                        let here = Path::new(&location);
                        if !here.is_absolute() || !here.join(libopendan::protocol::STATE_DIR).is_dir() {
                            let mark = layout.unreachable_mark(&id);
                            fs::create_dir_all(mark.parent().unwrap())?;
                            super::write_atomic(&mark, super::now().saturating_mul(1000).to_string().as_bytes())?;
                            unreachable.push(location);
                        }
                    }
                }
            }
        }
    }
    if !unreachable.is_empty() {
        ctx.warnings.push(format!(
            "{} Agent sessions were outside the installation and are not restored: {}",
            unreachable.len(),
            unreachable.join(", ")
        ));
    }
    let _ = moved;
    Ok(())
}

/// Stores that lived outside `<root>` were exported under `storage/`; point the
/// store list at them with relative paths.
pub fn named_store(ctx: &mut Convert<'_>) -> Result<()> {
    if ctx.manifest.relocated.is_empty() {
        return Ok(());
    }
    let path = ctx.root.join("storage/named_store.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&path)?)?;
    if let Some(stores) = config["stores"].as_array_mut() {
        for store in stores {
            let Some(p) = store["path"].as_str() else { continue };
            if let Some(r) = ctx.manifest.relocated.iter().find(|r| r.original == p) {
                let rel = r.payload.trim_start_matches("storage/");
                store["path"] = format!("./{rel}").into();
            }
        }
    }
    write_json(&path, &config)
}

/// Clients may have seen changes made after the backup: every bucket goes on as a new instance, so
/// that none of their checkpoints passes. An index without instances gets them from the migration.
pub fn bucket_instances(ctx: &mut Convert<'_>) -> Result<()> {
    let path = bucket_index(ctx.root)?;
    if !path.exists() {
        return Ok(());
    }
    let mut db = rusqlite::Connection::open(&path)?;
    let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version == bucket_store::INDEX_SCHEMA_VERSION {
        let tx = db.transaction()?;
        bucket_store::restart_instances(&tx, bucket_store::now_ms())?;
        tx.commit()?;
    }
    Ok(())
}

fn bucket_index(root: &Path) -> Result<std::path::PathBuf> {
    use buckyos_api::*;
    let mut config = bucket_index_rdb_instance_config();
    let system_config = root.join("local/system_config");
    if system_config.exists() {
        let key = format!("services/{NFS_SERVER_SERVICE_NAME}/spec");
        if let Some(spec) = system_config::sled_provider::SledStore::open_existing(&system_config)?.snapshot()?.get(key.as_bytes()) {
            for (id, declared) in parse_spec_rdb_instances(&key, std::str::from_utf8(spec)?)? {
                if id == BUCKET_INDEX_RDB_INSTANCE_ID {
                    config = declared;
                }
            }
        }
    }
    let paths = offline_rdb_paths(root, NFS_SERVER_SERVICE_NAME, None, BUCKET_INDEX_RDB_INSTANCE_ID, &config)?;
    Ok(paths.into_iter().next().context("the bucket index has no path")?.1)
}

/// The folders Apps may read, and links stopped, since the backup are unknown here. An App asks
/// again; the links stay as the backup had them, since restoring a Zone means they work.
pub fn app_grants(ctx: &mut Convert<'_>) -> Result<()> {
    let path = ctx.root.join("data/.fsdb/filedb.sqlite");
    if !path.exists() {
        return Ok(());
    }
    let db = rusqlite::Connection::open(&path)?;
    let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version >= 2 {
        let ended = db.execute("UPDATE grants SET revoked=1 WHERE app_instance IS NOT NULL AND revoked=0", [])?;
        if ended > 0 {
            ctx.warnings.push(format!("{ended} folders have to be chosen again in the Apps that read them"));
        }
    }
    let links: i64 = db.query_row("SELECT COUNT(*) FROM shares WHERE kind='link' AND status='active'", [], |r| r.get(0))?;
    if links > 0 {
        ctx.warnings.push(format!("{links} shared links are as they were at the time of the backup; stop again those stopped since"));
    }
    Ok(())
}

/// The OS account host-runtime Agents run as exists only on Linux, and only
/// when this computer has the same account.
pub fn host_account(ctx: &mut Convert<'_>) -> Result<()> {
    use buckyos_api::host_account::HOST_ACCOUNT_FILE;
    let path = ctx.root.join("etc").join(HOST_ACCOUNT_FILE);
    if !path.exists() {
        return Ok(());
    }
    let account = super::read_json(&path)?["account"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let usable = cfg!(target_os = "linux")
        && (account == "root" || buckyos_api::node_control::lookup_os_user(&account).is_some());
    if !usable {
        fs::remove_file(&path)?;
        ctx.warnings.push(format!(
            "the host account {account} for Agents is not restored; choose one again in the Agent settings if needed"
        ));
    }
    Ok(())
}

/// Agent workspaces and Goal skill references keep absolute directories.
fn agent_paths(ctx: &mut Convert<'_>) -> Result<()> {
    let mut outside = Vec::new();
    for user in dirs(&ctx.root.join("data/home")) {
        for agent in dirs(&user.join("agents")) {
            let mut files = Vec::new();
            if let Ok(d) = fs::read_dir(agent.join("state/workspaces")) {
                files.extend(d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")));
            }
            for goal in dirs(&agent.join("state/goals")) {
                files.push(goal.join("goal.json"));
                files.push(goal.join("state.json"));
                if let Ok(d) = fs::read_dir(goal.join("revisions")) {
                    files.extend(d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")));
                }
            }
            files.sort();
            for file in files.into_iter().filter(|f| f.is_file()) {
                let mut value: Value = match serde_json::from_slice(&fs::read(&file)?) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                let mut changed = false;
                if let Some(dir) = value.pointer_mut("/location/directory") {
                    changed |= ctx.relocate_value(dir);
                    if let Some(d) = dir.as_str() {
                        if !Path::new(d).starts_with(ctx.root) && !Path::new(d).is_dir() {
                            outside.push(d.to_string());
                        }
                    }
                }
                for skills in ["/initial_skills", "/definition/initial_skills"] {
                    if let Some(list) = value.pointer_mut(skills).and_then(Value::as_array_mut) {
                        for skill in list {
                            if let Some(r) = skill.get_mut("ref") {
                                changed |= ctx.relocate_value(r);
                            }
                        }
                    }
                }
                if changed {
                    write_json(&file, &value)?;
                }
            }
        }
    }
    if !outside.is_empty() {
        ctx.warnings.push(format!(
            "{} Agent workspaces were outside the installation and are not on this computer: {}",
            outside.len(),
            outside.join(", ")
        ));
    }
    Ok(())
}

/// `nodes/<node>/settings` `executor.owner_agents` is seeded once by node_daemon
/// from this host (home directories, run-as uid). On another host it is removed
/// so node_daemon seeds it again.
pub fn executor_owner_agents(ctx: &mut Convert<'_>) -> Result<()> {
    use system_config::kv_provider::KVStoreProvider;
    if !ctx.moved() {
        return Ok(());
    }
    let path = ctx.root.join("local/system_config");
    if !path.exists() {
        return Ok(());
    }
    let store = system_config::sled_provider::SledStore::open_existing(&path)?;
    let keys: Vec<String> = store
        .snapshot()?
        .keys()
        .filter_map(|k| std::str::from_utf8(k).ok())
        .filter(|k| {
            let p: Vec<_> = k.split('/').collect();
            p.len() == 3 && p[0] == "nodes" && p[2] == "settings"
        })
        .map(str::to_string)
        .collect();
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    for key in keys {
        let Some(raw) = runtime.block_on(store.get(key.clone()))? else {
            continue;
        };
        let mut settings: Value = serde_json::from_str(&raw)?;
        let Some(executor) = settings.get_mut("executor").and_then(Value::as_object_mut) else {
            continue;
        };
        if let Some(old) = executor.remove("owner_agents") {
            let custom = ["env", "ops"].iter().any(|k| match old.get(*k) {
                Some(Value::Object(o)) => !o.is_empty(),
                Some(Value::Array(a)) => !a.is_empty(),
                Some(Value::Null) | None => false,
                Some(_) => true,
            });
            runtime.block_on(store.set(key.clone(), serde_json::to_string(&settings)?))?;
            ctx.warnings.push(format!(
                "{key}: the host execution settings of the old computer were removed and are created again for this one{}",
                if custom { "; customized environment or operations must be set again" } else { "" }
            ));
        }
    }
    Ok(())
}
