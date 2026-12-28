//! Relative dates and times (待办与日历 TODO R1–R5, T2–T4, C3): the values a table with a base date takes, the base date
//! as each reader has it, conditions and sorts over them; `person` fields (基础控件 TODO B6) and the looks of an option
//! (B22) the to-do control stands on.

mod common;
use common::memquery::{run_query, QuerySpec};
use aiworkspace_core::model::*;
use aiworkspace_core::testkit::MemWorkspace;
use aiworkspace_core::value::record_reference;
use serde_json::{json, Value};

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}



fn todo_fields() -> Value {
    json!([
        { "field_id": "title", "name": "Title", "type": "text", "required": true },
        { "field_id": "status", "name": "Status", "type": "select", "required": true, "options": [
            { "option_id": "todo", "label": "To do" }, { "option_id": "doing", "label": "Doing" }, { "option_id": "done", "label": "Done" }] },
        { "field_id": "due", "name": "Due", "type": "date", "nullable": true },
        { "field_id": "at", "name": "At", "type": "datetime", "nullable": true },
        { "field_id": "order", "name": "Order", "type": "text", "nullable": true },
        { "field_id": "done_at", "name": "Done at", "type": "datetime", "nullable": true },
        { "field_id": "ext", "name": "Ext", "type": "json", "nullable": true }
    ])
}


fn table(id: &str, schema: Option<&str>, fields: Value, base: Option<Value>) -> Value {
    let mut payload = json!({ "title_field_id": "title", "fields": fields });
    if let Some(b) = base {
        payload["base_date"] = b;
    }
    let mut op = json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_TABLE, "parent_id": "data", "order_key": id, "payload": payload });
    if let Some(s) = schema {
        op["schema_id"] = json!(s);
    }
    op
}

fn insert(source: &str, id: &str, values: Value) -> Value {
    json!({ "op": "table.insert_records", "source_id": source, "records": [{ "record_id": id, "values": values }] })
}

fn set(ws: &MemWorkspace, source: &str, record: &str, field: &str, value: Value) -> Value {
    let rev = ws.store.records[&(source.to_string(), record.to_string())].value_rev(field);
    json!({ "op": "table.set_values", "source_id": source, "values": [{ "record_id": record, "field_id": field, "value": value, "expect": { "rev": rev } }] })
}

fn value(ws: &MemWorkspace, source: &str, record: &str, field: &str) -> Value {
    ws.store.records[&(source.to_string(), record.to_string())].values.get(field).cloned().unwrap_or(Value::Null)
}

fn set_key(ws: &MemWorkspace, id: &str, key: &str, value: Option<Value>) -> Value {
    let rev = ws.store.entities[id].key_rev(key);
    match value {
        Some(v) => json!({ "op": "entity.set_keys", "entity_id": id, "keys": [{ "key": key, "value": v, "expect": { "rev": rev } }] }),
        None => json!({ "op": "entity.unset_keys", "entity_id": id, "keys": [{ "key": key, "expect": { "rev": rev } }] }),
    }
}

fn ids(ws: &MemWorkspace, source: &str, spec: QuerySpec) -> Vec<String> {
    let out = run_query(&ws.store, &ws.store.entities[source], &QuerySpec { limit: 1000, ..spec }).unwrap();
    out["rows"].as_array().unwrap().iter().map(|r| r["record_id"].as_str().unwrap().to_string()).collect()
}

fn cmp(field: &str, operator: &str, value: Value) -> Option<Value> {
    Some(json!({ "op": "cmp", "field_id": field, "operator": operator, "value": value }))
}

/// A to-do table `prep` whose base date is written on it.
fn prep(date: Option<&str>) -> MemWorkspace {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([table("prep", Some("buckyos.todo@1"), todo_fields(), Some(json!({ "date": date, "name": "出发日" })))]));
    ws
}

