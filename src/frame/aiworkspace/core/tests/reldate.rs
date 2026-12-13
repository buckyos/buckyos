//! Relative dates and times (待办与日历 TODO R1–R5, T2–T4, C3): the values a table with a base date takes, the base date
//! as each reader has it, conditions and sorts over them; `person` fields (基础控件 TODO B6) and the looks of an option
//! (B22) the to-do control stands on.

use aiworkspace_core::access::{Access, Cap, CapSet};
use aiworkspace_core::filter::{run_query, QuerySpec};
use aiworkspace_core::model::*;
use aiworkspace_core::reldate::{self, Base};
use aiworkspace_core::testkit::MemWorkspace;
use aiworkspace_core::value::record_reference;
use serde_json::{json, Value};

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

fn sub(v: &Value) -> &str {
    v["errors"][0]["sub_code"].as_str().unwrap_or("")
}

fn detail(v: &Value) -> String {
    v["errors"][0]["detail"].as_str().unwrap_or("").to_string()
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

fn calendar_fields() -> Value {
    json!([
        { "field_id": "title", "name": "Title", "type": "text", "required": true },
        { "field_id": "all_day", "name": "All day", "type": "boolean", "nullable": true },
        { "field_id": "start", "name": "Start", "type": "datetime", "nullable": true },
        { "field_id": "end", "name": "End", "type": "datetime", "nullable": true },
        { "field_id": "start_date", "name": "Start date", "type": "date", "nullable": true },
        { "field_id": "end_date", "name": "End date", "type": "date", "nullable": true },
        { "field_id": "status", "name": "Status", "type": "select", "nullable": true, "options": [
            { "option_id": "confirmed", "label": "Confirmed" }, { "option_id": "tentative", "label": "Tentative" }, { "option_id": "cancelled", "label": "Cancelled" }] },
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
fn only_a_table_with_a_base_date_takes_relative_values() {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([table("plain", None, todo_fields(), None)]));
    let f = ws.fail(json!([insert("plain", "r1", json!({ "title": "x", "status": "todo", "due": "D1" }))]));
    assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");
    assert!(detail(&f).contains("base date"), "{f}");
    let f = ws.fail(json!([insert("plain", "r1", json!({ "title": "x", "status": "todo", "at": "D0T09:15" }))]));
    assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");

    let mut ws = prep(None);
    // canonical forms only; a zero offset is written `Z`
    ws.ok(json!([insert("prep", "fly", json!({ "title": "订机票", "status": "todo", "due": "D-3", "at": "D0T09:15+00:00" }))]));
    assert_eq!((value(&ws, "prep", "fly", "due"), value(&ws, "prep", "fly", "at")), (json!("D-3"), json!("D0T09:15Z")));
    ws.ok(json!([set(&ws, "prep", "fly", "at", json!("D1T06:10+08:00"))]));
    for bad in ["-3", "D+2", "d-3", "D01", "D1000", "D-0", "D0T09:15", "3 days"] {
        let f = ws.fail(json!([set(&ws, "prep", "fly", "due", json!(bad))]));
        assert_eq!(code(&f), "INVALID_SCHEMA", "{bad}: {f}");
    }
    for bad in ["D0 09:15", "D0T9:15", "D0T24:00", "D0", "D0T09:15:00"] {
        let f = ws.fail(json!([set(&ws, "prep", "fly", "at", json!(bad))]));
        assert_eq!(code(&f), "INVALID_SCHEMA", "{bad}: {f}");
    }
    // concrete values live in the same table and stay as they are
    ws.ok(json!([insert("prep", "pack", json!({ "title": "收行李", "status": "todo", "due": "2027-03-20", "at": "2027-03-20T09:00:00+08:00" }))]));
    assert_eq!(value(&ws, "prep", "pack", "at"), json!("2027-03-20T01:00:00.000Z"));
    // a field's default is a concrete value: the definition says nothing that depends on the table's base date
    let f = ws.fail(json!([{ "op": "table.add_field", "source_id": "prep", "field": { "field_id": "remind", "name": "Remind", "type": "date", "nullable": true, "default": "D-1" } }]));
    assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");
}

#[test]
fn the_base_date_is_written_on_the_table_or_refers_to_one_place() {
    let mut ws = MemWorkspace::new();
    for bad in [
        json!("2027-03-24"),
        json!({ "date": "2027-02-30" }),
        json!({ "date": "D1" }),
        json!({ "date": "2027-03-24", "ref": { "entity_id": "trip", "selector": { "kind": "table_cell", "record_id": "r", "field_id": "f" } } }),
        json!({ "ref": { "entity_id": "trip" } }),
        json!({ "ref": { "entity_id": "trip", "selector": { "kind": "table_record", "record_id": "r" } } }),
        json!({ "ref": { "entity_id": "trip", "selector": { "kind": "entity_prop", "key": "payload", "name": "x" } } }),
        json!({ "ref": { "workspace_id": "ws_2611abcd", "entity_id": "trip", "selector": { "kind": "table_cell", "record_id": "r", "field_id": "f" } } }),
        json!({ "date": null, "tz": "Tokyo time" }),
        json!({ "date": null, "name": "" }),
        json!({ "date": null, "kind": "x" }),
    ] {
        let f = ws.fail(json!([table("t", None, todo_fields(), Some(bad.clone()))]));
        assert_eq!(code(&f), "INVALID_SCHEMA", "{bad}: {f}");
    }
    // written on the table: `date` may be empty (not set yet)
    ws.ok(json!([table("a", None, todo_fields(), Some(json!({ "date": null, "name": "出发日", "tz": "Asia/Tokyo" })))]));
    let base = reldate::resolve_base(&ws.store, None, &ws.store.entities["a"]).unwrap().unwrap();
    assert_eq!((base.day, base.tz.as_deref()), (None, Some("Asia/Tokyo")));
    ws.ok(json!([set_key(&ws, "a", "base_date", Some(json!({ "date": "2027-03-24", "name": "出发日" })))]));
    assert_eq!(reldate::resolve_base(&ws.store, None, &ws.store.entities["a"]).unwrap().unwrap().date().as_deref(), Some("2027-03-24"));
    // a table without the declaration has none
    ws.ok(json!([table("none", None, todo_fields(), None)]));
    assert!(reldate::resolve_base(&ws.store, None, &ws.store.entities["none"]).unwrap().is_none());
    // changing it takes `structure`
    let editor = Access::granted("bob", CapSet(Cap::Read as u16 | Cap::Update as u16 | Cap::Append as u16), []);
    let env = ws.env("bob", "human", None, false);
    let req = MemWorkspace::request(json!([set_key(&ws, "a", "base_date", Some(json!({ "date": "2027-03-26" })))]));
    assert_eq!(code(&ws.commit_with(&editor, &env, &req).unwrap_err().to_json()), "PERMISSION_DENIED");

    // a reference: one cell of the trip's summary record, shared by two tables
    let cell = json!({ "entity_id": "trip", "selector": { "kind": "table_cell", "record_id": "summary", "field_id": "depart" } });
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "trip", "type_id": TYPE_TABLE, "parent_id": "data", "order_key": "trip",
          "payload": { "fields": [{ "field_id": "name", "name": "Name", "type": "text" }, { "field_id": "depart", "name": "出发日", "type": "date", "nullable": true }, { "field_id": "note", "name": "Note", "type": "text", "nullable": true }] } },
        insert("trip", "summary", json!({ "name": "京都" })),
        table("prep", Some("buckyos.todo@1"), todo_fields(), Some(json!({ "ref": cell }))),
        table("cal", Some("buckyos.calendar@1"), calendar_fields(), Some(json!({ "ref": cell, "tz": "Asia/Tokyo" }))),
    ]));
    let base = |ws: &MemWorkspace, id: &str, access: Option<&Access>| reldate::resolve_base(&ws.store, access, &ws.store.entities[id]).unwrap().unwrap();
    assert_eq!(base(&ws, "prep", None), Base::default(), "the cell is empty: unknown");
    assert_eq!(reldate::base_name(&ws.store, None, &ws.store.entities["prep"]).unwrap().as_deref(), Some("出发日"), "the referenced field's name");
    // setting the base date is writing that one cell: no record of the tables moves
    ws.ok(json!([insert("prep", "fly", json!({ "title": "订机票", "status": "todo", "due": "D-3" }))]));
    let before = ws.store.records[&("prep".into(), "fly".into())].rev;
    let seq = ws.ok(json!([set(&ws, "trip", "summary", "depart", json!("2027-03-24"))]));
    assert_eq!(base(&ws, "prep", None).date().as_deref(), Some("2027-03-24"));
    assert_eq!(base(&ws, "cal", None), Base { day: reldate::day_of("2027-03-24"), tz: Some("Asia/Tokyo".into()) });
    assert_eq!(reldate::resolve_date("D-3", &base(&ws, "prep", None)).as_deref(), Some("2027-03-21"));
    ws.ok(json!([set(&ws, "trip", "summary", "depart", json!("2027-03-26"))]));
    assert_eq!(reldate::resolve_date("D-3", &base(&ws, "prep", None)).as_deref(), Some("2027-03-23"));
    assert_eq!(ws.store.records[&("prep".into(), "fly".into())].rev, before);
    ws.undo(seq + 1).ok().unwrap();
    assert_eq!(base(&ws, "prep", None).date().as_deref(), Some("2027-03-24"), "undone");
    // a member who cannot read the summary table has no base date, and no error
    let carol = Access::granted("carol", CapSet::NONE, [("prep".to_string(), CapSet(Cap::Read as u16))]);
    assert_eq!(base(&ws, "prep", Some(&carol)), Base::default());
    assert_eq!(reldate::base_name(&ws.store, Some(&carol), &ws.store.entities["prep"]).unwrap(), None);
    // what the reference finds has to be a concrete date: text, a deleted record, a missing field are all unknown
    ws.ok(json!([set_key(&ws, "prep", "base_date", Some(json!({ "ref": { "entity_id": "trip", "selector": { "kind": "table_cell", "record_id": "summary", "field_id": "name" } } })))]));
    assert_eq!(base(&ws, "prep", None), Base::default());
    ws.ok(json!([set_key(&ws, "prep", "base_date", Some(json!({ "ref": { "entity_id": "trip", "selector": { "kind": "table_cell", "record_id": "nobody", "field_id": "depart" } } })))]));
    assert_eq!(base(&ws, "prep", None), Base::default());
    ws.ok(json!([set_key(&ws, "prep", "base_date", Some(json!({ "ref": { "entity_id": "gone", "selector": { "kind": "table_cell", "record_id": "summary", "field_id": "depart" } } })))]));
    assert_eq!(base(&ws, "prep", None), Base::default(), "the target is not looked up when written");
    // a Block's config
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "s-content", "type_id": TYPE_CONTAINER, "parent_id": CANVAS_CONTENT_ID, "order_key": "a",
          "payload": { "kind": "folder", "system": "surface_content", "surface_id": "s" } },
        { "op": "entity.create", "entity_id": "s", "type_id": TYPE_CONTAINER, "parent_id": SURFACES_ID, "order_key": "a",
          "payload": { "kind": "surface", "layout": { "mode": "free" }, "content_folder_id": "s-content" } },
        { "op": "entity.create", "entity_id": "card", "type_id": TYPE_CELL, "parent_id": "s", "order_key": "c", "placement": { "x": 0, "y": 0, "w": 200, "h": 100 },
          "payload": { "view": { "type": "label" }, "config": { "text": "出发", "depart": "2028-02-27" } } },
        set_key(&ws, "prep", "base_date", Some(json!({ "ref": { "entity_id": "card", "selector": { "kind": "entity_prop", "key": "config", "name": "depart" } }, "name": "出发日" }))),
    ]));
    assert_eq!(reldate::resolve_date("D2", &base(&ws, "prep", None)).as_deref(), Some("2028-02-29"), "a leap year");
}

