//! View parameters as a table read binds them (`$param`, `$viewer`, `when`, reference tokens): the reads of
//! `aiworkspace-core`'s `tests/params.rs` that return rows, which run on SQLite.

mod common;
use aiworkspace_core::model::*;
use aiworkspace_core::plan::resolve_cell;
use aiworkspace_core::testkit::MemWorkspace;
use serde_json::{json, Value};

fn sessions() -> MemWorkspace {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([
        {"op":"entity.create","entity_id":"folder","type_id":TYPE_CONTAINER,"parent_id":CANVAS_CONTENT_ID,"order_key":"a",
          "payload":{"kind":"folder","system":"surface_content","surface_id":"s"}},
        {"op":"entity.create","entity_id":"s","type_id":TYPE_CONTAINER,"parent_id":SURFACES_ID,"order_key":"a",
          "payload":{"kind":"surface","layout":{"mode":"free"},"content_folder_id":"folder","config":{"params":{
            "definitions":[{"id":"session","title":"场次","type":"number","options":[1,2],"default":1}],"defaults":{"session":2}}}}},
        {"op":"entity.create","entity_id":"sessions","type_id":TYPE_TABLE,"parent_id":DATA_ID,"order_key":"b",
          "payload":{"fields":[{"field_id":"session","type":"number","name":"场次"},{"field_id":"owner","type":"person","name":"成员"}]}},
        {"op":"table.insert_records","source_id":"sessions","records":[
          {"record_id":"a1","values":{"session":1,"owner":"alice"}},
          {"record_id":"a2","values":{"session":2,"owner":"alice"}},
          {"record_id":"b2","values":{"session":2,"owner":"bob"}}]},
        {"op":"entity.create","entity_id":"v","type_id":TYPE_CELL,"parent_id":"s","order_key":"a","placement":{"x":0,"y":0,"w":320,"h":200},
          "payload":{"view":{"type":"table"},"source_ref":{"entity_id":"sessions"},"filter":{"op":"and","args":[
            {"op":"cmp","field_id":"session","operator":"eq","value":{"$param":"session"}},
            {"op":"cmp","field_id":"owner","operator":"eq","value":{"$viewer":true}}
          ]}}}
    ]));
    ws
}

fn page(ws: &MemWorkspace, who: &str, s: Value) -> Value {
    common::memquery::read(&ws.store, who, "sessions", Some(&s)).unwrap()["content"].clone()
}

#[test]
fn session_and_person_are_bound_before_paging() {
    let ws = sessions();
    let view = json!({"kind":"table_view","cell_id":"v"});
    let alice = page(&ws, "alice", view.clone());
    assert_eq!(alice["params"], json!({"session":2,"$viewer":"alice"}));
    assert_eq!(alice["rows"][0]["record_id"], "a2");
    let bob = page(&ws, "bob", view.clone());
    assert_eq!(bob["rows"][0]["record_id"], "b2");
    let first = page(&ws, "alice", json!({"kind":"table_view","cell_id":"v","params":{"session":1}}));
    assert_eq!(first["rows"][0]["record_id"], "a1");
    let mut all = json!({"kind":"table_view","cell_id":"v","params":{"session":null},"limit":1});
    let first = page(&ws, "alice", all.clone());
    assert_eq!(first["total"], 2);
    all["cursor"] = first["next_cursor"].clone();
    let second = page(&ws, "alice", all);
    assert_ne!(first["rows"], second["rows"]);
    assert_eq!(second["rows"][0]["values"]["owner"], "alice");
    let extra = page(
        &ws,
        "bob",
        json!({"kind":"table_query","surface_id":"s","filter":{"op":"cmp","field_id":"session","operator":"eq","value":{"$param":"session"}}}),
    );
    assert_eq!(extra["total"], 2);
}

#[test]
fn a_person_choice_never_replaces_the_authenticated_viewer() {
    let mut ws = sessions();
    ws.ok(
        json!([{"op":"entity.set_props","entity_id":"s","key":"config","props":{"params":{"definitions":[
            {"id":"session","type":"number","default":2},
            {"id":"member","type":"person","default":{"$viewer":true},"from":{"table":"sessions","field":"owner"}}
        ]}}}]),
    );
    let filter = json!({"op":"cmp","field_id":"owner","operator":"eq","value":{"$param":"member"}});
    let query = json!({"kind":"table_query","surface_id":"s","filter":filter});
    let default = page(&ws, "alice", query.clone());
    assert_eq!(default["total"], 2);
    let explicit = page(
        &ws,
        "alice",
        json!({"kind":"table_view","cell_id":"v","filter":filter,"params":{"member":"bob"}}),
    );
    assert_eq!(explicit["total"], 0);
    assert_eq!(explicit["params"]["member"], "bob");
    assert_eq!(explicit["params"]["$viewer"], "alice");
    for value in [json!({"$viewer":true}), json!({"$param":"member"}), json!({"$param":"gone"})] {
        let fail = ws.fail(
            json!([{"op":"entity.create","entity_id":"bad","type_id":TYPE_CELL,"parent_id":"s","order_key":"z",
            "placement":{"x":0,"y":0,"w":200,"h":210},"payload":{"view":{"type":"table"},"source_ref":{"entity_id":"sessions"},
            "filter":{"op":"cmp","field_id":"session","operator":"eq","value":value}}}]),
        );
        assert!(fail.to_string().contains("VIEW_BROKEN"), "{fail}");
    }
}

