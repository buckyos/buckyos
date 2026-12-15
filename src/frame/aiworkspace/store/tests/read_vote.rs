//! The photo vote (控件机制 TODO §0.4, G20, G21): records owned by their submitter, `multi_select` `max_items`, and
//! `doc.query` groups that count each option of a list, ordered by count and cut to the first N.

mod common;
use common::memquery::{run_query, QuerySpec};
use aiworkspace_core::model::*;
use aiworkspace_core::testkit::MemWorkspace;
use serde_json::{json, Value};



fn photos() -> Value {
    json!((1..=8).map(|i| json!({ "option_id": format!("p{i}"), "label": format!("P{i}") })).collect::<Vec<_>>())
}








#[test]
fn groups_count_each_option_of_a_list_by_count() {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([{ "op": "entity.create", "entity_id": "votes", "type_id": TYPE_TABLE, "parent_id": "data", "order_key": "b",
        "payload": { "fields": [
            { "field_id": "picks", "name": "Picks", "type": "multi_select", "options": photos() },
            { "field_id": "ext", "name": "Ext", "type": "json", "nullable": true }] } }]));
    let rows = [json!({ "picks": ["p1", "p2"] }), json!({ "picks": ["p1"] }), json!({ "picks": [] }), json!({}), json!({ "picks": ["p2", "p3"] }), json!({ "picks": ["p1"] })];
    let records: Vec<Value> = rows.iter().enumerate().map(|(i, v)| json!({ "record_id": format!("r{i}"), "values": v })).collect();
    ws.ok(json!([{ "op": "table.insert_records", "source_id": "votes", "records": records }]));
    let src = ws.store.entities["votes"].clone();
    let groups = |params: Value| -> Result<Value, String> {
        let mut selector = params;
        selector["kind"] = json!("table_query");
        selector["limit"] = json!(1);
        common::memquery::read_table(&ws.store, "alice", &src, &selector).map(|r| r["groups"].clone()).map_err(|e| e.code.as_str().to_string())
    };
    let pairs = |g: Value| g.as_array().unwrap().iter().map(|x| (x["key"].as_str().unwrap().to_string(), x["count"].as_u64().unwrap())).collect::<Vec<_>>();
    let p = |k: &str, n: u64| (k.to_string(), n);
    // without ordering: by key, as before; empty and absent lists under ""
    assert_eq!(pairs(groups(json!({ "group": "picks" })).unwrap()), vec![p("", 2), p("p1", 3), p("p2", 2), p("p3", 1)]);
    // by count, ties by key; then the first N
    assert_eq!(pairs(groups(json!({ "group": "picks", "group_order": "count_desc" })).unwrap()), vec![p("p1", 3), p("", 2), p("p2", 2), p("p3", 1)]);
    assert_eq!(pairs(groups(json!({ "group": "picks", "group_order": "count_desc", "group_limit": 2 })).unwrap()), vec![p("p1", 3), p("", 2)]);
    assert_eq!(pairs(groups(json!({ "group": "picks", "group_limit": 1 })).unwrap()), vec![p("", 2)]);
    // a filter narrows what is counted
    let mut spec = QuerySpec { group: Some("picks".into()), group_by_count: true, group_limit: Some(3), limit: 1, ..Default::default() };
    spec.filter = Some(json!({ "op": "cmp", "field_id": "picks", "operator": "is_not_empty" }));
    let g = run_query(&ws.store, &src, &spec).unwrap()["groups"].clone();
    assert_eq!(pairs(g), vec![p("p1", 3), p("p2", 2), p("p3", 1)]);
    // parameters and group types
    assert_eq!(groups(json!({ "group": "picks", "group_order": "count_asc" })).unwrap_err(), "INVALID_OPERATION");
    assert_eq!(groups(json!({ "group": "picks", "group_limit": 0 })).unwrap_err(), "LIMIT_EXCEEDED");
    assert_eq!(groups(json!({ "group": "picks", "group_limit": 1001 })).unwrap_err(), "LIMIT_EXCEEDED");
    assert_eq!(groups(json!({ "group": "ext" })).unwrap_err(), "INVALID_OPERATION");
}