#[test]
fn the_base_date_stays_while_relative_values_do() {
    let mut ws = prep(Some("2027-03-24"));
    ws.ok(json!([
        insert("prep", "fly", json!({ "title": "订机票", "status": "todo", "due": "D-3" })),
        insert("prep", "pack", json!({ "title": "收行李", "status": "todo", "due": "2027-03-20" })),
    ]));
    let f = ws.fail(json!([set_key(&ws, "prep", "base_date", None)]));
    assert_eq!((code(&f), sub(&f)), ("INVALID_OPERATION", "BASE_DATE_IN_USE"), "{f}");
    assert_eq!(f["errors"][0]["data"]["record_ids"], json!(["fly"]));
    // one Commit: every relative value turned into what it computes to, then the declaration goes; one undo brings both back
    let seq = ws.ok(json!([set(&ws, "prep", "fly", "due", json!("2027-03-21")), set_key(&ws, "prep", "base_date", None)]));
    assert_eq!(value(&ws, "prep", "fly", "due"), json!("2027-03-21"));
    assert!(!reldate::has_base(&ws.store.entities["prep"]));
    ws.undo(seq).ok().unwrap();
    assert_eq!(value(&ws, "prep", "fly", "due"), json!("D-3"));
    assert!(reldate::has_base(&ws.store.entities["prep"]));
    // fixing one value is an ordinary write; it no longer follows the base date
    ws.ok(json!([set(&ws, "prep", "fly", "due", json!("2027-03-21"))]));
    ws.ok(json!([set_key(&ws, "prep", "base_date", Some(json!({ "date": "2027-03-26", "name": "出发日" })))]));
    assert_eq!(value(&ws, "prep", "fly", "due"), json!("2027-03-21"));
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
    // the reader's own base date (what a replica was given) decides
    let own = QuerySpec { base: Some(Base::known("2027-03-24")), filter: cmp("due", "lte", json!("D-3")), ..Default::default() };
    assert_eq!(ids(&ws, "prep", own), ["a", "d", "f"]);

    // a relative operand on a table without a base date compiles, and matches nothing
    ws.ok(json!([table("plain", None, todo_fields(), None), insert("plain", "p", json!({ "title": "p", "status": "todo", "due": "2027-03-01" }))]));
    assert!(ids(&ws, "plain", QuerySpec { filter: cmp("due", "lte", json!("D5")), ..Default::default() }).is_empty());
    assert!(ids(&ws, "plain", QuerySpec { filter: cmp("due", "ne", json!("D5")), ..Default::default() }).is_empty());
}

