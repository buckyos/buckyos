//! What the node is and whether an operation was left unfinished (U11).
use super::scope::Layout;
use super::{live, read_json, NODE_IDENTITY};
use anyhow::Result;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub const PENDING_RESTORE: &str = "restore.json";
pub const PENDING_RESET: &str = "reset.json";
const PENDING_MIGRATE: &str = "transaction.json";

fn state_dir(root: &Path) -> std::path::PathBuf {
    root.join(".node-updater")
}

/// `restore`, `reset` or `migrate` when that operation did not finish.
pub fn pending(root: &Path) -> Option<&'static str> {
    let dir = state_dir(root);
    [
        (PENDING_RESTORE, "restore"),
        (PENDING_RESET, "reset"),
        (PENDING_MIGRATE, "migrate"),
    ]
    .into_iter()
    .find(|(file, _)| dir.join(file).exists())
    .map(|(_, name)| name)
}

fn has_entries(path: &Path, ignore: &[&str]) -> bool {
    fs::read_dir(path)
        .map(|d| {
            d.flatten().any(|e| {
                let name = e.file_name();
                !ignore.iter().any(|i| name == *i)
            })
        })
        .unwrap_or(false)
}

fn has_files(path: &Path, ignore: &[&str]) -> bool {
    let Ok(dir) = fs::read_dir(path) else {
        return false;
    };
    dir.flatten().any(|e| {
        if ignore.iter().any(|i| e.file_name() == *i) {
            return false;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => has_files(&e.path(), &[]),
            Ok(_) => true,
            Err(_) => true,
        }
    })
}

/// Data an empty node does not have (TODO §3.7). Relative paths.
pub fn residual(layout: &Layout) -> Vec<String> {
    let mut found = Vec::new();
    let root = &layout.root;
    if root.join("local/system_config").exists() {
        found.push("local/system_config".to_string());
    }
    if layout.security.join("start_config.json").exists() {
        found.push("security/start_config.json".to_string());
    }
    if let Ok(dir) = fs::read_dir(root.join("data/home")) {
        let mut users: Vec<_> = dir
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|e| format!("data/home/{}", e.file_name().to_string_lossy()))
            .collect();
        users.sort();
        found.extend(users);
    }
    if has_files(&root.join("storage"), &["named_store.json"]) {
        found.push("storage".to_string());
    }
    if has_entries(&root.join("local/identity"), &["readme"]) {
        found.push("local/identity".to_string());
    }
    found
}

pub fn node(layout: &Layout) -> Value {
    let root = &layout.root;
    let base = json!({
        "zone_did": null, "zone_host": null, "owner_did": null, "owner_public_key": null,
        "device_name": null, "edition": super::installed_edition(root),
        "platform": super::platform(), "build": buckyos_api::completed_install::target_build(),
        "running": false, "residual": [],
    });
    let mut node = base.as_object().unwrap().clone();
    if !root.is_dir() {
        node.insert("state".into(), "absent".into());
        return node.into();
    }
    node.insert("running".into(), (!live::running(root).is_empty()).into());
    let identity = root.join(NODE_IDENTITY);
    if identity.exists() {
        node.insert("state".into(), "activated".into());
        if let Ok(id) = read_json(&identity) {
            let zone = id["zone_did"].as_str().unwrap_or_default();
            node.insert(
                "zone_host".into(),
                super::zone_host(zone, &super::network(root)).into(),
            );
            for k in ["zone_did", "owner_did", "owner_public_key", "device_name"] {
                node.insert(k.into(), id[k].clone());
            }
        }
        return node.into();
    }
    let residual = residual(layout);
    node.insert(
        "state".into(),
        if residual.is_empty() { "empty" } else { "residual" }.into(),
    );
    node.insert("residual".into(), residual.into());
    node.into()
}

pub fn run(layout: &Layout, report: &mut crate::Report) -> Result<()> {
    let root = &layout.root;
    let busy = fs::File::open(state_dir(root).join("lock"))
        .map(|f| fs2::FileExt::try_lock_shared(&f).is_err())
        .unwrap_or(false);
    report.extra.insert("busy".into(), busy.into());
    report.extra.insert("pending".into(), pending(root).into());
    report.extra.insert("node".into(), node(layout));
    if let Some(record) = read_json(&root.join(super::RESTORE_RECORD)).ok() {
        report.extra.insert("restore".into(), record);
    }
    Ok(())
}
