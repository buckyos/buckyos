//! K3c: the offline list of publications names every link `ws.list_publications` gives, old
//! names included, and expects what the publication route answers.

mod common;

use aiworkspace_store::backup_checklist::{checklist, checklist_databases};
use aiworkspace_store::Service;
use buckyos_api::backup_checklist::{ChecklistCategory, ChecklistSource};
use common::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

const ZONE: &str = "alice.example.com";

fn copy_databases(root: &std::path::Path, copies: &std::path::Path) {
    for rel in checklist_databases(root).unwrap() {
        for ext in ["", "-wal", "-journal"] {
            let src = root.join(format!("{}{ext}", rel.display()));
            if src.is_file() {
                let dst = copies.join(format!("{}{ext}", rel.display()));
                std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
                std::fs::copy(&src, &dst).unwrap();
            }
        }
    }
}

#[test]
fn publications_and_their_old_names() {
    let root = tempfile::tempdir().unwrap();
    let copies = tempfile::tempdir().unwrap();
    let svc = Service::open_with_clock(
        &root.path().join("data/aiworkspace"),
        objects(root.path()),
        Arc::new(|| T0),
    )
    .unwrap();
    let empty = ChecklistSource {
        root: root.path(),
        copies: copies.path(),
        zone_host: ZONE,
        now: (T0 / 1000) as u64,
    };
    assert!(
        checklist(&empty).unwrap().is_empty(),
        "no Workspace, nothing to check"
    );

    let id = svc
        .create_workspace(&alice(), "Project Plan", None)
        .unwrap()["workspace_id"]
        .as_str()
        .unwrap()
        .to_string();
    let online = {
        let handle = svc.workspace(&id).unwrap();
        let mut ws = handle.lock().unwrap();
        replay_fixture(&mut ws, &alice());
        ws.publish_entity(&alice(), "tasks", Some("tasks")).unwrap();
        ws.publish_entity(&alice(), "tasks", Some("todo")).unwrap();
        ws.publish_entity(&alice(), "notes", None).unwrap();
        for gone in ["cell-notes", "notes"] {
            let life = ws.read(&alice(), gone, None).unwrap()["life_rev"].clone();
            ok(
                &mut ws,
                &alice(),
                json!([{ "op": "entity.delete", "entity_id": gone, "expect": { "rev": life } }]),
            );
        }
        // what ws.publish / ws.list_publications answer: the service puts `https://aiws-<label>.<zone>` before the path
        let base = format!(
            "https://aiws-{}.{ZONE}",
            aiworkspace_core::id::workspace_host_label(&id)
        );
        ws.list_publications(&alice()).unwrap()["publications"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    format!("{base}{}", p["path"].as_str().unwrap()),
                    p["entity_id"].as_str().unwrap().to_string(),
                )
            })
            .collect::<BTreeMap<String, String>>()
    };

    copy_databases(root.path(), copies.path());
    let src = ChecklistSource {
        root: root.path(),
        copies: copies.path(),
        zone_host: ZONE,
        now: (T0 / 1000) as u64,
    };
    let items = checklist(&src).unwrap();
    let by_url: BTreeMap<&str, _> = items.iter().map(|i| (i.url.as_str(), i)).collect();
    assert!(items.iter().all(|i| i.category == ChecklistCategory::Aiws));

    // both names of `tasks` resolve; the online list shows the live entities only
    let tasks = format!(
        "https://aiws-{}.{ZONE}/project-plan/tasks",
        aiworkspace_core::id::workspace_host_label(&id)
    );
    let todo = format!(
        "https://aiws-{}.{ZONE}/project-plan/todo",
        aiworkspace_core::id::workspace_host_label(&id)
    );
    for (url, entity) in &online {
        let item = by_url
            .get(url.as_str())
            .unwrap_or_else(|| panic!("{url} is not listed: {items:?}"));
        assert!(
            !item.expect.available || item.expect.json.get("/entity_id") == Some(&json!(entity)),
            "{item:?}"
        );
    }
    assert!(online.contains_key(&tasks) && online.contains_key(&todo));
    for url in [&tasks, &todo] {
        let item = by_url[url.as_str()];
        assert!(item.expect.available, "{url}");
        assert_eq!(item.expect.json["/entity_id"], json!("tasks"));
        assert_eq!(item.expect.json["/workspace_id"], json!(id));
        assert_eq!(item.expect.json["/type_id"], json!("buckyos.table-source"));
        assert_eq!(
            item.expect.json["/name"],
            json!(url.rsplit('/').next().unwrap())
        );
    }
    assert!(by_url[tasks.as_str()]
        .label
        .as_deref()
        .unwrap()
        .ends_with("(old name)"));
    // what the route would answer for the name, read through the same store call
    let handle = svc.workspace(&id).unwrap();
    let ws = handle.lock().unwrap();
    let answered: Value = ws.public_content("todo", false, true).unwrap();
    for (pointer, expected) in &by_url[todo.as_str()].expect.json {
        assert_eq!(answered.pointer(pointer), Some(expected), "{pointer}");
    }

    // a publication whose entity was deleted answers 404 already: recorded, not requested
    let notes = format!(
        "https://aiws-{}.{ZONE}/project-plan/notes",
        aiworkspace_core::id::workspace_host_label(&id)
    );
    assert!(!by_url[notes.as_str()].expect.available, "{items:?}");
    assert!(ws.public_content("notes", false, false).is_err());
    assert_eq!(items.len(), 3);
}
