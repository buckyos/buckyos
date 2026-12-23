//! Tree tables (树形表格 TODO H1–H3, H7): the declaration, the admission rules on the final values of a Commit, the read
//! rules of the evaluator; the record reference fields a tree stands on (基础控件 TODO B5). The read rules are checked
//! against `fixtures/vectors/tree.json`, the file the websdk's `treeOf` is checked against as well. Regenerate with
//! `AIWS_REGEN=1 cargo test -p aiworkspace-core --test tree`.

use aiworkspace_core::access::{Access, Cap, CapSet};
use aiworkspace_core::model::*;
use aiworkspace_core::testkit::MemWorkspace;
use aiworkspace_core::tree;
use aiworkspace_core::value::record_reference;
use serde_json::{json, Value};

const PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/vectors/tree.json");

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



#[test]
fn the_declaration_names_a_parent_field_of_the_table() {
    let mut ws = MemWorkspace::new();
    // the parent field is a record reference into the table itself, the order field a text field
    for bad in [
        json!({ "parent_field": "title" }),
        json!({ "parent_field": "nope" }),
        json!({ "parent_field": "parent", "order_field": "n" }),
        json!({ "parent_field": "parent", "order_field": "parent" }),
        json!({ "parent_field": "parent", "depth": 3 }),
        json!({}),
        json!("parent"),
    ] {
        let f = ws.fail(json!([table("t", Some(bad.clone()))]));
        assert_eq!(code(&f), "INVALID_SCHEMA", "{bad}: {f}");
    }
    ws.ok(json!([table("t", Some(json!({ "parent_field": "parent" })))]));
    assert_eq!(tree::decl_of(&ws.store.entities["t"]).unwrap().order_field, None);
    // a parent field into another table is no tree
    ws.ok(json!([table("u", None)]));
    let rev = ws.store.entities["u"].key_rev("tree");
    ws.ok(json!([{ "op": "table.add_field", "source_id": "u", "field": { "field_id": "other", "name": "Other", "type": "object_ref", "ref_purpose": "record", "ref_table": "t", "nullable": true } }]));
    let f = ws.fail(json!([{ "op": "entity.set_keys", "entity_id": "u", "keys": [{ "key": "tree", "value": { "parent_field": "other" }, "expect": { "rev": rev } }] }]));
    assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");
    // declaring and dropping it takes `structure` on the table
    let editor = Access::granted("bob", CapSet(Cap::Read as u16 | Cap::Update as u16 | Cap::Append as u16 | Cap::Delete as u16), []);
    let decl = json!([{ "op": "entity.set_keys", "entity_id": "u", "keys": [{ "key": "tree", "value": { "parent_field": "parent", "order_field": "order" }, "expect": { "rev": rev } }] }]);
    let env = ws.env("bob", "human", None, false);
    let f = ws.commit_with(&editor, &env, &MemWorkspace::request(decl.clone())).unwrap_err().to_json();
    assert_eq!(code(&f), "PERMISSION_DENIED", "{f}");
    ws.ok(decl);
    // while declared, the two fields stay as they are
    let field = |ws: &MemWorkspace, id: &str| ws.store.fields[&("u".to_string(), id.to_string())].clone();
    for id in ["parent", "order"] {
        let f = ws.fail(json!([{ "op": "table.delete_field", "source_id": "u", "field_id": id, "expect": { "rev": field(&ws, id).def_rev } }]));
        assert_eq!((code(&f), sub(&f)), ("INVALID_SCHEMA", "TREE_FIELD_IN_USE"), "{f}");
        let f = ws.fail(json!([{ "op": "table.migrate_field", "source_id": "u", "field_id": id, "expect": { "rev": field(&ws, id).def_rev }, "to": { "type": "json" }, "on_failure": "unset" }]));
        assert_eq!((code(&f), sub(&f)), ("INVALID_SCHEMA", "TREE_FIELD_IN_USE"), "{f}");
    }
    // taking the declaration away changes no data and frees the fields
    ws.ok(json!([insert(&[("a", None), ("b", Some("a"))])]).as_array().map(|ops| json!([{ "op": "table.insert_records", "source_id": "u", "records": ops[0]["records"] }])).unwrap());
    let rev = ws.store.entities["u"].key_rev("tree");
    ws.ok(json!([{ "op": "entity.unset_keys", "entity_id": "u", "keys": [{ "key": "tree", "expect": { "rev": rev } }] }]));
    assert_eq!(ws.store.records[&("u".into(), "b".into())].values["parent"], record_reference("u", "a"));
    ws.ok(json!([{ "op": "table.delete_field", "source_id": "u", "field_id": "parent", "expect": { "rev": field(&ws, "parent").def_rev } }]));
}

