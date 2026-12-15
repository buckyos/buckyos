//! Tree tables (树形表格 TODO H1–H3, H7): the declaration, the admission rules on the final values of a Commit, the read
//! rules of the evaluator; the record reference fields a tree stands on (基础控件 TODO B5). The read rules are checked
//! against `fixtures/vectors/tree.json`, the file the websdk's `treeOf` is checked against as well. Regenerate with
//! `AIWS_REGEN=1 cargo test -p aiworkspace-core --test tree`.

mod common;
use aiworkspace_core::access::Access;
use common::memquery::{run_query, QuerySpec};
use aiworkspace_core::model::*;
use aiworkspace_core::testkit::MemWorkspace;
use aiworkspace_core::tree;
use aiworkspace_core::value::record_reference;
use serde_json::{json, Value};


fn sub(v: &Value) -> &str {
    v["errors"][0]["sub_code"].as_str().or_else(|| v["sub_code"].as_str()).unwrap_or("")
}

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

fn fields() -> Value {
    json!([
        { "field_id": "title", "name": "Title", "type": "text", "required": true },
        { "field_id": "parent", "name": "Parent", "type": "object_ref", "nullable": true, "ref_purpose": "record", "ref_table": "t" },
        { "field_id": "order", "name": "Order", "type": "text", "nullable": true },
        { "field_id": "n", "name": "N", "type": "number", "nullable": true }
    ])
}

fn table(id: &str, tree: Option<Value>) -> Value {
    let mut fields = fields();
    fields[1]["ref_table"] = json!(id);
    let mut payload = json!({ "title_field_id": "title", "fields": fields });
    if let Some(t) = tree {
        payload["tree"] = t;
    }
    json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_TABLE, "parent_id": "data", "order_key": "b", "payload": payload })
}

fn ws() -> MemWorkspace {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([table("t", Some(json!({ "parent_field": "parent", "order_field": "order" })))]));
    ws
}

/// `(id, parent)` rows, in this order.
fn insert(rows: &[(&str, Option<&str>)]) -> Value {
    let records: Vec<Value> = rows
        .iter()
        .map(|(id, parent)| {
            let mut values = json!({ "title": id });
            if let Some(p) = parent {
                values["parent"] = json!(p);
            }
            json!({ "record_id": id, "values": values })
        })
        .collect();
    json!({ "op": "table.insert_records", "source_id": "t", "records": records })
}

fn set_parent(ws: &MemWorkspace, record: &str, parent: Option<&str>) -> Value {
    let rec = &ws.store.records[&("t".to_string(), record.to_string())];
    let expect = json!({ "rev": rec.value_rev("parent") });
    match parent {
        Some(p) => json!({ "op": "table.set_values", "source_id": "t", "values": [{ "record_id": record, "field_id": "parent", "value": p, "expect": expect }] }),
        None => json!({ "op": "table.unset_values", "source_id": "t", "values": [{ "record_id": record, "field_id": "parent", "expect": expect }] }),
    }
}

