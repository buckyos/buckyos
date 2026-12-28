//! `config.share_targets` (BuckyOS 分享目标): what `ws.list` offers of them — judged on the table or directory each one
//! adds to, what is not an entry passed over — and that a copy of the Workspace points at its own tables.

mod common;

use aiworkspace_store::workspace::Caller;
use common::*;
use serde_json::{json, Value};

const PLACE: &str = "https://ndn.buckyos.org/schemas/place/v0.json";

fn place() -> Value {
    json!({ "id": "place", "title": "加到地点", "selectors": [{ "schema": PLACE }], "to": "table", "target": { "entity_id": "places" },
            "fields": { "title": "/data/value/name", "url": "/url", "state": { "const": "idea" } } })
}

fn photos() -> Value {
    json!({ "id": "photos", "title": "传到照片", "selectors": [{ "mime": ["image/*", "video/*"] }], "to": "directory", "target": { "entity_id": "photos-d" } })
}

fn trip(env: &Env) -> String {
    let id = env.svc.create_workspace(&alice(), "团队旅行", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    ok(&mut ws, &alice(), json!([
        { "op": "entity.create", "entity_id": "trip-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "a", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "trip", "title": "旅行" } },
        { "op": "entity.create", "entity_id": "trip", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "a", "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": "旅行", "content_folder_id": "trip-content" } },
        { "op": "entity.create", "entity_id": "places", "type_id": "buckyos.table-source", "parent_id": "trip-content", "order_key": "a", "name": "地点", "payload": {} },
        { "op": "entity.create", "entity_id": "photos-d", "type_id": "buckyos.dir", "parent_id": "trip-content", "order_key": "b", "name": "照片", "payload": { "members": {} } },
    ]));
    set(&mut ws, json!([place(), photos()]));
    id
}

fn set(ws: &mut aiworkspace_store::Workspace, targets: Value) {
    ok(ws, &alice(), json!([{ "op": "entity.set_props", "entity_id": "root", "key": "config", "props": { "share_targets": targets } }]));
}

fn offered(env: &Env, who: &Caller, id: &str) -> Vec<String> {
    let list = env.svc.list_workspaces(who).unwrap();
    let item = list["workspaces"].as_array().unwrap().iter().find(|w| w["workspace_id"] == json!(id)).cloned().unwrap();
    item["share_targets"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_member_is_offered_what_it_may_add_to() {
    let env = env();
    let id = trip(&env);
    assert_eq!(offered(&env, &alice(), &id), ["place", "photos"]);
    let list = env.svc.list_workspaces(&alice()).unwrap();
    assert_eq!(list["workspaces"][0]["share_targets"][0], place());
    let handle = env.svc.workspace(&id).unwrap();
    let grant = |who: &str, on: Option<&str>, names: &[&str]| { handle.lock().unwrap().grant(&alice(), who, on, &caps(names)).unwrap(); };
    // reading the Workspace is not enough; adding to one of them is
    grant("bob", None, &["read"]);
    assert!(offered(&env, &bob(), &id).is_empty());
    grant("bob", Some("photos-d"), &["read", "append"]);
    let item = env.svc.list_workspaces(&bob()).unwrap()["workspaces"][0].clone();
    assert_eq!(item["capabilities"], json!(["read"]), "the Workspace's own capabilities say nothing about it");
    assert_eq!(offered(&env, &bob(), &id), ["photos"]);
    // who may write everything but the places
    let carol = Caller::user("carol");
    grant("carol", None, &["read", "update", "append"]);
    assert_eq!(offered(&env, &carol, &id), ["place", "photos"]);
    handle.lock().unwrap().acl_set(&alice(), &json!([{ "subject": "carol", "resource": "places", "allow": ["read"], "deny": ["update", "append"] }])).unwrap();
    assert_eq!(offered(&env, &carol, &id), ["photos"]);
}

#[test]
fn what_is_no_entry_is_passed_over() {
    let env = env();
    let id = trip(&env);
    let handle = env.svc.workspace(&id).unwrap();
    let with = |change: Value| { let mut v = place(); for (k, x) in change.as_object().unwrap() { v[k] = x.clone(); } v };
    let mut bad = vec![
        json!("text"), json!({}), with(json!({ "id": "a b" })), with(json!({ "id": "" })), with(json!({ "title": " " })), with(json!({ "title": "x".repeat(81) })),
        with(json!({ "selectors": [] })), with(json!({ "selectors": [{}] })), with(json!({ "selectors": [{ "mime": [] }] })), with(json!({ "selectors": [{ "host": "maps.example" }] })),
        with(json!({ "to": "group" })), with(json!({ "fields": {} })), with(json!({ "fields": { "title": "name" } })), with(json!({ "fields": { "title": { "const": [] } } })),
        with(json!({ "more": 1 })), with(json!({ "target": {} })),
        // another kind of entity than it says, and one that is not there
        with(json!({ "target": { "entity_id": "photos-d" } })), with(json!({ "target": { "entity_id": "gone" } })),
    ];
    bad.push(photos());
    bad.push(photos());
    set(&mut handle.lock().unwrap(), json!(bad));
    assert_eq!(offered(&env, &alice(), &id), ["photos"]);
    set(&mut handle.lock().unwrap(), json!("on"));
    assert!(offered(&env, &alice(), &id).is_empty());
    let many: Vec<Value> = (0..12).map(|i| with(json!({ "id": format!("t{i}") }))).collect();
    set(&mut handle.lock().unwrap(), json!(many));
    assert_eq!(offered(&env, &alice(), &id).len(), 8);
    // a table that is deleted takes nothing
    let mut ws = handle.lock().unwrap();
    let life = ws.read(&alice(), "places", None).unwrap()["life_rev"].clone();
    ok(&mut ws, &alice(), json!([{ "op": "entity.delete", "entity_id": "places", "expect": { "rev": life } }]));
    drop(ws);
    assert!(offered(&env, &alice(), &id).is_empty());
}

/// A clone, an import and a Workspace made from a template each add to their own tables.
#[test]
fn a_copy_takes_shares_into_its_own_tables() {
    let env = env();
    let id = trip(&env);
    let adds = |env: &Env, copy: &str| {
        assert_ne!(copy, id);
        assert_eq!(offered(env, &alice(), copy), ["place", "photos"]);
        let handle = env.svc.workspace(copy).unwrap();
        let mut ws = handle.lock().unwrap();
        let target = aiworkspace_store::share_targets::share_targets(&ws.settings().unwrap().0)[0]["target"]["entity_id"].as_str().unwrap().to_string();
        ok(&mut ws, &alice(), json!([{ "op": "table.insert_records", "source_id": target, "records": [{ "record_id": "r1", "values": {} }] }]));
    };
    let cloned = env.svc.clone_workspace(&alice(), &id).unwrap()["workspace_id"].as_str().unwrap().to_string();
    adds(&env, &cloned);

    let (package, template) = {
        let handle = env.svc.workspace(&id).unwrap();
        let mut ws = handle.lock().unwrap();
        let made = ws.export(&alice(), "share", true, None).unwrap();
        let package = fetched(&ws.objects, &made);
        let (item, _, files, _) = ws.ext_export_template(&alice(), &["trip".to_string()], &["places".to_string(), "photos-d".to_string()], &json!({ "id": "trip", "title": "旅行" })).unwrap();
        let files = files.into_iter().filter_map(|(k, v)| k.strip_prefix("templates/trip/").map(|name| (name.to_string(), v))).collect();
        (package, aiworkspace_store::template::parse_template(&item, files).unwrap())
    };
    let imported = env.svc.import(&alice(), &package, "new", false).unwrap()["workspace_id"].as_str().unwrap().to_string();
    adds(&env, &imported);
    let made = env.svc.create_from_template(&alice(), None, &template, &Default::default(), None, &json!({ "pkg_id": "trip", "template_id": "trip", "version": "1.0.0" })).unwrap()["workspace_id"].as_str().unwrap().to_string();
    adds(&env, &made);
    let source = env.svc.workspace(&id).unwrap();
    let row = source.lock().unwrap().read(&alice(), "places", Some(&json!({ "kind": "table_record", "record_id": "r1" })));
    assert!(row.is_err(), "the Workspace they were copied from got no row");
}