#[test]
fn a_calendar_event_is_relative_as_a_whole() {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([table("cal", Some("buckyos.calendar@1"), calendar_fields(), Some(json!({ "date": null, "name": "出发日" })))]));
    ws.ok(json!([
        insert("cal", "stay", json!({ "title": "住宿", "all_day": true, "start_date": "D3", "end_date": "D5" })),
        insert("cal", "meet", json!({ "title": "集合", "start": "D0T09:15", "end": "D0T10:00" })),
        // each end in its own offset: 22:30 in Tokyo to 06:10 the next morning in Shanghai
        insert("cal", "night", json!({ "title": "夜间航班", "start": "D0T22:30+09:00", "end": "D1T06:10+08:00" })),
        insert("cal", "fixed", json!({ "title": "已出票", "start": "2027-03-24T09:00:00+09:00", "end": "2027-03-24T10:00:00+09:00" })),
    ]));
    for (bad, why) in [
        (json!({ "title": "x", "all_day": true, "start_date": "D3", "end_date": "2027-03-29" }), "both relative"),
        (json!({ "title": "x", "all_day": true, "start_date": "2027-03-27", "end_date": "D5" }), "both relative"),
        (json!({ "title": "x", "start": "D0T09:15", "end": "2027-03-24T10:00:00Z" }), "both relative"),
        (json!({ "title": "x", "all_day": true, "start_date": "D5", "end_date": "D3" }), "before"),
        (json!({ "title": "x", "start": "D0T10:00", "end": "D0T09:15" }), "before"),
        (json!({ "title": "x", "start": "D1T06:10+08:00", "end": "D0T22:30+09:00" }), "before"),
        (json!({ "title": "x", "start": "D0T09:15", "end": "D0T10:00", "ext": { "rrule": "FREQ=DAILY;COUNT=3" } }), "concrete"),
    ] {
        let f = ws.fail(json!([insert("cal", "bad", bad.clone())]));
        assert_eq!(code(&f), "INVALID_SCHEMA", "{bad}: {f}");
        assert!(detail(&f).contains(why), "{bad}: {f}");
    }
    // a series starts at a concrete moment
    ws.ok(json!([insert("cal", "daily", json!({ "title": "晨会", "start": "2027-03-24T09:00:00+09:00", "end": "2027-03-24T09:30:00+09:00", "ext": { "rrule": "FREQ=DAILY;COUNT=3" } }))]));
    // the arrival keeps its own day: the two ends are computed separately
    let base = Base::known("2027-03-24");
    let rel = reldate::RelCtx { base: &base, zones: &reldate::UtcZones };
    assert_eq!(reldate::resolve_text(aiworkspace_core::value::FieldType::Datetime, "D0T22:30+09:00", &rel).as_deref(), Some("2027-03-24T13:30:00.000Z"));
    assert_eq!(reldate::resolve_text(aiworkspace_core::value::FieldType::Datetime, "D1T06:10+08:00", &rel).as_deref(), Some("2027-03-24T22:10:00.000Z"));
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

