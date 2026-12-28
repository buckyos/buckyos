//! Restore acceptance list of AI Workspace (notepads/buckyos-app-backup-restore-todo.md §3.11, K3c):
//! every publication name, aliases included, at `https://aiws-<id>.<zone>/<workspace slug>/<name>`
//! (the link `ws.publish` and `ws.list_publications` give), checked offline by `public_content`
//! on the exported Workspace, the same call the publication route answers with.

use crate::objects::{LocalBuckets, ObjectStore};
use crate::workspace::{Clock, Workspace};
use aiworkspace_core::id::workspace_host_label;
use buckyos_api::backup_checklist::{
    ChecklistCategory, ChecklistExpect, ChecklistItem, ChecklistSource,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn workspaces() -> PathBuf {
    Path::new("data").join("aiworkspace").join("workspaces")
}

/// Workspace folders under `<base>/data/aiworkspace/workspaces`, relative to `base`.
fn folders(base: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(base.join(workspaces())) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for entry in entries {
        let rel = workspaces().join(entry?.file_name());
        if base.join(&rel).join("doc.sqlite").is_file() {
            out.push(rel);
        }
    }
    out.sort();
    Ok(out)
}

/// Main files of the databases `checklist` reads, relative to `root`: both halves of every Workspace.
pub fn checklist_databases(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    Ok(folders(root)?
        .into_iter()
        .flat_map(|dir| [dir.join("doc.sqlite"), dir.join("local.sqlite")])
        .collect())
}

pub fn checklist(src: &ChecklistSource) -> anyhow::Result<Vec<ChecklistItem>> {
    let dirs = folders(src.copies)?;
    if dirs.is_empty() {
        return Ok(Vec::new());
    }
    // No content is read (`with_bytes` false), so an empty object store stands in for the Zone's.
    let nothing = named_store::NamedDataMgr::new();
    let buckets = LocalBuckets::new(
        bucket_store::BucketStore::new(bucket_store::IndexDb::open_in_memory()?, nothing.clone()),
        Default::default(),
        None,
    );
    let objects = ObjectStore::new(nothing, Arc::new(buckets));
    let now_ms = src.now as i64 * 1000;
    let clock: Clock = Arc::new(move || now_ms);
    let zone = src.zone_host.trim_end_matches('.').to_ascii_lowercase();
    let mut out = Vec::new();
    for dir in dirs {
        let ws = Workspace::open(&src.copies.join(&dir), objects.clone(), clock.clone())?;
        let base = format!(
            "https://aiws-{}.{zone}/{}",
            workspace_host_label(&ws.workspace_id),
            ws.workspace_slug()
        );
        let names: Vec<(String, bool)> = {
            let mut st = ws
                .local
                .prepare("SELECT name, current FROM publications ORDER BY name")?;
            let rows = st
                .query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? == 1)))?
                .collect::<rusqlite::Result<_>>()?;
            rows
        };
        for (name, current) in names {
            let expect = match ws.public_content(&name, false, false) {
                Ok(v) => {
                    let mut expect = ChecklistExpect::ok();
                    for key in ["workspace_id", "entity_id", "name", "type_id"] {
                        expect.json.insert(format!("/{key}"), v[key].clone());
                    }
                    expect
                }
                Err(e) => ChecklistExpect::gone(e.to_string()),
            };
            let label = format!(
                "{} / {name}{}",
                ws.title(),
                if current { "" } else { " (old name)" }
            );
            out.push(ChecklistItem {
                category: ChecklistCategory::Aiws,
                url: format!("{base}/{name}"),
                expect,
                label: Some(label),
            });
        }
    }
    Ok(out)
}
