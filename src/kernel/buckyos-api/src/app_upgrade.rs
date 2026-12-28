use crate::{
    app_rdb_directory, app_rdb_paths, resolve_app_rdb, validate_app_owned_path,
    validate_app_sqlite_files, AppDoc, AppInstanceId, AppRdbInstance, AppServiceInstanceConfig,
    AppServiceSpec, AppType, DeploymentIdentity, RdbBackend, RdbInstanceConfig, RdbPartition,
    SelectorType,
};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

mod catalog;
mod runtime;
use catalog::*;
pub use catalog::{app_upgrade_catalog_path, app_upgrade_inventory, read_app_upgrade_status};
pub use runtime::*;

type Checked<T> = Result<T, &'static str>;
type Configs = HashMap<String, RdbInstanceConfig>;
const INVALID: &str = "invalid_upgrade_catalog";
const MISSING: &str = "required_copy_missing";
const DENIED: &str = "access_denied";
const STALE: &str = "stale_upgrade_task";
const U: RdbPartition = RdbPartition::UserData;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppUpgradeMode {
    Offline,
    Progressive,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppRdbStep {
    pub from: u32,
    pub to: u32,
    pub id: String,
    pub digest: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppRdbUpgradeResource {
    pub name: String,
    pub partition: RdbPartition,
    pub target: u32,
    pub readable: Vec<u32>,
    pub steps: Vec<AppRdbStep>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppRdbUpgrade {
    pub mode: AppUpgradeMode,
    pub resources: Vec<AppRdbUpgradeResource>,
}

impl AppRdbUpgradeResource {
    fn route(&self, mut from: u32) -> Checked<Vec<AppRdbStep>> {
        let edges: HashMap<_, _> = self.steps.iter().map(|s| (s.from, s)).collect();
        let mut path = vec![];
        while from != self.target {
            if path.len() >= self.steps.len() {
                return Err("unsupported_source_version");
            }
            let step = *edges.get(&from).ok_or("migration_path_missing")?;
            from = step.to;
            path.push(step.clone());
        }
        Ok(path)
    }
}

impl AppRdbUpgrade {
    pub fn validate(&self, doc: &AppDoc) -> Result<(), String> {
        if doc.app_type != AppType::AppService
            || doc.pkg_list.script.is_none()
            || doc.selector_type != SelectorType::Single
            || self.resources.is_empty()
        {
            return Err("rdb_upgrade requires a single script dapp and user_data resources".into());
        }
        let configs = doc
            .service_config_tips
            .rdb_instances
            .iter()
            .map(|(name, decl)| (name.clone(), decl.to_config()))
            .collect();
        self.validate_configs(&configs)
    }

    fn validate_configs(&self, configs: &Configs) -> Result<(), String> {
        let valid = |n: u32| (1..=i32::MAX as u32).contains(&n);
        let mut names = HashSet::new();
        for resource in &self.resources {
            let name = &resource.name;
            let readable = resource.readable.iter().copied().collect::<HashSet<_>>();
            if !names.insert(name)
                || resource.partition != U
                || !valid(resource.target)
                || !configs.get(name).is_some_and(|cfg| {
                    cfg.backend == RdbBackend::Sqlite
                        && cfg.version == u64::from(resource.target)
                        && cfg.partitions.contains(&U)
                })
                || resource.readable.iter().any(|v| !valid(*v))
                || readable.len() != resource.readable.len()
            {
                return Err(format!("invalid rdb_upgrade resource {name}"));
            }
            let mut edges = HashMap::new();
            let mut ids = HashSet::new();
            for s in &resource.steps {
                if !valid(s.from)
                    || !valid(s.to)
                    || s.from == s.to
                    || s.from == resource.target
                    || !readable.contains(&s.from)
                    || edges.insert(s.from, s.to).is_some()
                    || !ids.insert(&s.id)
                    || s.id.trim().is_empty()
                    || s.id.len() > 128
                    || !s.digest.strip_prefix("sha256:").is_some_and(|h| {
                        h.len() == 64
                            && h.bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    })
                {
                    return Err(format!("invalid rdb_upgrade step for {name}"));
                }
            }
            let mut reached = HashSet::from([resource.target]);
            for &version in edges.keys() {
                let mut trail = HashSet::new();
                let mut v = version;
                while !reached.contains(&v) {
                    if !trail.insert(v) {
                        return Err(format!("{name}: migration_cycle"));
                    }
                    v = *edges
                        .get(&v)
                        .ok_or_else(|| format!("{name}: migration_path_missing"))?;
                }
                reached.extend(trail);
            }
        }
        if configs
            .iter()
            .any(|(n, c)| c.partitions.contains(&U) && !names.contains(n))
        {
            return Err("rdb_upgrade must cover every user_data instance".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppRdbCopy {
    pub name: String,
    pub partition: RdbPartition,
    pub version: u32,
    pub copy_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppUpgradeResourcePlan {
    pub name: String,
    pub partition: RdbPartition,
    pub target: u32,
    pub current: Option<AppRdbCopy>,
    pub sources: Vec<AppRdbCopy>,
    pub steps: Vec<AppRdbStep>,
    pub legacy_connection: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppUpgradeHandover {
    #[serde(rename = "taskId")]
    pub task_id: String,
    pub steps: Vec<AppRdbStep>,
    #[serde(default)]
    pub progress: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppUpgradePlan {
    pub schema_version: u32,
    pub declaration: Option<AppRdbUpgrade>,
    pub previous_deployment: Option<DeploymentIdentity>,
    pub inherited_task: Option<AppUpgradeHandover>,
    pub previous_version: Option<String>,
    pub target_version: String,
    pub reason: String,
    pub resources: Vec<AppUpgradeResourcePlan>,
    pub required_bytes: u64,
    pub available_bytes: u64,
}

impl AppUpgradePlan {
    pub fn fingerprint_material(&self) -> Value {
        let mut v = json!(self);
        let object = v.as_object_mut().unwrap();
        object.remove("required_bytes");
        object.remove("available_bytes");
        if let Some(handover) = object
            .get_mut("inherited_task")
            .and_then(Value::as_object_mut)
        {
            handover.remove("progress");
        }
        v
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppUpgradeStatus {
    pub task_id: String,
    pub phase: String,
    pub mode: AppUpgradeMode,
    pub reason: String,
    pub previous_deployment: Option<DeploymentIdentity>,
    pub inherited_task: Option<AppUpgradeHandover>,
    pub target_deployment: DeploymentIdentity,
    pub active_deployment: Option<DeploymentIdentity>,
    pub target_version: String,
    pub active_version: Option<String>,
    pub sources: Vec<AppRdbCopy>,
    pub targets: Vec<AppRdbCopy>,
    pub reused: Vec<String>,
    #[serde(default)]
    pub progress: Value,
    pub error: Option<String>,
    pub retained_bytes: u64,
}

fn legacy_copy(id: &AppInstanceId, name: &str, version: u32, connection: &str) -> AppRdbCopy {
    let key = json!([id, name, U, version, connection]).to_string();
    AppRdbCopy {
        name: name.into(),
        partition: U,
        version,
        copy_id: hex::encode(Sha256::digest(key)),
    }
}

fn check_space(root: &Path, id: &AppInstanceId, required: u64) -> Checked<u64> {
    let dir = app_upgrade_catalog_path(root, id)?;
    let dir = dir
        .ancestors()
        .find(|p| p.is_dir())
        .ok_or("storage_unavailable")?;
    #[cfg(unix)]
    let available = {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).map_err(|_| DENIED)?;
        let mut space = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        if unsafe { libc::statvfs(path.as_ptr(), space.as_mut_ptr()) } != 0 {
            return Err("storage_unavailable");
        }
        let space = unsafe { space.assume_init() };
        (space.f_bavail as u64).saturating_mul(space.f_frsize as u64)
    };
    #[cfg(not(unix))]
    let disks = sysinfo::Disks::new_with_refreshed_list();
    #[cfg(not(unix))]
    let available = disks
        .iter()
        .filter(|d| dir.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().components().count())
        .map(|d| d.available_space())
        .ok_or("storage_unavailable")?;
    if available < required {
        return Err("insufficient_space");
    }
    Ok(available)
}

fn estimate(bytes: u64) -> u64 {
    bytes.saturating_mul(2).max(1024 * 1024)
}

pub fn inspect_app_upgrade(
    root: &Path,
    id: &AppInstanceId,
    installed: Option<&AppServiceSpec>,
    doc: &AppDoc,
    configs: &Configs,
) -> Result<Option<AppUpgradePlan>, String> {
    let decl = doc.service_config_tips.rdb_upgrade.as_ref();
    if let Some(d) = decl {
        d.validate(doc)?;
        d.validate_configs(configs)?;
        if doc.schema_version != 2 || installed.is_some_and(|s| s.expected_instance_count > 1) {
            return Err("rdb_upgrade requires AppDoc v2 and a single instance".into());
        }
    }
    if installed.is_some_and(|s| &s.app_instance_id != id) {
        return Err(DENIED.into());
    }
    let owner = id.owner_user_id();
    let app = id.app_id().as_str();
    let paths = app_rdb_paths(root, app, owner, configs).map_err(|e| e.to_string())?;
    let catalog = read(root, id)?;
    if catalog.is_none()
        && installed.is_some_and(|s| s.is_installed() && s.spec_config.rdb_upgrade.is_some())
    {
        return Err(MISSING.into());
    }
    let active = catalog.as_ref().and_then(|c| c.active.as_ref());
    if catalog
        .as_ref()
        .and_then(|c| c.pending.as_ref())
        .is_some_and(|t| t.status.phase == "preparing")
    {
        return Err("upgrade_preparing: wait for the current task or cancel it".into());
    }
    let managed = decl.is_some() || catalog.is_some();
    if managed
        && active.is_some_and(|t| {
            t.status.targets.iter().any(|c| {
                !configs
                    .get(&c.name)
                    .is_some_and(|cfg| cfg.partitions.contains(&U))
            })
        })
    {
        return Err("a previously managed user_data resource is missing".into());
    }
    if let Some(cat) = &catalog {
        for (name, partition, path) in &paths {
            if *partition != U {
                continue;
            }
            for entry in cat.copies.values() {
                let stored = entry.path(root, id)?;
                if stored == *path && entry.copy.name == *name {
                    continue;
                }
                if crate::app_rdb_paths_overlap(path, &stored) {
                    return Err(format!("{name}: instance_path_conflict"));
                }
            }
        }
    }
    let prior = installed.filter(|s| s.is_installed());
    let prev = active
        .map(|t| &t.status.target_deployment)
        .or_else(|| prior.map(|s| &s.deployment));
    let old_version = active
        .map(|t| &t.status.target_version)
        .or_else(|| prior.map(|s| &s.app_doc.version));
    let mut resources = vec![];
    let mut required: u64 = 0;
    for (name, part, path) in paths {
        if part != U {
            continue;
        }
        let target = configs[name].version as u32;
        let mut sources = vec![];
        let mut legacy_connection = None;
        let prior_copy = active.and_then(|t| t.status.targets.iter().find(|c| c.name == name));
        let current = if let Some(c) = prior_copy {
            let task = active.unwrap();
            sources.extend(
                task.status
                    .sources
                    .iter()
                    .filter(|c| c.name == name)
                    .cloned(),
            );
            Some(c.clone())
        } else {
            let old = installed
                .map(|s| &s.spec_config.rdb_instances)
                .filter(|m| m.get(name).is_some_and(|c| c.partitions.contains(&U)));
            let map = old.unwrap_or(configs);
            let original = resolve_app_rdb(root, app, owner, map, name, Some(U))?;
            if path != original.path
                && (probe(&path)?.is_some() || !managed && original.path.exists())
            {
                return Err(format!("{name}: instance_path_conflict"));
            }
            legacy_connection = Some(map[name].connection.clone());
            match probe(&original.path).map_err(|e| format!("{name}: {e}"))? {
                Some(v) => {
                    if old.is_some() && original.version != v {
                        return Err(format!("{name}: schema_mismatch"));
                    }
                    Some(legacy_copy(id, name, v, &map[name].connection))
                }
                None => None,
            }
        };
        let reuse = current.as_ref().is_some_and(|c| c.version == target);
        if let Some(c) = current.as_ref().filter(|_| !reuse) {
            sources.insert(0, c.clone());
        }
        let mut steps = vec![];
        let mut seen_steps = HashSet::new();
        let mut bytes = 0u64;
        for copy in current
            .iter()
            .chain(sources.iter().filter(|s| Some(*s) != current.as_ref()))
        {
            let path =
                if let Some(entry) = catalog.as_ref().and_then(|c| c.copies.get(&copy.copy_id)) {
                    entry.path(root, id)?
                } else {
                    Entry::new(copy.clone(), legacy_connection.clone()).path(root, id)?
                };
            require(&path, copy.version).map_err(|e| format!("{name}: {e}"))?;
            bytes = bytes.saturating_add(footprint(&path)?);
        }
        for source in &sources {
            let rule = decl.and_then(|d| d.resources.iter().find(|r| r.name == name))
                .ok_or_else(|| format!("{name}: migration_path_missing for v{} -> v{target}; keep current deployment or restore backup",source.version))?;
            for step in rule
                .route(source.version)
                .map_err(|e| format!("{name}: {e} v{} -> v{target}", source.version))?
            {
                if seen_steps.insert(step.from) {
                    steps.push(step);
                }
            }
        }
        if reuse && !sources.is_empty() {
            if decl.is_some_and(|d| d.mode == AppUpgradeMode::Offline) {
                return Err(format!("{name}: wait for progressive migration to complete before reusing this target offline"));
            }
            let previous = active
                .and_then(|t| t.plan.resources.iter().find(|r| r.name == name))
                .ok_or(STALE)?;
            if steps.iter().any(|s| !previous.steps.contains(s)) {
                return Err(format!(
                    "{name}: unfinished migration steps changed; wait for completion"
                ));
            }
        }
        if !reuse && decl.is_none() && managed {
            return Err(format!(
                "{name}: a new managed copy requires an rdb_upgrade declaration"
            ));
        }
        if !reuse {
            required = required.saturating_add(estimate(bytes));
        }
        resources.push(AppUpgradeResourcePlan {
            name: name.into(),
            partition: U,
            target,
            current,
            sources,
            steps,
            legacy_connection,
        });
    }
    if !managed {
        return Ok(None);
    }
    if resources.is_empty() {
        return Err("missing managed resources".into());
    }
    let available = check_space(root, id, required)?;
    let reason = if prior.is_none() {
        if resources.iter().any(|r| r.current.is_some()) {
            "reinstall"
        } else {
            "install"
        }
    } else if old_version
        .and_then(|v| semver::Version::parse(v).ok())
        .zip(semver::Version::parse(&doc.version).ok())
        .is_some_and(|(a, b)| b < a)
    {
        "rollback"
    } else {
        "upgrade"
    };
    let inherited_task =
        active
            .filter(|t| !t.status.sources.is_empty())
            .map(|t| AppUpgradeHandover {
                task_id: t.status.task_id.clone(),
                steps: t
                    .plan
                    .resources
                    .iter()
                    .flat_map(|r| r.steps.iter().cloned())
                    .collect(),
                progress: t.status.progress.clone(),
            });
    Ok(Some(AppUpgradePlan {
        schema_version: 1,
        inherited_task,
        declaration: decl.cloned(),
        previous_deployment: prev.cloned(),
        previous_version: old_version.cloned(),
        target_version: doc.version.clone(),
        reason: reason.into(),
        resources,
        required_bytes: required,
        available_bytes: available,
    }))
}

#[cfg(test)]
mod tests;
