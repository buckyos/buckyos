use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use buckyos_api::{atomic_write, AppInstanceId};
use ndn_lib::{build_named_object_by_json, ObjId};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::resolve_static_dir_pkg_id;

pub(super) type StaticRoots = HashMap<String, PathBuf>;

const GRACE_PERIOD: Duration = Duration::from_secs(300);
const MAX_ASSET_ENTRIES: usize = 4096;
const MAX_ASSET_DEPTH: usize = 8;

#[derive(Default)]
pub(super) struct StaticWebRoutes {
    zone: Option<String>,
    hosts: BTreeMap<String, Route>,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Scope {
    app_instance_id: AppInstanceId,
    access_mode: String,
    dir_pkg_id: String,
}

#[derive(Clone)]
struct Route {
    scope: Scope,
    server: String,
    current: Directory,
    previous: Option<Previous>,
}

#[derive(Clone)]
struct Directory {
    object_id: ObjId,
    root: PathBuf,
}

impl Directory {
    fn server(&self) -> String {
        format!("__static_{}", self.object_id.to_base32())
    }
}

#[derive(Clone)]
struct Previous {
    directory: Directory,
    paths: Map<String, Value>,
    expires: Instant,
}

impl StaticWebRoutes {
    pub(super) fn serves(&self, host: &str, app: &Map<String, Value>) -> bool {
        self.hosts.get(host).is_some_and(|route| {
            Scope::deserialize(app).is_ok_and(|scope| scope == route.scope)
                && app
                    .get("dir_pkg_objid")
                    .and_then(|id| ObjId::deserialize(id).ok())
                    .is_some_and(|id| id == route.current.object_id)
        })
    }

    pub(super) fn expire(&mut self, path: &Path, now: Instant) -> anyhow::Result<Option<ObjId>> {
        let expired = |route: &Route| route.previous.as_ref().is_some_and(|p| now >= p.expires);
        if !self.hosts.values().any(expired) {
            return Ok(None);
        }
        let mut info: Value = serde_json::from_slice(&fs::read(path)?)?;
        if let Some(apps) = info.get_mut("app_info").and_then(Value::as_object_mut) {
            for (host, route) in &self.hosts {
                if expired(route) {
                    if let Some(app) = apps.get_mut(host).and_then(Value::as_object_mut) {
                        app.remove("previous_static");
                    }
                }
            }
        }
        let (id, content) = build_named_object_by_json("node_gateway_info", &info);
        atomic_write(path, content.as_bytes()).map_err(anyhow::Error::msg)?;
        for route in self.hosts.values_mut().filter(|r| expired(r)) {
            route.previous = None;
        }
        Ok(Some(id))
    }

    pub(super) fn prepare(&self, info: &mut Value, roots: &StaticRoots, now: Instant) -> Self {
        let mut next = Self {
            zone: info["node_info"]["this_zone_host"]
                .as_str()
                .map(str::to_owned),
            hosts: BTreeMap::new(),
        };
        let Some(apps) = info.get_mut("app_info").and_then(Value::as_object_mut) else {
            return next;
        };
        for (host, entry) in apps {
            let Some(app) = entry.as_object_mut() else {
                continue;
            };
            app.remove("static_server");
            app.remove("previous_static");
            let Ok(Some(id)) = resolve_static_dir_pkg_id(app) else {
                continue;
            };
            let Ok(scope) = Scope::deserialize(&*app) else {
                continue;
            };
            if app.get("app_id").and_then(Value::as_str)
                != Some(scope.app_instance_id.app_id().as_str())
                || app.get("app_owner_user_id").and_then(Value::as_str)
                    != Some(scope.app_instance_id.owner_user_id())
                || !matches!(scope.access_mode.as_str(), "public" | "private")
            {
                continue;
            }
            let old = self
                .hosts
                .get(host)
                .filter(|old| self.zone == next.zone && old.scope == scope);
            let route = match roots.get(&id) {
                Some(root) => {
                    let Ok(object_id) = ObjId::deserialize(&app["dir_pkg_objid"]) else {
                        continue;
                    };
                    if !root.ends_with(object_id.to_filename())
                        || !root.symlink_metadata().is_ok_and(|m| m.is_dir())
                    {
                        continue;
                    }
                    let current = Directory {
                        object_id,
                        root: root.clone(),
                    };
                    Route {
                        server: format!(
                            "__web_{}_{}",
                            scope.access_mode,
                            scope.app_instance_id.runtime_key()
                        ),
                        previous: old.and_then(|old| old.previous_for(&current, now)),
                        scope,
                        current,
                    }
                }
                None => match old.filter(|old| old.current.root.is_dir()) {
                    Some(old) => old.clone(),
                    None => continue,
                },
            };
            app.insert("static_server".into(), json!(route.server));
            if let Some(old) = &route.previous {
                app.insert(
                    "previous_static".into(),
                    json!({
                        "server": old.directory.server(),
                        "paths": old.paths,
                    }),
                );
            }
            next.hosts.insert(host.clone(), route);
        }
        next
    }