#[test]
fn conditions_and_sorts_follow_the_computed_dates() {
    let mut ws = prep(Some("2027-03-24"));
    ws.ok(json!([{ "op": "table.insert_records", "source_id": "prep", "records": [
        { "record_id": "a", "values": { "title": "a", "status": "todo", "due": "D-3" } },
        { "record_id": "b", "values": { "title": "b", "status": "todo", "due": "2027-03-22" } },
        { "record_id": "c", "values": { "title": "c", "status": "todo", "due": "D0", "at": "D0T09:15" } },
        { "record_id": "d", "values": { "title": "d", "status": "todo", "due": "2027-03-10", "at": "2027-03-24T08:00:00Z" } },
        { "record_id": "e", "values": { "title": "e", "status": "todo" } },
        { "record_id": "f", "values": { "title": "f", "status": "todo", "due": "D-10", "at": "D-1T23:00+09:00" } },
    ] }]));
    let due = |ws: &MemWorkspace, op: &str, v: Value| ids(ws, "prep", QuerySpec { filter: cmp("due", op, v), ..Default::default() });
    // a known base date: every value is its computed date, whichever way it is written, on either side
    assert_eq!(due(&ws, "lte", json!("D-3")), ["a", "d", "f"]);
    assert_eq!(due(&ws, "lte", json!("2027-03-21")), ["a", "d", "f"]);
    assert_eq!(due(&ws, "eq", json!("2027-03-21")), ["a"]);
    assert_eq!(due(&ws, "eq", json!("D-2")), ["b"]);
    assert_eq!(due(&ws, "ne", json!("D-2")), ["a", "c", "d", "f"], "an empty cell is not `ne`");
    assert_eq!(due(&ws, "in", json!(["D0", "2027-03-14"])), ["c", "f"]);
    assert_eq!(due(&ws, "gt", json!("D-3")), ["b", "c"]);
    let sorted = |ws: &MemWorkspace, field: &str, dir: &str| ids(ws, "prep", QuerySpec { sorts: vec![json!({ "field_id": field, "direction": dir })], ..Default::default() });
    assert_eq!(sorted(&ws, "due", "asc"), ["d", "f", "a", "b", "c", "e"]);
    assert_eq!(sorted(&ws, "due", "desc"), ["c", "b", "a", "f", "d", "e"]);
    // times: UTC for a reader without a zone
    assert_eq!(ids(&ws, "prep", QuerySpec { filter: cmp("at", "gt", json!("2027-03-24T08:30:00Z")), ..Default::default() }), ["c"]);
    assert_eq!(sorted(&ws, "at", "asc"), ["f", "d", "c", "a", "b", "e"]);
    // groups are the computed dates
    let groups = run_query(&ws.store, &ws.store.entities["prep"], &QuerySpec { limit: 100, group: Some("due".into()), ..Default::default() }).unwrap();
    let keys: Vec<&str> = groups["groups"].as_array().unwrap().iter().filter_map(|g| g["key"].as_str()).collect();
    assert!(keys.contains(&"2027-03-21") && keys.contains(&"2027-03-24") && !keys.iter().any(|k| k.starts_with('D')), "{groups}");

    // an unknown base date: relative values compare among themselves, concrete ones among themselves, never across
    ws.ok(json!([set_key(&ws, "prep", "base_date", Some(json!({ "date": null, "name": "出发日" })))]));
    assert_eq!(due(&ws, "lte", json!("D-3")), ["a", "f"]);
    assert_eq!(due(&ws, "lte", json!("2027-03-22")), ["b", "d"]);
    assert_eq!(due(&ws, "eq", json!("D-3")), ["a"]);
    assert_eq!(due(&ws, "ne", json!("D-3")), ["c", "f"], "a concrete date is neither equal nor unequal to a relative one");
    assert_eq!(due(&ws, "ne", json!("2027-03-22")), ["d"]);
    assert_eq!(due(&ws, "in", json!(["D0", "2027-03-10"])), ["c", "d"]);
    // relative values first, by day; then the concrete ones; empty cells last
    assert_eq!(sorted(&ws, "due", "asc"), ["f", "a", "c", "d", "b", "e"]);
    assert_eq!(sorted(&ws, "due", "desc"), ["b", "d", "c", "a", "f", "e"]);
    assert_eq!(sorted(&ws, "at", "asc"), ["f", "c", "d", "a", "b", "e"]);
    let groups = run_query(&ws.store, &ws.store.entities["prep"], &QuerySpec { limit: 100, group: Some("due".into()), ..Default::default() }).unwrap();
    let keys: Vec<&str> = groups["groups"].as_array().unwrap().iter().filter_map(|g| g["key"].as_str()).collect();
    assert!(keys.contains(&"D-3") && keys.contains(&"2027-03-22"), "{groups}");

    // a relative operand on a table without a base date compiles, and matches nothing
    ws.ok(json!([table("plain", None, todo_fields(), None), insert("plain", "p", json!({ "title": "p", "status": "todo", "due": "2027-03-01" }))]));
    assert!(ids(&ws, "plain", QuerySpec { filter: cmp("due", "lte", json!("D5")), ..Default::default() }).is_empty());
    assert!(ids(&ws, "plain", QuerySpec { filter: cmp("due", "ne", json!("D5")), ..Default::default() }).is_empty());
}

