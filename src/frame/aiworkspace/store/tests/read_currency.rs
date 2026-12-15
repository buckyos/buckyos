//! The `currency` value type (表格数据导入 TODO §6): stored with its code, ordered by (code, amount), filtered
//! within one currency, migrated to and from decimal / number / text, and a default currency that only later
//! writes take.

mod common;
use common::memquery::{run_query, QuerySpec};
use aiworkspace_core::model::*;
use aiworkspace_core::testkit::MemWorkspace;
use serde_json::{json, Value};


fn prices(ws: &mut MemWorkspace) {
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "prices", "type_id": TYPE_TABLE, "parent_id": "data", "order_key": "b",
          "payload": { "title_field_id": "item", "fields": [
            { "field_id": "item", "name": "Item", "type": "text" },
            { "field_id": "price", "name": "Price", "type": "currency", "currency": "USD" }] } },
        { "op": "table.insert_records", "source_id": "prices", "records": [
            { "record_id": "r1", "values": { "item": "a", "price": "200" } },
            { "record_id": "r2", "values": { "item": "b", "price": { "amount": "500", "currency": "CNY" } } },
            { "record_id": "r3", "values": { "item": "c", "price": { "amount": 300, "currency": "JPY" } } },
            { "record_id": "r4", "values": { "item": "d", "price": { "amount": "10", "currency": "EUR" } } },
            { "record_id": "r5", "values": { "item": "e", "price": 50 } },
            { "record_id": "r6", "values": { "item": "f" } }] }
    ]));
}

fn ids(result: &Value) -> Vec<String> {
    result["rows"].as_array().unwrap().iter().map(|r| r["record_id"].as_str().unwrap().to_string()).collect()
}

fn query(ws: &MemWorkspace, filter: Option<Value>, sorts: Vec<Value>) -> Value {
    let source = ws.store.entities["prices"].clone();
    run_query(&ws.store, &source, &QuerySpec { filter, sorts, limit: 100, ..Default::default() }).expect("query")
}

#[test]
fn sort_and_filter() {
    let mut ws = MemWorkspace::new();
    prices(&mut ws);
    // grouped by code, then by amount; empty last
    let sorted = query(&ws, None, vec![json!({ "field_id": "price", "direction": "asc" })]);
    assert_eq!(ids(&sorted), ["r2", "r4", "r3", "r5", "r1", "r6"]);
    let desc = query(&ws, None, vec![json!({ "field_id": "price", "direction": "desc" })]);
    assert_eq!(ids(&desc), ["r1", "r5", "r3", "r4", "r2", "r6"]);
    // `> 100` (a bare amount: the field's default currency) only meets amounts in that currency
    let gt = query(&ws, Some(json!({ "op": "cmp", "field_id": "price", "operator": "gt", "value": 100 })), vec![]);
    assert_eq!(ids(&gt), ["r1"]);
    let lt_cny = query(&ws, Some(json!({ "op": "cmp", "field_id": "price", "operator": "lt", "value": { "amount": "1000", "currency": "CNY" } })), vec![]);
    assert_eq!(ids(&lt_cny), ["r2"]);
    let eq = query(&ws, Some(json!({ "op": "cmp", "field_id": "price", "operator": "eq", "value": "200.0" })), vec![]);
    assert_eq!(ids(&eq), ["r1"]);
    let ne = query(&ws, Some(json!({ "op": "cmp", "field_id": "price", "operator": "ne", "value": 200 })), vec![]);
    assert_eq!(ids(&ne), ["r2", "r3", "r4", "r5"]);
    let empty = query(&ws, Some(json!({ "op": "cmp", "field_id": "price", "operator": "is_empty" })), vec![]);
    assert_eq!(ids(&empty), ["r6"]);
    // text operators and grouping are not offered
    let source = ws.store.entities["prices"].clone();
    let bad = run_query(&ws.store, &source, &QuerySpec { filter: Some(json!({ "op": "cmp", "field_id": "price", "operator": "contains", "value": "1" })), limit: 10, ..Default::default() });
    assert!(bad.is_err());
    let grouped = run_query(&ws.store, &source, &QuerySpec { group: Some("price".into()), limit: 10, ..Default::default() });
    assert!(grouped.is_err());
}