    pub(super) fn configure(&self, config: &mut Value) {
        let Some(servers) = config.get_mut("servers").and_then(Value::as_object_mut) else {
            return;
        };
        for route in self.hosts.values() {
            let Some(mut service) = servers.get(&route.scope.dir_pkg_id).cloned() else {
                continue;
            };
            if service["type"] != "dir" {
                continue;
            }
            let public = route.scope.access_mode == "public";
            let policy = if public {
                "no-cache"
            } else {
                "private, no-cache"
            };
            service["root_path"] = json!(route.current.root);
            service["etag_namespace"] = json!(route.current.object_id.to_base32());
            service["html_cache_control"] = json!(policy);
            service["cache_control"] = json!(policy);
            service["immutable_assets"] = json!(public);
            servers.insert(route.server.clone(), service);
            for dir in
                std::iter::once(&route.current).chain(route.previous.iter().map(|p| &p.directory))
            {
                servers.insert(
                    dir.server(),
                    json!({
                        "type": "dir",
                        "root_path": dir.root,
                        "cache_control": "no-store",
                    }),
                );
            }
        }
    }
}

impl Route {
    fn previous_for(&self, current: &Directory, now: Instant) -> Option<Previous> {
        if self.current.object_id == current.object_id {
            return self
                .previous
                .as_ref()
                .filter(|p| now < p.expires && p.directory.root.is_dir())
                .cloned();
        }
        let paths = old_assets(&self.current.root, &current.root);
        (!paths.is_empty()).then(|| Previous {
            directory: self.current.clone(),
            paths,
            expires: now + GRACE_PERIOD,
        })
    }
}

fn fingerprinted(name: &str) -> bool {
    let Some((stem, "js" | "mjs" | "css")) = name.rsplit_once('.') else {
        return false;
    };
    if !stem.is_ascii() {
        return false;
    }
    if let Some((base, hash)) = stem.rsplit_once(['-', '.']) {
        if !base.is_empty()
            && (8..=64).contains(&hash.len())
            && hash.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return true;
        }
    }
    if stem.len() <= 9 {
        return false;
    }
    let (base, hash) = stem.split_at(stem.len() - 8);
    base.ends_with('-')
        && hash
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        && hash
            .bytes()
            .any(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn old_assets(old: &Path, current: &Path) -> Map<String, Value> {
    let mut paths = Map::new();
    let mut pending = vec![PathBuf::from("assets")];
    let mut budget = MAX_ASSET_ENTRIES;
    while let Some(dir) = pending.pop() {
        let source = old.join(&dir);
        if !source.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(files) = fs::read_dir(source) else {
            continue;
        };
        for entry in files.flatten() {
            if budget == 0 {
                return paths;
            }
            budget -= 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.')
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            {
                continue;
            }
            let path = dir.join(&name);
            if kind.is_dir() && path.components().count() < MAX_ASSET_DEPTH {
                pending.push(path);
            } else if kind.is_file()
                && fingerprinted(&name)
                && current
                    .join(&path)
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == ErrorKind::NotFound)
            {
                let key = format!("/{}", path.to_string_lossy().replace('\\', "/"));
                paths.insert(key, Value::Bool(true));
            }
        }
    }
    paths
}