#[test]
fn a_tree_has_at_most_32_levels() {
    let mut ws = ws();
    let names: Vec<String> = (0..32).map(|i| format!("n{i:02}")).collect();
    let rows: Vec<(&str, Option<&str>)> = names.iter().enumerate().map(|(i, n)| (n.as_str(), (i > 0).then(|| names[i - 1].as_str()))).collect();
    ws.ok(json!([insert(&rows)]));
    let f = ws.fail(json!([insert(&[("deep", Some("n31"))])]));
    assert_eq!((code(&f), sub(&f)), ("INVALID_OPERATION", "TREE_TOO_DEEP"), "{f}");
    // what hangs under a moved record counts
    ws.ok(json!([insert(&[("p", None), ("q", Some("p"))])]));
    let f = ws.fail(json!([set_parent(&ws, "p", Some("n30"))]));
    assert_eq!(sub(&f), "TREE_TOO_DEEP", "p would be on level 32 with q under it: {f}");
    ws.ok(json!([set_parent(&ws, "p", Some("n29"))]));
}

// ---- the shared read-rule vectors -------------------------------------------------------------------------------

/// `(name, rows: (id, parent, order), with an order field?, matched)`: sibling order is the order field (records
/// without one last), then the position in `rows`.
#[allow(clippy::type_complexity)]
fn cases() -> Vec<(&'static str, Vec<(String, Option<String>, Option<String>)>, bool, Option<Vec<&'static str>>)> {
    let r = |rows: &[(&str, Option<&str>, Option<&str>)]| rows.iter().map(|(a, b, c)| (a.to_string(), b.map(str::to_string), c.map(str::to_string))).collect::<Vec<_>>();
    let chain = |n: usize| (0..n).map(|i| (format!("n{i:02}"), (i > 0).then(|| format!("n{:02}", i - 1)), None)).collect::<Vec<_>>();
    vec![
        ("a flat table", r(&[("a", None, None), ("b", None, None)]), false, None),
        ("children follow their parent", r(&[("a", None, None), ("b", None, None), ("a1", Some("a"), None), ("b1", Some("b"), None), ("a2", Some("a"), None), ("a11", Some("a1"), None)]), false, None),
        ("the order field orders siblings, records without one last", r(&[("a", None, Some("a2")), ("b", None, Some("a1")), ("c", None, None), ("d", None, Some("a0")), ("b1", Some("b"), None), ("b2", Some("b"), Some("a0"))]), true, None),
        ("a parent that is gone, in another table or empty is a root", r(&[("a", Some("gone"), None), ("b", Some("a"), None), ("c", Some(""), None)]), false, None),
        ("a self parent is a root", r(&[("s", Some("s"), None), ("t", Some("s"), None)]), false, None),
        ("a cycle is cut at its smallest id", r(&[("d", Some("c"), None), ("c", Some("b"), None), ("b", Some("d"), None), ("e", Some("d"), None), ("z", None, None)]), false, None),
        ("two cycles and a tail into one", r(&[("y", Some("x"), None), ("x", Some("y"), None), ("q", Some("p"), None), ("p", Some("q"), None), ("tail", Some("q"), None)]), false, None),
        ("the 33rd level starts over", chain(40), false, None),
        ("a filter keeps the path", r(&[("a", None, None), ("a1", Some("a"), None), ("a11", Some("a1"), None), ("a2", Some("a"), None), ("b", None, None), ("b1", Some("b"), None)]), false, Some(vec!["a11", "b"])),
        ("a filter that matches a parent brings no children", r(&[("a", None, None), ("a1", Some("a"), None), ("b", None, None)]), false, Some(vec!["a"])),
        ("a filter that matches nothing", r(&[("a", None, None), ("a1", Some("a"), None)]), false, Some(vec![])),
        ("matches inside a cycle keep the cut", r(&[("c", Some("b"), None), ("b", Some("c"), None), ("leaf", Some("c"), None)]), false, Some(vec!["leaf"])),
    ]
}