#[test]
fn conditional_filters_include_shared_sessions_and_refuse_malformed_controls() {
    let mut ws = sessions();
    let defs = aiworkspace_core::params::definitions;
    assert!(defs(&json!({"definitions":[{"id":"x","type":"number","expose":"true"}]})).is_err());
    assert!(defs(&json!({"definitions":[{"id":"x","type":"date","empty_value":"-", "all_value":"-"}]})).is_err());
    ws.ok(json!([{"op":"entity.set_props","entity_id":"s","key":"config","props":{"params":{"definitions":[
        {"id":"session","type":"number","default":2,"expose":true,"all_value":"both","empty_value":"unknown"},
        {"id":"speaker","type":"person","expose":true}
    ]}}}]));
    let mut q = json!({"kind":"table_query","surface_id":"s","filter":{"op":"or","when":{"$param":"speaker"},"args":[
        {"op":"cmp","field_id":"owner","operator":"eq","value":{"$param":"speaker"}},
        {"op":"cmp","field_id":"session","operator":"eq","value":1}
    ]}});
    assert_eq!(page(&ws, "alice", q.clone())["total"], 3);
    q["params"] = json!({"speaker":"bob"});
    assert_eq!(page(&ws, "alice", q.clone())["total"], 2);
    q["filter"]["when"] = json!({"$param":"gone"});
    assert!(common::memquery::read(&ws.store, "alice", "sessions", Some(&q)).is_err());
    for (key, count) in [("both", 2), ("unknown", 0)] {
        let view = json!({"kind":"table_view","cell_id":"v","params":{"session":key}});
        assert_eq!(page(&ws, "alice", view)["total"], count);
    }
}

#[test]
fn reference_token_filter_uses_the_declared_target_and_keeps_empty_matches() {
    let mut ws = sessions();
    ws.ok(json!([
        {"op":"entity.set_props","entity_id":"s","key":"config","props":{"params":{"definitions":[
            {"id":"session","type":"number","default":2},{"id":"track","type":"text","expose":true}
        ]}}},
        {"op":"entity.create","entity_id":"rooms","type_id":TYPE_TABLE,"parent_id":DATA_ID,"order_key":"c","payload":{"fields":[
            {"field_id":"tracks","name":"Tracks","type":"text"}
        ]}},
        {"op":"table.insert_records","source_id":"rooms","records":[{"record_id":"north","values":{"tracks":"tech,art"}}]},
        {"op":"entity.create","entity_id":"talks","type_id":TYPE_TABLE,"parent_id":DATA_ID,"order_key":"d","payload":{"fields":[
            {"field_id":"room","name":"Room","type":"object_ref","ref_purpose":"record","ref_table":"rooms"}
        ]}},
        {"op":"table.insert_records","source_id":"talks","records":[{"record_id":"opening","values":{"room":"north"}}]}
    ]));
    let mut q = json!({"kind":"table_query","surface_id":"s","filter":{"op":"cmp","field_id":"room","operator":"in","value":{"$param":"track","lookup_tokens":"tracks"}}});
    let query = |q: &Value| common::memquery::read(&ws.store, "alice", "talks", Some(q));
    for (key, count) in [("art", 1), ("te", 0), ("empty", 0)] {
        q["params"] = json!({"track":key});
        assert_eq!(query(&q).unwrap()["content"]["total"], count);
    }
    q["filter"]["value"]["lookup_tokens"] = json!("gone");
    q["params"] = json!({});
    assert!(query(&q).is_err());
}

#[test]
fn removed_or_invalid_parameters_never_open_a_view() {
    let mut ws = sessions();
    let view = json!({"kind":"table_view","cell_id":"v"});
    for bad in [json!({"session":3}), json!({"session":"1"}), json!({"$viewer":"bob"})] {
        let mut s = view.clone();
        s["params"] = bad;
        assert!(common::memquery::read(&ws.store, "alice", "sessions", Some(&s)).is_err());
    }
    let version = || json!({"entity_id":"sessions","selector":view});
    let before = resolve_cell(&ws.store, &version()).unwrap();
    ws.ok(json!([{"op":"entity.set_props","entity_id":"s","key":"config","props":{"params":{"definitions":[]}}}]));
    assert_ne!(before, resolve_cell(&ws.store, &version()).unwrap());
    assert!(common::memquery::read(&ws.store, "alice", "sessions", Some(&view)).is_err());
}

