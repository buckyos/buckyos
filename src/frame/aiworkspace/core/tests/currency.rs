//! The `currency` value type (表格数据导入 TODO §6): stored with its code, ordered by (code, amount), filtered
//! within one currency, migrated to and from decimal / number / text, and a default currency that only later
//! writes take.

use aiworkspace_core::model::*;
use aiworkspace_core::testkit::MemWorkspace;
use serde_json::{json, Value};

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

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



#[test]
fn stored_with_code_and_scale() {
    let mut ws = MemWorkspace::new();
    prices(&mut ws);
    let value = |id: &str| ws.store.records[&("prices".to_string(), id.to_string())].values["price"].clone();
    assert_eq!(value("r1"), json!({ "amount": "200.00", "currency": "USD" }));
    assert_eq!(value("r2"), json!({ "amount": "500.00", "currency": "CNY" }));
    assert_eq!(value("r3"), json!({ "amount": "300.00", "currency": "JPY" }));
    // symbols and loose text are refused: resolving them is the importer's job
    for bad in [json!("$12"), json!("USD 12"), json!({ "amount": "1" }), json!({ "amount": "1.234", "currency": "USD" })] {
        let f = ws.fail(json!([{ "op": "table.insert_records", "source_id": "prices", "records": [{ "record_id": "rx", "values": { "price": bad } }] }]));
        assert_eq!(code(&f), "INVALID_SCHEMA", "{bad}");
    }
    // a currency field needs its default currency; unique is not offered
    let f = ws.fail(json!([{ "op": "table.add_field", "source_id": "prices", "field": { "field_id": "p2", "name": "P2", "type": "currency" } }]));
    assert_eq!(code(&f), "INVALID_SCHEMA");
    let f = ws.fail(json!([{ "op": "table.add_field", "source_id": "prices", "field": { "field_id": "p2", "name": "P2", "type": "currency", "currency": "EUR", "unique": true } }]));
    assert_eq!(code(&f), "INVALID_SCHEMA");
    // the title field stays text
    let f = ws.fail(json!([{ "op": "entity.create", "entity_id": "t2", "type_id": TYPE_TABLE, "parent_id": "data", "order_key": "c",
        "payload": { "title_field_id": "p", "fields": [{ "field_id": "p", "name": "P", "type": "currency", "currency": "USD" }] } }]));
    assert_eq!(code(&f), "INVALID_SCHEMA");
}

#[test]
fn default_currency_and_migrations() {
    let mut ws = MemWorkspace::new();
    prices(&mut ws);
    let key = |id: &str| ("prices".to_string(), id.to_string());
    let field = |ws: &MemWorkspace| ws.store.fields[&("prices".to_string(), "price".to_string())].clone();
    // changing the default currency leaves stored values alone; later bare amounts take the new one
    let rev = field(&ws).def_rev;
    ws.ok(json!([{ "op": "table.update_field", "source_id": "prices", "field_id": "price", "changes": { "currency": "EUR" }, "expect": { "rev": rev } }]));
    assert_eq!(field(&ws).def.currency.as_deref(), Some("EUR"));
    assert_eq!(ws.store.records[&key("r1")].values["price"], json!({ "amount": "200.00", "currency": "USD" }));
    let rev = ws.store.records[&key("r6")].revs.get("price").copied().unwrap_or(0);
    ws.ok(json!([{ "op": "table.set_values", "source_id": "prices", "values": [{ "record_id": "r6", "field_id": "price", "value": "7", "expect": { "rev": rev } }] }]));
    assert_eq!(ws.store.records[&key("r6")].values["price"], json!({ "amount": "7.00", "currency": "EUR" }));
    let rev = field(&ws).def_rev;
    let f = ws.fail(json!([{ "op": "table.update_field", "source_id": "prices", "field_id": "price", "changes": { "currency": "eur" }, "expect": { "rev": rev } }]));
    assert_eq!(code(&f), "INVALID_SCHEMA");

    // currency → text keeps the code; → decimal drops it
    ws.ok(json!([{ "op": "table.migrate_field", "source_id": "prices", "field_id": "price", "expect": { "rev": rev }, "to": { "type": "text" } }]));
    assert_eq!(ws.store.records[&key("r2")].values["price"], json!("CNY 500.00"));
    let mut ws = MemWorkspace::new();
    prices(&mut ws);
    let rev = field(&ws).def_rev;
    ws.ok(json!([{ "op": "table.migrate_field", "source_id": "prices", "field_id": "price", "expect": { "rev": rev }, "to": { "type": "decimal", "scale": 2 } }]));
    assert_eq!(ws.store.records[&key("r2")].values["price"], json!("500.00"));
    // decimal → currency gives every value the target's default currency
    let rev = field(&ws).def_rev;
    ws.ok(json!([{ "op": "table.migrate_field", "source_id": "prices", "field_id": "price", "expect": { "rev": rev }, "to": { "type": "currency", "currency": "GBP", "scale": 0 }, "on_failure": "unset" }]));
    assert_eq!(field(&ws).def.currency.as_deref(), Some("GBP"));
    assert_eq!(ws.store.records[&key("r1")].values["price"], json!({ "amount": "200", "currency": "GBP" }));
    // currency → currency (another scale) keeps the default and each value's own code
    let rev = field(&ws).def_rev;
    ws.ok(json!([{ "op": "table.migrate_field", "source_id": "prices", "field_id": "price", "expect": { "rev": rev }, "to": { "type": "currency", "scale": 2 } }]));
    assert_eq!(field(&ws).def.currency.as_deref(), Some("GBP"));
    assert_eq!(ws.store.records[&key("r1")].values["price"], json!({ "amount": "200.00", "currency": "GBP" }));
    // number → currency
    ws.ok(json!([{ "op": "table.add_field", "source_id": "prices", "field": { "field_id": "n", "name": "N", "type": "number" } }]));
    let add = ws.head_seq;
    ws.ok(json!([{ "op": "table.set_values", "source_id": "prices", "values": [{ "record_id": "r1", "field_id": "n", "value": 12.5, "expect": { "rev": 0 } }] }]));
    ws.ok(json!([{ "op": "table.migrate_field", "source_id": "prices", "field_id": "n", "expect": { "rev": add }, "to": { "type": "currency", "currency": "USD" } }]));
    assert_eq!(ws.store.records[&key("r1")].values["n"], json!({ "amount": "12.50", "currency": "USD" }));
    let rev = ws.store.fields[&("prices".to_string(), "n".to_string())].def_rev;
    let f = ws.fail(json!([{ "op": "table.migrate_field", "source_id": "prices", "field_id": "n", "expect": { "rev": rev }, "to": { "type": "number" } }]));
    assert_eq!(f["errors"][0]["sub_code"], "MIGRATION_UNSUPPORTED");
}