fn build() -> Value {
    let cases: Vec<Value> = cases()
        .into_iter()
        .map(|(name, rows, ordered, matched)| {
            let ids: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
            let parents: Vec<Option<&str>> = rows.iter().map(|r| r.1.as_deref().filter(|p| !p.is_empty())).collect();
            let hit: Vec<bool> = ids.iter().map(|id| matched.as_ref().is_none_or(|m| m.contains(id))).collect();
            let key = |i: usize| (rows[i].2.is_none(), rows[i].2.clone(), i);
            let placed = tree::arrange(&ids, &parents, &hit, &mut |a, b| if ordered { key(a).cmp(&key(b)) } else { a.cmp(&b) });
            let expect: Vec<Value> = placed
                .iter()
                .map(|p| json!({ "id": ids[p.index], "depth": p.depth, "has_children": p.has_children, "context": p.context, "parent": p.parent.map(|i| ids[i]) }))
                .collect();
            let rows: Vec<Value> = rows.iter().map(|(id, parent, order)| json!({ "id": id, "parent": parent, "order": order })).collect();
            json!({ "name": name, "order_field": ordered, "rows": rows, "matched": matched, "expect": expect })
        })
        .collect();
    json!({ "description": "Tree table read rules (树形表格 TODO H3). rows: the records in creation order, each with its parent's id (a parent that is not a row, or empty, is none) and, with order_field, its order key. Siblings go by the order key (records without one last), then by creation order. matched: the rows a filter keeps (null: all). expect: the rows as a tree view shows them. Checked by the kernel (core/tests/tree.rs, which writes this file) and by the websdk (treeOf).",
            "max_levels": tree::MAX_LEVELS, "cases": cases })
}

#[test]
fn read_rule_vectors() {
    let built = build();
    if std::env::var("AIWS_REGEN").is_ok() {
        std::fs::write(PATH, serde_json::to_string_pretty(&built).unwrap() + "\n").unwrap();
    }
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(PATH).expect("fixtures/vectors/tree.json (AIWS_REGEN=1 writes it)")).unwrap();
    assert_eq!(stored, built, "the vectors changed; rerun with AIWS_REGEN=1 and update the websdk copy");
    // the cases say what the rules say
    let by_name = |name: &str| -> Vec<(String, u64)> {
        let case = built["cases"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap();
        case["expect"].as_array().unwrap().iter().map(|r| (r["id"].as_str().unwrap().to_string(), r["depth"].as_u64().unwrap())).collect()
    };
    let s = |rows: &[(&str, u64)]| rows.iter().map(|(a, b)| (a.to_string(), *b)).collect::<Vec<_>>();
    assert_eq!(by_name("a cycle is cut at its smallest id"), s(&[("b", 0), ("c", 1), ("d", 2), ("e", 3), ("z", 0)]));
    assert_eq!(by_name("the order field orders siblings, records without one last"), s(&[("d", 0), ("b", 0), ("b2", 1), ("b1", 1), ("a", 0), ("c", 0)]));
    assert_eq!(by_name("a filter keeps the path"), s(&[("a", 0), ("a1", 1), ("a11", 2), ("b", 0)]));
    let deep = by_name("the 33rd level starts over");
    assert_eq!((deep[31].1, deep[32].1, deep[39].1), (31, 0, 7));
}

