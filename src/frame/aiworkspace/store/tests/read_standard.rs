//! The standard business tables (`schemas/standard-tables.md`, 控件机制 TODO G8–G10): the record rules judge each
//! record once on the final values of the Commit, the table keeps its standard fields, and replay runs none of it.

mod common;
use common::memquery::{run_query, QuerySpec};
use aiworkspace_core::model::*;
use aiworkspace_core::testkit::MemWorkspace;
use serde_json::{json, Value};

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

fn detail(v: &Value) -> String {
    v["errors"][0]["detail"].as_str().unwrap_or("").to_string()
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
        { "field_id": "ext", "name": "Ext", "type": "json", "nullable": true },
        { "field_id": "note", "name": "Note", "type": "text" }
    ])
}


fn table(id: &str, schema_id: &str, fields: Value) -> Value {
    json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_TABLE, "schema_id": schema_id, "parent_id": "data", "order_key": "b",
            "payload": { "title_field_id": "title", "fields": fields } })
}

fn insert(source: &str, id: &str, values: Value) -> Value {
    json!({ "op": "table.insert_records", "source_id": source, "records": [{ "record_id": id, "values": values }] })
}

fn calendar() -> MemWorkspace {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([table("cal", "buckyos.calendar@1", calendar_fields())]));
    ws
}




#[test]
fn recurrence_in_ext() {
    let mut ws = calendar();
    let event = |ext: Value| json!({ "title": "x", "start": "2026-11-12T09:00:00Z", "end": "2026-11-12T10:00:00Z", "ext": ext });
    ws.ok(json!([insert("cal", "s1", event(json!({ "rrule": "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR", "exdate": ["2026-11-13T09:00:00Z"], "tz": "Asia/Shanghai",
        "reminders": [{ "before_min": 10 }, { "before_min": 1440, "channel": "msg" }], "busy": true, "color": "#3366ff", "location": "Room 1", "anything": { "kept": [1] } })))]));
    let f = ws.fail(json!([insert("cal", "s2", event(json!({ "rrule": "FREQ=HOURLY" })))]));
    assert_eq!(code(&f), "INVALID_SCHEMA");
    assert!(detail(&f).contains("ext.rrule: FREQ=HOURLY"), "{f}");
    let f = ws.fail(json!([insert("cal", "s2", event(json!({ "rrule": "FREQ=DAILY;BYHOUR=9" })))]));
    assert!(detail(&f).contains("BYHOUR"), "{f}");
    // an override of one occurrence is not a series
    let f = ws.fail(json!([insert("cal", "o1", event(json!({ "rrule": "FREQ=DAILY", "recurrence_id": { "master": "s1", "original": "2026-11-16T09:00:00Z" } })))]));
    assert!(detail(&f).contains("recurrence_id"), "{f}");
    ws.ok(json!([insert("cal", "o1", event(json!({ "recurrence_id": { "master": "s1", "original": "2026-11-16T09:00:00Z" } })))]));
    // the shapes of the keys with a meaning
    for (ext, part) in [
        (json!({ "exdate": ["2026-11-13"] }), "ext.exdate"),
        (json!({ "tz": "Asia Shanghai" }), "ext.tz"),
        (json!({ "color": "blue" }), "ext.color"),
        (json!({ "busy": "yes" }), "ext.busy"),
        (json!({ "reminders": [{ "before_min": 40321 }] }), "ext.reminders"),
        (json!({ "rule_text": "x".repeat(257) }), "ext.rule_text"),
        (json!({ "occurrences": ["soon"] }), "ext.occurrences"),
        (json!({ "covered_until": "2026-13-01" }), "ext.covered_until"),
        (json!({ "maintenance": "ok" }), "ext.maintenance"),
        (json!({ "recurrence_id": { "master": "s1" } }), "ext.recurrence_id"),
    ] {
        let f = ws.fail(json!([insert("cal", "s3", event(ext.clone()))]));
        assert!(detail(&f).contains(part), "{ext}: {f}");
    }
    // an all-day series excludes dates
    ws.ok(json!([insert("cal", "a1", json!({ "title": "x", "all_day": true, "start_date": "2026-11-12", "ext": { "rrule": "FREQ=YEARLY", "exdate": ["2027-11-12"] } }))]));
    // json values are compared only for emptiness
    let src = ws.store.entities["cal"].clone();
    let q = |filter: Value| run_query(&ws.store, &src, &QuerySpec { filter: Some(filter), limit: 100, ..Default::default() });
    assert_eq!(q(json!({ "op": "cmp", "field_id": "ext", "operator": "is_not_empty" })).unwrap()["rows"].as_array().unwrap().len(), 3);
    let e = q(json!({ "op": "cmp", "field_id": "ext", "operator": "eq", "value": {} })).unwrap_err();
    assert_eq!(e.code.as_str(), "INVALID_OPERATION");
    let e = run_query(&ws.store, &src, &QuerySpec { sorts: vec![json!({ "field_id": "ext", "direction": "asc" })], limit: 10, ..Default::default() }).unwrap_err();
    assert_eq!(e.code.as_str(), "INVALID_OPERATION");
}