#[test]
fn a_todo_table_may_carry_a_parent_and_people() {
    let mut ws = MemWorkspace::new();
    // the optional standard fields have their standard shape when a table has them
    let with = |extra: Value| {
        let mut f = todo_fields();
        f.as_array_mut().unwrap().push(extra);
        f
    };
    for bad in [
        json!({ "field_id": "parent", "name": "Parent", "type": "text", "nullable": true }),
        json!({ "field_id": "parent", "name": "Parent", "type": "object_ref", "nullable": true }),
        json!({ "field_id": "parent", "name": "Parent", "type": "object_ref", "ref_purpose": "record", "ref_table": "elsewhere", "nullable": true }),
        json!({ "field_id": "assignee", "name": "Assignee", "type": "text", "nullable": true }),
    ] {
        let f = ws.fail(json!([table("todo", Some("buckyos.todo@1"), with(bad.clone()), None)]));
        assert!(matches!(code(&f), "INVALID_SCHEMA" | "REFERENCE_BROKEN"), "{bad}: {f}");
    }
    // an old table gets them later: the field and the declaration in one Commit
    ws.ok(json!([table("todo", Some("buckyos.todo@1"), todo_fields(), None)]));
    let f = ws.fail(json!([{ "op": "table.add_field", "source_id": "todo", "field": { "field_id": "assignee", "name": "Assignee", "type": "text", "nullable": true } }]));
    assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");
    ws.ok(json!([
        { "op": "table.add_field", "source_id": "todo", "field": { "field_id": "parent", "name": "Parent", "type": "object_ref", "ref_purpose": "record", "ref_table": "todo", "nullable": true } },
        set_key(&ws, "todo", "tree", Some(json!({ "parent_field": "parent", "order_field": "order" }))),
        { "op": "table.add_field", "source_id": "todo", "field": { "field_id": "assignee", "name": "Assignee", "type": "person", "multiple": true, "nullable": true } },
    ]));
    ws.ok(json!([
        insert("todo", "fly", json!({ "title": "买机票", "status": "todo" })),
        insert("todo", "compare", json!({ "title": "比较航班", "status": "todo", "parent": "fly", "assignee": ["did:bns:bob", "did:bns:carol", "did:bns:bob"] })),
        insert("todo", "pay", json!({ "title": "付款", "status": "done", "parent": "fly", "assignee": "did:bns:alice" })),
    ]));
    assert_eq!(value(&ws, "todo", "compare", "parent"), record_reference("todo", "fly"));
    assert_eq!(value(&ws, "todo", "compare", "assignee"), json!(["did:bns:bob", "did:bns:carol"]), "each person once, in the order given");
    assert_eq!(value(&ws, "todo", "pay", "assignee"), json!(["did:bns:alice"]));
    for bad in [json!(""), json!(7), json!(["a b"]), json!({ "id": "x" })] {
        let f = ws.fail(json!([set(&ws, "todo", "pay", "assignee", bad.clone())]));
        assert_eq!(code(&f), "INVALID_SCHEMA", "{bad}: {f}");
    }
    // a parent and its children close independently
    ws.ok(json!([set(&ws, "todo", "fly", "status", json!("done"))]));
    assert_eq!(value(&ws, "todo", "compare", "status"), json!("todo"));
    // people are read as a set
    let who = |ws: &MemWorkspace, op: &str, v: Value| ids(ws, "todo", QuerySpec { filter: cmp("assignee", op, v), ..Default::default() });
    assert_eq!(who(&ws, "eq", json!("did:bns:bob")), ["compare"]);
    assert_eq!(who(&ws, "ne", json!("did:bns:bob")), ["pay"], "an empty cell is not `ne`");
    assert_eq!(who(&ws, "in", json!(["did:bns:alice", "did:bns:carol"])), ["compare", "pay"]);
    assert_eq!(who(&ws, "has_all", json!(["did:bns:bob", "did:bns:carol"])), ["compare"]);
    assert_eq!(who(&ws, "has_any", json!(["did:bns:alice", "did:bns:dave"])), ["pay"]);
    assert_eq!(ids(&ws, "todo", QuerySpec { filter: Some(json!({ "op": "cmp", "field_id": "assignee", "operator": "is_empty" })), ..Default::default() }), ["fly"]);
    // a single-person field holds one id
    ws.ok(json!([{ "op": "table.add_field", "source_id": "todo", "field": { "field_id": "reviewer", "name": "Reviewer", "type": "person", "nullable": true } }]));
    ws.ok(json!([set(&ws, "todo", "fly", "reviewer", json!("did:bns:carol"))]));
    assert_eq!(value(&ws, "todo", "fly", "reviewer"), json!("did:bns:carol"));
    let f = ws.fail(json!([set(&ws, "todo", "fly", "reviewer", json!(["did:bns:carol"]))]));
    assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");
    // a to-do's due date and its parent's are not compared
    ws.ok(json!([set_key(&ws, "todo", "base_date", Some(json!({ "date": "2027-03-24" })))]));
    ws.ok(json!([set(&ws, "todo", "fly", "due", json!("D-9")), set(&ws, "todo", "compare", "due", json!("D-3"))]));
    // the optional fields may be deleted again (the declaration first), their types may not change
    let field = |ws: &MemWorkspace, id: &str| ws.store.fields[&("todo".to_string(), id.to_string())].def_rev;
    ws.ok(json!([{ "op": "table.delete_field", "source_id": "todo", "field_id": "reviewer", "expect": { "rev": field(&ws, "reviewer") } }]));
    ws.ok(json!([{ "op": "table.delete_field", "source_id": "todo", "field_id": "assignee", "expect": { "rev": field(&ws, "assignee") } }]));
}