/// The whole body of a table, following its pages of at most `max` bytes.
fn body_of(ws: &MemWorkspace, id: &str, max: Option<u64>) -> String {
    let access = Access::full("alice");
    let mut text = String::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut params = json!({});
        if let Some(m) = max {
            params["max_bytes"] = json!(m);
        }
        if let Some(c) = &cursor {
            params["cursor"] = json!(c);
        }
        let page = aiworkspace_core::body::read_body(&ws.store, &access, &ws.store.entities[id], &params, None).unwrap();
        text.push_str(page["text"].as_str().unwrap());
        match page["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_string()),
            None => return text,
        }
    }
}

#[test]
fn the_text_of_a_tree_table_is_indented_in_tree_order() {
    let mut ws = ws();
    ws.ok(json!([{ "op": "table.insert_records", "source_id": "t", "records": [
        { "record_id": "fly", "values": { "title": "买机票", "order": "a1" } },
        { "record_id": "hotel", "values": { "title": "订酒店", "order": "a0" } },
        { "record_id": "compare", "values": { "title": "比较航班", "parent": "fly", "order": "a1" } },
        { "record_id": "seats", "values": { "title": "选座", "parent": "fly", "order": "a0" } },
        { "record_id": "pay", "values": { "title": "付款", "parent": "compare" } },
    ] }]));
    // tree order, the title two spaces a level; the parent reads as the parent's record id (as in SQL)
    let want = "_id,Title,Parent,Order,N\nhotel,订酒店,,a0,\nfly,买机票,,a1,\nseats,  选座,fly,a0,\ncompare,  比较航班,fly,a1,\npay,    付款,compare,,";
    assert_eq!(body_of(&ws, "t", None), want);
    // pages of any size put the same text together
    assert_eq!(body_of(&ws, "t", Some(64)), want);
    // one record alone is read flat
    let one = aiworkspace_core::body::read_body(&ws.store, &Access::full("alice"), &ws.store.entities["t"], &json!({ "selector": { "kind": "table_record", "record_id": "pay" } }), None).unwrap();
    assert_eq!(one["text"], "_id,Title,Parent,Order,N\npay,付款,compare,,");
    // moving a record changes the text, and so its etag
    let before = aiworkspace_core::body::etag(&ws.store, &Access::full("alice"), &ws.store.entities["t"], None).unwrap();
    let op = set_parent(&ws, "pay", None);
    ws.ok(json!([op]));
    assert_ne!(aiworkspace_core::body::etag(&ws.store, &Access::full("alice"), &ws.store.entities["t"], None).unwrap(), before);
    assert!(body_of(&ws, "t", None).ends_with("compare,  比较航班,fly,a1,\npay,付款,,,"));
    // without the declaration the table reads by record id, flat
    let rev = ws.store.entities["t"].key_rev("tree");
    ws.ok(json!([{ "op": "entity.unset_keys", "entity_id": "t", "keys": [{ "key": "tree", "expect": { "rev": rev } }] }]));
    assert_eq!(body_of(&ws, "t", None), "_id,Title,Parent,Order,N\ncompare,比较航班,fly,a1,\nfly,买机票,,a1,\nhotel,订酒店,,a0,\npay,付款,,,\nseats,选座,fly,a0,");
}