#[test]
fn an_option_carries_its_colour_and_icon() {
    let mut ws = MemWorkspace::new();
    let fields = |options: Value| json!([{ "field_id": "title", "name": "Title", "type": "text" }, { "field_id": "status", "name": "Status", "type": "select", "options": options }]);
    for bad in [
        json!([{ "option_id": "done", "label": "Done", "color": "green!" }]),
        json!([{ "option_id": "done", "label": "Done", "color": "#12345" }]),
        json!([{ "option_id": "done", "label": "Done", "color": "#12345G" }]),
        json!([{ "option_id": "done", "label": "Done", "icon": "Check Mark" }]),
        json!([{ "option_id": "done", "label": "Done", "icon": { "entity_id": "pic", "size": 2 } }]),
        json!([{ "option_id": "done", "label": "Done", "style": "strike" }]),
    ] {
        let f = ws.fail(json!([table("t", None, fields(bad.clone()), None)]));
        assert_eq!(code(&f), "INVALID_SCHEMA", "{bad}: {f}");
    }
    ws.ok(json!([table("t", None, fields(json!([
        { "option_id": "todo", "label": "To do" },
        { "option_id": "done", "label": "已预订", "color": "#2e9d5b", "icon": "check" },
        { "option_id": "skipped", "label": "不适用", "color": "muted", "icon": { "entity_id": "pic" } },
    ])), None)]));
    let option = |ws: &MemWorkspace, id: &str| -> Value {
        let def = ws.store.fields[&("t".to_string(), "status".to_string())].def.to_value();
        def["options"].as_array().unwrap().iter().find(|o| o["option_id"] == id).cloned().unwrap()
    };
    assert_eq!(option(&ws, "done"), json!({ "option_id": "done", "label": "已预订", "color": "#2e9d5b", "icon": "check" }));
    assert_eq!(option(&ws, "todo"), json!({ "option_id": "todo", "label": "To do" }), "an option without looks is written as before");
    // `table.update_option` sets and removes them; the label stays when it is not given
    let rev = |ws: &MemWorkspace| ws.store.fields[&("t".to_string(), "status".to_string())].def_rev;
    ws.ok(json!([{ "op": "table.update_option", "source_id": "t", "field_id": "status", "option_id": "todo", "color": "accent", "icon": "half", "expect": { "rev": rev(&ws) } }]));
    assert_eq!(option(&ws, "todo"), json!({ "option_id": "todo", "label": "To do", "color": "accent", "icon": "half" }));
    let seq = ws.ok(json!([{ "op": "table.update_option", "source_id": "t", "field_id": "status", "option_id": "todo", "label": "待认领", "icon": null, "expect": { "rev": rev(&ws) } }]));
    assert_eq!(option(&ws, "todo"), json!({ "option_id": "todo", "label": "待认领", "color": "accent" }));
    // undo gives the label and the icon back
    ws.undo(seq).ok().unwrap();
    assert_eq!(option(&ws, "todo"), json!({ "option_id": "todo", "label": "To do", "color": "accent", "icon": "half" }));
    let f = ws.fail(json!([{ "op": "table.update_option", "source_id": "t", "field_id": "status", "option_id": "todo", "color": "rgb(1,2,3)", "expect": { "rev": rev(&ws) } }]));
    assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");
    // an added option brings its looks
    ws.ok(json!([{ "op": "table.add_option", "source_id": "t", "field_id": "status", "option": { "option_id": "compared", "label": "已比价", "color": "#b26a00", "icon": "flag" }, "expect": { "rev": rev(&ws) } }]));
    assert_eq!(option(&ws, "compared")["icon"], "flag");
    assert_eq!(option(&ws, "compared")["icon"], "flag");
}