fn tree_rows(ws: &MemWorkspace, spec: QuerySpec) -> Vec<(String, u64, bool, bool)> {
    let out = run_query(&ws.store, &ws.store.entities["t"], &QuerySpec { tree: true, limit: 1000, ..spec }).unwrap();
    out["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["record_id"].as_str().unwrap().to_string(), r["tree"]["depth"].as_u64().unwrap(), r["tree"]["has_children"] == json!(true), r["tree"]["context"] == json!(true)))
        .collect()
}

fn shape(rows: &[(String, u64, bool, bool)]) -> Vec<(&str, u64)> {
    rows.iter().map(|r| (r.0.as_str(), r.1)).collect()
}

#[test]
fn a_record_reference_names_a_record_of_its_table() {
    let mut ws = ws();
    ws.ok(json!([insert(&[("a", None), ("b", Some("a"))])]));
    // the bare id is stored as the reference
    assert_eq!(ws.store.records[&("t".into(), "b".into())].values["parent"], record_reference("t", "a"));
    // the reference itself is taken too; one into another table, or of another shape, is not
    ws.ok(json!([{ "op": "table.insert_records", "source_id": "t", "records": [{ "record_id": "c", "values": { "title": "c", "parent": record_reference("t", "b") } }] }]));
    for bad in [json!({ "entity_id": "other", "selector": { "kind": "table_record", "record_id": "a" } }), json!({ "entity_id": "t" }), json!(7), json!({ "entity_id": "t", "workspace_id": "ws_x", "selector": { "kind": "table_record", "record_id": "a" } })] {
        let f = ws.fail(json!([{ "op": "table.insert_records", "source_id": "t", "records": [{ "record_id": "x", "values": { "title": "x", "parent": bad } }] }]));
        assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");
    }
    // the record has to be there when the Commit ends …
    let f = ws.fail(json!([insert(&[("d", Some("nobody"))])]));
    assert_eq!(code(&f), "REFERENCE_BROKEN", "{f}");
    // … wherever in the Commit it is written
    ws.ok(json!([insert(&[("e", Some("f")), ("f", None)])]));
    // the reference is weak: the record it names may go, the value stays and reads as a root
    ws.ok(json!([{ "op": "table.delete_records", "source_id": "t", "records": [{ "record_id": "a", "expect": { "rev": ws.store.records[&("t".into(), "a".into())].rev } }] }]));
    assert_eq!(ws.store.records[&("t".into(), "b".into())].values["parent"], record_reference("t", "a"));
    assert_eq!(shape(&tree_rows(&ws, QuerySpec::default())), [("b", 0), ("c", 1), ("f", 0), ("e", 1)]);
    // a field names its table: itself, or another live table
    let f = ws.fail(json!([{ "op": "table.add_field", "source_id": "t", "field": { "field_id": "rel", "name": "Rel", "type": "object_ref", "ref_purpose": "record", "ref_table": "nowhere", "nullable": true } }]));
    assert_eq!(code(&f), "REFERENCE_BROKEN", "{f}");
    let f = ws.fail(json!([{ "op": "table.add_field", "source_id": "t", "field": { "field_id": "rel", "name": "Rel", "type": "object_ref", "ref_purpose": "record", "nullable": true } }]));
    assert_eq!(code(&f), "INVALID_SCHEMA", "a record reference names its table: {f}");
    let f = ws.fail(json!([{ "op": "table.add_field", "source_id": "t", "field": { "field_id": "rel", "name": "Rel", "type": "text", "ref_table": "t" } }]));
    assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "people", "type_id": TYPE_TABLE, "parent_id": "data", "order_key": "c", "payload": { "fields": [{ "field_id": "name", "name": "Name", "type": "text" }] } },
        { "op": "table.insert_records", "source_id": "people", "records": [{ "record_id": "p1", "values": { "name": "Ann" } }] },
        { "op": "table.add_field", "source_id": "t", "field": { "field_id": "owner", "name": "Owner", "type": "object_ref", "ref_purpose": "record", "ref_table": "people", "nullable": true } },
    ]));
    let rev = ws.store.records[&("t".into(), "b".into())].value_rev("owner");
    ws.ok(json!([{ "op": "table.set_values", "source_id": "t", "values": [{ "record_id": "b", "field_id": "owner", "value": "p1", "expect": { "rev": rev } }] }]));
    assert_eq!(ws.store.records[&("t".into(), "b".into())].values["owner"], record_reference("people", "p1"));
    // filters compare by the record
    let q = |filter: Value| -> Vec<String> {
        let out = run_query(&ws.store, &ws.store.entities["t"], &QuerySpec { filter: Some(filter), limit: 100, ..Default::default() }).unwrap();
        out["rows"].as_array().unwrap().iter().map(|r| r["record_id"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(q(json!({ "op": "cmp", "field_id": "parent", "operator": "eq", "value": "b" })), ["c"]);
    assert_eq!(q(json!({ "op": "cmp", "field_id": "parent", "operator": "in", "value": ["b", "f"] })), ["c", "e"]);
    assert_eq!(q(json!({ "op": "cmp", "field_id": "owner", "operator": "eq", "value": record_reference("people", "p1") })), ["b"]);
    assert_eq!(q(json!({ "op": "cmp", "field_id": "parent", "operator": "is_empty" })), ["f"]);
}

#[test]
fn no_record_becomes_its_own_ancestor() {
    let mut ws = ws();
    ws.ok(json!([insert(&[("a", None), ("b", Some("a")), ("c", Some("b")), ("d", None)])]));
    // itself, its child, its grandchild
    for (record, parent) in [("a", "a"), ("a", "b"), ("a", "c")] {
        let f = ws.fail(json!([set_parent(&ws, record, Some(parent))]));
        assert_eq!((code(&f), sub(&f)), ("INVALID_OPERATION", "TREE_CYCLE"), "{record} under {parent}: {f}");
        assert_eq!(f["errors"][0]["data"]["record_id"].as_str().or_else(|| f["data"]["record_id"].as_str()), Some(record), "{f}");
    }
    let f = ws.fail(json!([insert(&[("s", Some("s"))])]));
    assert_eq!(sub(&f), "TREE_CYCLE", "{f}");
    // a subtree moves in several steps of one Commit: only the end is judged
    ws.ok(json!([set_parent(&ws, "a", Some("c")), set_parent(&ws, "c", Some("d"))]));
    assert_eq!(shape(&tree_rows(&ws, QuerySpec::default())), [("d", 0), ("c", 1), ("a", 2), ("b", 3)]);
    // two members each making the other's record the parent: the second to arrive closes the cycle and is refused
    let mut ws = self::ws();
    ws.ok(json!([insert(&[("x", None), ("y", None)])]));
    let (first, second) = (set_parent(&ws, "x", Some("y")), set_parent(&ws, "y", Some("x")));
    ws.ok(json!([first]));
    let f = ws.fail(json!([second]));
    assert_eq!(sub(&f), "TREE_CYCLE", "{f}");
    // undoing a move is judged like any Commit
    let seq = ws.ok(json!([set_parent(&ws, "x", None)]));
    ws.ok(json!([set_parent(&ws, "y", Some("x"))]));
    let f = ws.undo(seq).unwrap_err().to_json();
    assert_eq!(sub(&f), "TREE_CYCLE", "the undo would put x back under y: {f}");
}

#[test]
fn replay_and_import_take_what_is_there_and_readers_cut_it() {
    let mut ws = ws();
    ws.ok(json!([insert(&[("b", None), ("c", Some("b")), ("d", Some("c")), ("e", Some("d")), ("z", None)])]));
    // a replayed log runs no admission rule: the cycle is data now
    let mut env = ws.env("alice", "human", None, false);
    env.schema_checks = false;
    env.replay = true;
    let req = MemWorkspace::request(json!([set_parent(&ws, "b", Some("d"))]));
    if let Err(f) = ws.commit_with(&Access::full("alice"), &env, &req) {
        panic!("replay refused: {}", f.to_json());
    }
    // the cycle b → d → c → b is cut at its smallest id
    assert_eq!(shape(&tree_rows(&ws, QuerySpec::default())), [("b", 0), ("c", 1), ("d", 2), ("e", 3), ("z", 0)]);
    // a record of the cycle can still be moved out of it
    ws.ok(json!([set_parent(&ws, "c", Some("z"))]));
    assert_eq!(shape(&tree_rows(&ws, QuerySpec::default())), [("z", 0), ("c", 1), ("d", 2), ("b", 3), ("e", 3)]);
}

#[test]
fn a_tree_view_orders_siblings_and_keeps_the_path() {
    let mut ws = ws();
    ws.ok(json!([{ "op": "table.insert_records", "source_id": "t", "records": [
        { "record_id": "fly", "values": { "title": "买机票", "order": "a1", "n": 3 } },
        { "record_id": "hotel", "values": { "title": "订酒店", "order": "a0", "n": 1 } },
        { "record_id": "compare", "values": { "title": "比较航班", "parent": "fly", "order": "a1", "n": 9 } },
        { "record_id": "seats", "values": { "title": "选座", "parent": "fly", "order": "a0", "n": 2 } },
        { "record_id": "pay", "values": { "title": "付款", "parent": "compare", "n": 5 } },
        { "record_id": "visa", "values": { "title": "签证", "n": 7 } },
    ] }]));
    // the order field, records without one last in creation order
    let all = tree_rows(&ws, QuerySpec::default());
    assert_eq!(shape(&all), [("hotel", 0), ("fly", 0), ("seats", 1), ("compare", 1), ("pay", 2), ("visa", 0)]);
    assert_eq!(all.iter().map(|r| r.2).collect::<Vec<_>>(), [false, true, false, true, false, false], "has_children");
    // a sort orders siblings only
    let sorted = tree_rows(&ws, QuerySpec { sorts: vec![json!({ "field_id": "n", "direction": "desc" })], ..Default::default() });
    assert_eq!(shape(&sorted), [("visa", 0), ("fly", 0), ("compare", 1), ("pay", 2), ("seats", 1), ("hotel", 0)]);
    // a filter keeps the path to what it matches: context rows, not counted
    let filter = json!({ "op": "cmp", "field_id": "n", "operator": "eq", "value": 5 });
    let out = run_query(&ws.store, &ws.store.entities["t"], &QuerySpec { tree: true, limit: 100, filter: Some(filter.clone()), ..Default::default() }).unwrap();
    let rows: Vec<(&str, bool)> = out["rows"].as_array().unwrap().iter().map(|r| (r["record_id"].as_str().unwrap(), r["tree"]["context"] == json!(true))).collect();
    assert_eq!(rows, [("fly", true), ("compare", true), ("pay", false)]);
    assert_eq!(out["total"], 1);
    assert_eq!(out["tree"], json!({ "parent_field": "parent", "order_field": "order" }));
    // the same filter read flat: the match alone
    let flat = run_query(&ws.store, &ws.store.entities["t"], &QuerySpec { limit: 100, filter: Some(filter), ..Default::default() }).unwrap();
    assert_eq!(flat["rows"].as_array().unwrap().len(), 1);
    assert!(flat["rows"][0].get("tree").is_none() && flat.get("tree").is_none());
    // a grouped view is flat, and says so
    let grouped = run_query(&ws.store, &ws.store.entities["t"], &QuerySpec { tree: true, limit: 100, group: Some("n".into()), best_effort: true, ..Default::default() });
    if let Ok(g) = grouped {
        assert!(g["rows"][0].get("tree").is_none());
        assert!(g["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "TREE_WITH_GROUP"), "{g}");
    }
    // pages follow one another in tree order; the limit counts rows as shown
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let out = run_query(&ws.store, &ws.store.entities["t"], &QuerySpec { tree: true, limit: 4, cursor: cursor.clone(), ..Default::default() }).unwrap();
        seen.extend(out["rows"].as_array().unwrap().iter().map(|r| r["record_id"].as_str().unwrap().to_string()));
        match out["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_string()),
            None => break,
        }
    }
    assert_eq!(seen, ["hotel", "fly", "seats", "compare", "pay", "visa"]);
    // a table without the declaration has no tree to read
    let rev = ws.store.entities["t"].key_rev("tree");
    ws.ok(json!([{ "op": "entity.unset_keys", "entity_id": "t", "keys": [{ "key": "tree", "expect": { "rev": rev } }] }]));
    let out = run_query(&ws.store, &ws.store.entities["t"], &QuerySpec { tree: true, limit: 100, ..Default::default() }).unwrap();
    assert!(out.get("tree").is_none() && out["rows"][0].get("tree").is_none());
    assert_eq!(out["rows"][0]["record_id"], "compare", "creation order again (one Commit: by id)");
}

#[test]
fn date_sorted_tree_keeps_manual_order_across_pages_before_a_base_date_is_known() {
    let mut ws = MemWorkspace::new();
    let mut op = table("t", Some(json!({ "parent_field": "parent", "order_field": "order" })));
    op["payload"]["base_date"] = json!({ "date": null, "name": "Start" });
    op["payload"]["fields"].as_array_mut().unwrap().push(json!({ "field_id": "day", "name": "Day", "type": "date", "nullable": true }));
    ws.ok(json!([op, { "op": "table.insert_records", "source_id": "t", "records": [
        { "record_id": "later", "values": { "title": "09:00", "order": "b", "day": "D2" } },
        { "record_id": "ten", "values": { "title": "Early", "order": "a", "day": "D10" } },
        { "record_id": "unknown", "values": { "title": "TBD", "order": "1" } },
        { "record_id": "first", "values": { "title": "15:00", "order": "a", "day": "D2" } },
        { "record_id": "child", "values": { "title": "No time", "day": "D2", "parent": "first", "n": 35 } },
        { "record_id": "zero", "values": { "title": "Base", "order": "z", "day": "D0" } }
    ] }]));
    let spec = QuerySpec { tree: true, sorts: vec![json!({ "field_id": "day", "direction": "asc" })], limit: 2, ..Default::default() };
    let mut page = spec.clone();
    let mut rows = Vec::new();
    loop {
        let result = run_query(&ws.store, &ws.store.entities["t"], &page).unwrap();
        rows.extend(result["rows"].as_array().unwrap().iter().map(|r| r["record_id"].as_str().unwrap().to_owned()));
        page.cursor = result["next_cursor"].as_str().map(str::to_owned);
        if page.cursor.is_none() { break; }
    }
    assert_eq!(rows, ["zero", "first", "child", "later", "ten", "unknown"]);
    let matched = tree_rows(&ws, QuerySpec { filter: Some(json!({ "op": "cmp", "field_id": "n", "operator": "eq", "value": 35 })), ..spec });
    assert_eq!(matched, [("first".into(), 0, true, true), ("child".into(), 1, false, false)]);
}

#[test]
fn a_view_without_an_order_field_orders_siblings_by_its_own_row_order() {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([table("t", Some(json!({ "parent_field": "parent" })))]));
    ws.ok(json!([insert(&[("a", None), ("b", None), ("a1", Some("a")), ("a2", Some("a")), ("a3", Some("a"))])]));
    assert_eq!(shape(&tree_rows(&ws, QuerySpec::default())), [("a", 0), ("a1", 1), ("a2", 1), ("a3", 1), ("b", 0)]);
    // positions compare among siblings only: a3 before its siblings, b before a
    let order = json!({ "a3": "0000000000000000!x!a", "b": "0000000000000000!x!b" });
    let rows = tree_rows(&ws, QuerySpec { row_order: order.as_object().cloned(), ..Default::default() });
    assert_eq!(shape(&rows), [("b", 0), ("a", 0), ("a3", 1), ("a1", 1), ("a2", 1)]);
}

#[test]
fn a_copy_of_a_tree_table_points_into_itself() {
    let mut ws = ws();
    ws.ok(json!([insert(&[("a", None), ("b", Some("a"))])]));
    ws.ok(json!([{ "op": "entity.clone", "entity_id": "t", "new_entity_id": "t2", "parent_id": "data", "order_key": "c", "name": "t copy" }]));
    assert_eq!(ws.store.fields[&("t2".into(), "parent".into())].def.ref_table.as_deref(), Some("t2"));
    assert_eq!(ws.store.records[&("t2".into(), "b".into())].values["parent"], record_reference("t2", "a"));
    assert_eq!(tree::decl_of(&ws.store.entities["t2"]).unwrap().parent_field, "parent");
    let out = run_query(&ws.store, &ws.store.entities["t2"], &QuerySpec { tree: true, limit: 10, ..Default::default() }).unwrap();
    assert_eq!(out["rows"][1]["tree"]["depth"], 1);
}

// ---- the shared read-rule vectors -------------------------------------------------------------------------------