#[test]
fn explicit_record_selection_validates_membership_and_clears_in_the_same_commit() {
    let mut ws = ws();
    ws.ok(json!([
        table("groups", None),
        { "op": "table.add_field", "source_id": "groups", "field": {
            "field_id": "pick", "name": "Pick", "type": "object_ref", "ref_purpose": "record", "ref_table": "t", "nullable": true
        } },
        { "op": "table.add_field", "source_id": "t", "field": {
            "field_id": "group", "name": "Group", "type": "object_ref", "ref_purpose": "record", "ref_table": "groups", "nullable": true
        } },
        { "op": "entity.set_props", "entity_id": "root", "key": "config", "props": {
            "record_selection": { "members": {"entity_id":"t"}, "groups": {"entity_id":"groups"}, "group_field": "group", "selected_field": "pick" }
        }, "expect": {"record_selection":0} },
    ]));
    let rev = ws.ok(json!([
        { "op":"table.insert_records", "source_id":"groups", "records":[
            {"record_id":"a","values":{"title":"A","pick":"one"}},
            {"record_id":"b","values":{"title":"B"}}
        ] },
        { "op":"table.insert_records", "source_id":"t", "records":[
            {"record_id":"one","values":{"title":"1","group":"a"}},
            {"record_id":"two","values":{"title":"2","group":"b"}}
        ] },
    ]));
    let pick = |id: &str, version: u64| json!({ "op":"table.set_values", "source_id":"groups",
        "values":[{"record_id":"a","field_id":"pick","value":id,"expect":{"rev":version}}] });
    let has_pick = |ws: &MemWorkspace| ws.store.records[&("groups".into(), "a".into())].values.contains_key("pick");
    let wrong = ws.fail(json!([pick("two", rev)]));
    assert_eq!(code(&wrong), "INVALID_SCHEMA", "{wrong}");
    let remove = json!([{ "op":"table.delete_records","source_id":"t","records":[{"record_id":"one","expect":{"rev":rev}}] }]);
    let limited = Access::granted("bob", CapSet(Cap::Read as u16 | Cap::Delete as u16), []);
    let denied = ws.commit_with(&limited, &ws.env("bob","human",None,false), &MemWorkspace::request(remove.clone())).unwrap_err().to_json();
    assert_eq!(code(&denied), "PERMISSION_DENIED", "{denied}");
    assert!(has_pick(&ws));
    let deleted = ws.ok(remove);
    assert!(!has_pick(&ws));
    assert_eq!(ws.history.last().unwrap()[1].op["op"], "table.unset_values");
    ws.undo(deleted).unwrap_or_else(|e| panic!("{}", e.to_json()));
    assert!(has_pick(&ws));
    ws.ok(json!([{ "op":"table.set_values", "source_id":"t",
        "values":[{"record_id":"one","field_id":"group","value":"b","expect":{"rev":rev}}] }]));
    assert!(!has_pick(&ws));
    assert_eq!(code(&ws.fail(json!([pick("one",rev)]))), "REVISION_CONFLICT");
}

#[test]
fn two_tree_tables_of_one_commit_are_judged_each_on_its_own() {
    let mut ws = ws();
    let mut other = table("u", Some(json!({ "parent_field": "parent" })));
    other["order_key"] = json!("c");
    ws.ok(json!([other]));
    let into = |t: &str, rows: &[(&str, Option<&str>)]| {
        let mut op = insert(rows);
        op["source_id"] = json!(t);
        op
    };
    // the same record ids, the parents the other way round
    ws.ok(json!([into("t", &[("a", None), ("b", Some("a")), ("c", Some("b"))]), into("u", &[("c", None), ("b", Some("c")), ("a", Some("b"))])]));
    let set = |t: &str, r: &str, p: &str| json!({ "op": "table.set_values", "source_id": t, "values": [{ "record_id": r, "field_id": "parent", "value": p, "expect": { "rev": 3 } }] });
    // c under a is fine in `t`, a cycle in `u`
    ws.ok(json!([set("t", "c", "a"), set("u", "a", "c")]));
    assert_eq!(sub(&ws.fail(json!([set("t", "b", "a"), { "op": "table.set_values", "source_id": "u", "values": [{ "record_id": "c", "field_id": "parent", "value": "a", "expect": { "rev": 0 } }] }]))), "TREE_CYCLE");
}