fn body_text(ws: &MemWorkspace, id: &str, who: &Access) -> String {
    aiworkspace_core::body::read_body(&ws.store, who, &ws.store.entities[id], &json!({}), None).unwrap()["text"].as_str().unwrap().to_string()
}

#[test]
fn the_text_of_a_table_gives_a_relative_value_with_what_it_computes_to() {
    let mut ws = MemWorkspace::new();
    let fields = json!([
        { "field_id": "title", "name": "Title", "type": "text", "required": true },
        { "field_id": "due", "name": "Due", "type": "date", "nullable": true },
        { "field_id": "at", "name": "At", "type": "datetime", "nullable": true }
    ]);
    ws.ok(json!([table("plan", None, fields, Some(json!({ "date": "2027-03-24", "tz": "Asia/Tokyo" })))]));
    ws.ok(json!([
        insert("plan", "a", json!({ "title": "Visa", "due": "D-3", "at": "D0T09:15" })),
        insert("plan", "b", json!({ "title": "Flight", "due": "2027-03-01", "at": "D1T06:10+08:00" })),
        insert("plan", "c", json!({ "title": "Call", "at": "D-1T23:59Z" })),
    ]));
    let alice = Access::full("alice");
    // the day counted from the base date, the clock as written: in the base date's zone unless it has its own offset
    assert_eq!(
        body_text(&ws, "plan", &alice),
        "_id,Title,Due,At\na,Visa,D-3 (2027-03-21),D0T09:15 (2027-03-24T09:15 Asia/Tokyo)\nb,Flight,2027-03-01,D1T06:10+08:00 (2027-03-25T06:10+08:00)\nc,Call,,D-1T23:59Z (2027-03-23T23:59Z)"
    );
    // moving the base date moves the text, and the etag with it
    let tag = aiworkspace_core::body::etag(&ws.store, &alice, &ws.store.entities["plan"], None).unwrap();
    ws.ok(json!([set_key(&ws, "plan", "base_date", Some(json!({ "date": "2027-04-01" })))]));
    assert_ne!(aiworkspace_core::body::etag(&ws.store, &alice, &ws.store.entities["plan"], None).unwrap(), tag);
    // no zone on the base date: the clock is every reader's own
    assert!(body_text(&ws, "plan", &alice).contains("a,Visa,D-3 (2027-03-29),D0T09:15 (2027-04-01T09:15)\n"), "{}", body_text(&ws, "plan", &alice));
    // an unknown base date: the values read as written
    ws.ok(json!([set_key(&ws, "plan", "base_date", Some(json!({ "date": null })))]));
    assert_eq!(body_text(&ws, "plan", &alice), "_id,Title,Due,At\na,Visa,D-3,D0T09:15\nb,Flight,2027-03-01,D1T06:10+08:00\nc,Call,,D-1T23:59Z");
    // a base date kept elsewhere: the text follows that place
    ws.ok(json!([table("trip", None, json!([{ "field_id": "title", "name": "Title", "type": "text" }, { "field_id": "depart", "name": "Depart", "type": "date", "nullable": true }]), None)]));
    ws.ok(json!([insert("trip", "kyoto", json!({ "title": "Kyoto", "depart": "2027-05-10" }))]));
    ws.ok(json!([set_key(&ws, "plan", "base_date", Some(json!({ "ref": { "entity_id": "trip", "selector": { "kind": "table_cell", "record_id": "kyoto", "field_id": "depart" } } })))]));
    assert!(body_text(&ws, "plan", &alice).contains("a,Visa,D-3 (2027-05-07),D0T09:15 (2027-05-10T09:15)\n"));
    let tag = aiworkspace_core::body::etag(&ws.store, &alice, &ws.store.entities["plan"], None).unwrap();
    ws.ok(json!([set(&ws, "trip", "kyoto", "depart", json!("2027-05-11"))]));
    assert_ne!(aiworkspace_core::body::etag(&ws.store, &alice, &ws.store.entities["plan"], None).unwrap(), tag);
    assert!(body_text(&ws, "plan", &alice).contains("a,Visa,D-3 (2027-05-08),"));
}
