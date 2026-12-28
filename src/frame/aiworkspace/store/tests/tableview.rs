//! A table's view part (Table 内核与扩展 TODO P0.1, P0.2): derived columns of a table with records, a table whose rows
//! are a query's result, one layer of dependency, what the SQL may read, and what stays read-only.

mod common;
use common::*;
use serde_json::{json, Value};

fn place_ref(id: &str) -> Value {
    json!({ "entity_id": "places", "selector": { "kind": "table_record", "record_id": id } })
}

fn insert(table: &str, rows: &[(&str, Value)]) -> Value {
    json!({ "op": "table.insert_records", "source_id": table, "records": rows.iter().map(|(id, v)| json!({ "record_id": id, "values": v })).collect::<Vec<_>>() })
}

fn trip(ws: &mut aiworkspace_store::Workspace) {
    let table = |id: &str, name: &str, payload: Value| json!({ "op": "entity.create", "entity_id": id, "type_id": "buckyos.table-source", "parent_id": "data", "order_key": id, "name": name, "payload": payload });
    ok(ws, &alice(), json!([
        table("places", "地点", json!({ "fields": [
            { "field_id": "title", "name": "名称", "type": "text" },
            { "field_id": "address", "name": "地址", "type": "text", "nullable": true },
            { "field_id": "category", "name": "分类", "type": "select", "options": [{ "option_id": "food", "label": "餐饮", "color": "orange" }, { "option_id": "sight", "label": "景点" }] } ] })),
        table("media", "地点素材", json!({ "fields": [
            { "field_id": "title", "name": "标题", "type": "text" },
            { "field_id": "place", "name": "地点", "type": "object_ref", "ref_purpose": "record", "ref_table": "places" },
            { "field_id": "role", "name": "用途", "type": "select", "options": [{ "option_id": "cover", "label": "封面" }, { "option_id": "other", "label": "其他" }] },
            { "field_id": "priority", "name": "优先级", "type": "number", "nullable": true } ] })),
        table("plan", "行程", json!({
            "fields": [
                { "field_id": "title", "name": "标题", "type": "text" },
                { "field_id": "place", "name": "地点", "type": "object_ref", "ref_purpose": "record", "ref_table": "places", "nullable": true },
                { "field_id": "day", "name": "第几天", "type": "number" },
                { "field_id": "place_address", "name": "地点地址", "type": "text", "nullable": true },
                { "field_id": "place_kind", "name": "地点分类", "type": "select", "options": [], "nullable": true },
                { "field_id": "cover", "name": "封面素材", "type": "text", "nullable": true },
                { "field_id": "cover_place", "name": "封面地点", "type": "object_ref", "ref_purpose": "record", "ref_table": "places", "nullable": true } ],
            "view": {
                "tables": { "places": { "entity_id": "places" }, "media": { "entity_id": "media", "columns": { "name": "title", "place": "place", "role": "role", "priority": "priority" } } },
                "columns": {
                    "place_address": "(SELECT l.address FROM places AS l WHERE l._id = self.place)",
                    "place_kind": "(SELECT l.\"category#raw\" FROM places AS l WHERE l._id = self.place)",
                    "cover": "(SELECT m.name FROM media AS m WHERE m.place = self.place AND m.\"role#raw\" = 'cover' ORDER BY m.priority DESC NULLS LAST, m._id ASC LIMIT 1)",
                    "cover_place": "(SELECT m.\"place#raw\" FROM media AS m WHERE m.place = self.place AND m.\"role#raw\" = 'cover' ORDER BY m.priority DESC NULLS LAST, m._id ASC LIMIT 1)" },
                "options": { "place_kind": { "table": "places", "field_id": "category" } } } })),
        table("visits", "到访次数", json!({
            "data_mode": "view",
            "fields": [
                { "field_id": "place", "name": "地点", "type": "object_ref", "ref_purpose": "record", "ref_table": "places" },
                { "field_id": "visits", "name": "次数", "type": "number" } ],
            "view": {
                "tables": { "stops": { "entity_id": "plan" } },
                "row_key": ["place"],
                "sql": "SELECT min(\"place#raw\") AS place, COUNT(*) AS visits FROM stops WHERE stops.place IS NOT NULL GROUP BY stops.place" } })),
    ]));
    ok(ws, &alice(), json!([
        json!({ "op": "entity.create", "entity_id": "s-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "a", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "s" } }),
        json!({ "op": "entity.create", "entity_id": "s", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "a", "name": "画布", "payload": { "kind": "surface", "layout": { "mode": "free" }, "content_folder_id": "s-content" } }),
        insert("places", &[("east", json!({ "title": "东山", "address": "京都市东山区", "category": "sight" })), ("ramen", json!({ "title": "拉面店", "category": "food" })), ("lake", json!({ "title": "琵琶湖", "address": "滋贺县", "category": "sight" }))]),
        insert("media", &[
            ("m1", json!({ "title": "春日东山", "place": place_ref("east"), "role": "cover", "priority": 1 })),
            ("m2", json!({ "title": "东山夜景", "place": place_ref("east"), "role": "cover", "priority": 5 })),
            ("m3", json!({ "title": "菜单", "place": place_ref("ramen"), "role": "other" })),
            ("m4", json!({ "title": "湖边", "place": place_ref("lake"), "role": "cover" })),
            ("m0", json!({ "title": "湖心", "place": place_ref("lake"), "role": "cover" })) ]),
        insert("plan", &[
            ("p1", json!({ "title": "上午东山", "place": place_ref("east"), "day": 2 })),
            ("p2", json!({ "title": "午饭", "place": place_ref("ramen"), "day": 2 })),
            ("p3", json!({ "title": "傍晚东山", "place": place_ref("east"), "day": 4 })),
            ("p4", json!({ "title": "自由活动", "day": 3 })),
            ("p5", json!({ "title": "游湖", "place": place_ref("lake"), "day": 5 })) ]),
    ]));
}

fn workspace() -> (Env, std::sync::Arc<std::sync::Mutex<aiworkspace_store::Workspace>>) {
    let env = env();
    let id = env.svc.create_workspace(&alice(), "Trip", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let h = env.svc.workspace(&id).unwrap();
    trip(&mut h.lock().unwrap());
    (env, h)
}

fn rows(q: &Value) -> Vec<Value> {
    q["rows"].as_array().unwrap().clone()
}

fn set_view(ws: &mut aiworkspace_store::Workspace, table: &str, view: Value) -> Value {
    let rev = ws.read(&alice(), table, None).unwrap()["content"]["key_revs"]["view"].as_u64().unwrap_or(0);
    commit(ws, &alice(), json!([{ "op": "entity.set_keys", "entity_id": table, "keys": [{ "key": "view", "value": view, "expect": { "rev": rev } }] }]))
}

#[test]
fn derived_columns_follow_the_tables_they_read() {
    let (_env, h) = workspace();
    let mut ws = h.lock().unwrap();
    let all = r#"SELECT _id, "地点", "地点地址", "地点分类", "地点分类#raw", "封面素材", "封面地点" FROM plan ORDER BY _id"#;
    let q = sql(&ws, &alice(), all).unwrap();
    assert_eq!(rows(&q), vec![
        json!(["p1", "east", "京都市东山区", "景点", "sight", "东山夜景", "east"]),
        json!(["p2", "ramen", null, "餐饮", "food", null, null]),
        json!(["p3", "east", "京都市东山区", "景点", "sight", "东山夜景", "east"]),
        json!(["p4", null, null, null, null, null, null]),
        json!(["p5", "lake", "滋贺县", "景点", "sight", "湖心", "lake"]),
    ], "{q}");
    assert!(q.get("diagnostics").is_none(), "{q}");
    // the result is as new as the table's definition and the tables it reads
    let read = q["read"].as_array().unwrap();
    assert_eq!(read[0]["entity_id"], "plan");
    assert!(read[0]["meta_rev"].is_u64(), "{q}");
    let through: Vec<&str> = read.iter().filter(|r| r["through"] == "plan").map(|r| r["entity_id"].as_str().unwrap()).collect();
    assert_eq!(through, vec!["media", "places"], "{q}");
    // the native record carries the derived values; a filter, a sort and a group read them like any field
    let q = sql(&ws, &alice(), "SELECT _record FROM plan WHERE _id = 'p1'").unwrap();
    let rec: Value = serde_json::from_str(q["rows"][0][0].as_str().unwrap()).unwrap();
    assert_eq!(rec["values"]["place_address"], "京都市东山区");
    assert_eq!(rec["values"]["cover_place"]["selector"]["record_id"], "east");
    assert!(rec["revs"].get("place_address").is_none(), "a derived value has no version of its own: {rec}");
    ok(&mut ws, &alice(), json!([{ "op": "entity.create", "entity_id": "plan-east", "type_id": "buckyos.cell", "parent_id": "s", "order_key": "x1",
        "placement": { "x": 0, "y": 0, "w": 400, "h": 300 },
        "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "plan" },
                     "filter": { "op": "cmp", "field_id": "place_kind", "operator": "eq", "value": "sight" },
                     "sorts": [{ "field_id": "cover", "direction": "asc" }, { "field_id": "day", "direction": "desc" }] } }]));
    assert_eq!(view_ids(&ws, &alice(), "plan-east").unwrap(), vec!["p3", "p1", "p5"]);
    // changing the cover of the place changes both visits; the plan itself is not written
    let plan_rev = meta(&ws, &alice(), "plan")["content_rev"].clone();
    let m1 = ws.read(&alice(), "media", Some(&json!({ "kind": "table_cell", "record_id": "m1", "field_id": "priority" }))).unwrap()["content"]["rev"].as_u64().unwrap();
    ok(&mut ws, &alice(), json!([{ "op": "table.set_values", "source_id": "media", "values": [{ "record_id": "m1", "field_id": "priority", "value": 9, "expect": { "rev": m1 } }] }]));
    let q = sql(&ws, &alice(), r#"SELECT "封面素材" FROM plan WHERE "地点" = 'east' ORDER BY _id"#).unwrap();
    assert_eq!(rows(&q), vec![json!(["春日东山"]), json!(["春日东山"])]);
    assert_eq!(meta(&ws, &alice(), "plan")["content_rev"], plan_rev);
    // the SQL names fields by id: renaming a field of a bound table changes nothing
    let def_rev = ws.read(&alice(), "places", Some(&json!({ "kind": "table_field", "field_id": "address" }))).unwrap()["content"]["def_rev"].clone();
    ok(&mut ws, &alice(), json!([{ "op": "table.update_field", "source_id": "places", "field_id": "address", "changes": { "name": "详细地址" }, "expect": { "rev": def_rev } }]));
    assert_eq!(sql(&ws, &alice(), r#"SELECT "地点地址" FROM plan WHERE _id = 'p5'"#).unwrap()["rows"][0][0], "滋贺县");
    // own fields are edited as ever; a derived column is nobody's to write
    let rev = ws.read(&alice(), "plan", Some(&json!({ "kind": "table_cell", "record_id": "p4", "field_id": "place" }))).unwrap()["content"]["rev"].as_u64().unwrap();
    ok(&mut ws, &alice(), json!([{ "op": "table.set_values", "source_id": "plan", "values": [{ "record_id": "p4", "field_id": "place", "value": place_ref("lake"), "expect": { "rev": rev } }] }]));
    assert_eq!(sql(&ws, &alice(), r#"SELECT "地点地址", "封面素材" FROM plan WHERE _id = 'p4'"#).unwrap()["rows"][0], json!(["滋贺县", "湖心"]));
    for bad in [
        json!([{ "op": "table.set_values", "source_id": "plan", "values": [{ "record_id": "p4", "field_id": "place_address", "value": "x" }] }]),
        json!([insert("plan", &[("p9", json!({ "title": "x", "day": 1, "cover": "y" }))])]),
    ] {
        let r = commit(&mut ws, &alice(), bad);
        assert_eq!((code(&r), r["error"]["sub_code"].as_str().or(r["sub_code"].as_str())), ("INVALID_OPERATION", Some("FIELD_READ_ONLY")), "{r}");
    }
}

#[test]
fn a_table_without_records_is_a_query() {
    let (_env, h) = workspace();
    let mut ws = h.lock().unwrap();
    let q = sql(&ws, &alice(), r#"SELECT _id, "地点", "次数", _rev, _created_seq, _record FROM visits ORDER BY "次数" DESC, _id"#).unwrap();
    let got = rows(&q);
    assert_eq!(got.iter().map(|r| json!([r[0], r[1], r[2], r[3], r[4]])).collect::<Vec<_>>(), vec![json!(["east", "east", 2, null, null]), json!(["lake", "lake", 1, null, null]), json!(["ramen", "ramen", 1, null, null])], "{q}");
    let rec: Value = serde_json::from_str(got[0][5].as_str().unwrap()).unwrap();
    assert_eq!(rec, json!({ "record_id": "east", "values": { "place": { "entity_id": "places", "selector": { "kind": "table_record", "record_id": "east" }, "version": { "mode": "live_head" } }, "visits": 2 } }));
    let through: Vec<&str> = q["read"].as_array().unwrap().iter().filter(|r| r["through"] == "visits").map(|r| r["entity_id"].as_str().unwrap()).collect();
    assert_eq!(through, vec!["plan"]);
    // a table Block shows it like any table
    ok(&mut ws, &alice(), json!([{ "op": "entity.create", "entity_id": "visits-1", "type_id": "buckyos.cell", "parent_id": "s", "order_key": "x2",
        "placement": { "x": 0, "y": 0, "w": 400, "h": 300 },
        "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "visits" }, "filter": { "op": "cmp", "field_id": "visits", "operator": "gte", "value": 2 } } }]));
    assert_eq!(view_ids(&ws, &alice(), "visits-1").unwrap(), vec!["east"]);
    // its rows are nobody's to write; the declaration of its columns is the table's own
    for bad in [
        json!([insert("visits", &[("v1", json!({ "visits": 3 }))])]),
        json!([{ "op": "table.set_values", "source_id": "visits", "values": [{ "record_id": "east", "field_id": "visits", "value": 9 }] }]),
        json!([{ "op": "table.delete_records", "source_id": "visits", "record_ids": ["east"] }]),
        json!([{ "op": "table.add_field", "source_id": "visits", "field": { "field_id": "x", "name": "x", "type": "number" }, "backfill": { "value": 1 } }]),
    ] {
        let r = commit(&mut ws, &alice(), bad.clone());
        assert_eq!((code(&r), r["error"]["sub_code"].as_str().or(r["sub_code"].as_str())), ("INVALID_OPERATION", Some("SOURCE_READ_ONLY")), "{bad}: {r}");
    }
    assert_eq!(sql(&ws, &alice(), "SELECT count(*) FROM visits").unwrap()["rows"][0][0], 3);
    // a row key that repeats tells rows apart by their order; without one the rows are numbered
    assert_eq!(set_view(&mut ws, "visits", json!({ "tables": { "stops": { "entity_id": "plan" } }, "row_key": ["place"], "sql": "SELECT \"place#raw\" AS place, day AS visits FROM stops WHERE place IS NOT NULL ORDER BY _id" }))["status"], "accepted");
    let mut ids: Vec<String> = rows(&sql(&ws, &alice(), "SELECT _id FROM visits").unwrap()).iter().map(|r| r[0].as_str().unwrap().to_string()).collect();
    ids.sort();
    assert_eq!(ids, vec!["east", "east~2", "lake", "ramen"]);
    assert_eq!(set_view(&mut ws, "visits", json!({ "tables": { "stops": { "entity_id": "plan" } }, "sql": "SELECT NULL AS place, day AS visits FROM stops" }))["status"], "accepted");
    assert_eq!(sql(&ws, &alice(), "SELECT count(DISTINCT _id), count(*), count(\"地点\") FROM visits").unwrap()["rows"][0], json!([5, 5, 0]));
    // a result column the SELECT does not give is named
    assert_eq!(set_view(&mut ws, "visits", json!({ "tables": { "stops": { "entity_id": "plan" } }, "sql": "SELECT count(*) AS visits FROM stops" }))["status"], "accepted");
    let e = sql(&ws, &alice(), "SELECT * FROM visits").unwrap_err();
    assert_eq!((e.code.as_str(), e.sub), ("INVALID_SCHEMA", Some("VIEW_INVALID")), "{e}");
    assert!(e.detail.contains("q.place"), "{e}");
}

#[test]
fn a_view_reads_the_tables_it_binds_and_nothing_else() {
    let (_env, h) = workspace();
    let mut ws = h.lock().unwrap();
    // refused where it is saved: a second statement, a comment, a parameter, unbalanced parentheses
    for bad in ["1; SELECT 2", "1 -- x", "(SELECT ?)", "1) , (2", "(1"] {
        let r = set_view(&mut ws, "plan", json!({ "tables": { "places": { "entity_id": "places" } }, "columns": { "place_address": bad } }));
        assert_eq!(code(&r), "INVALID_SCHEMA", "{bad}: {r}");
    }
    // one layer: no table without records, no derived column of a bound table, not the table itself
    let r = set_view(&mut ws, "plan", json!({ "tables": { "v": { "entity_id": "visits" } }, "columns": { "place_address": "(SELECT count(*) FROM v)" } }));
    assert_eq!((code(&r), r["error"]["sub_code"].as_str().or(r["sub_code"].as_str())), ("INVALID_SCHEMA", Some("VIEW_DEPENDENCY")), "{r}");
    let r = set_view(&mut ws, "plan", json!({ "tables": { "me": { "entity_id": "plan" } }, "columns": { "place_address": "(SELECT count(*) FROM me)" } }));
    assert_eq!(code(&r), "INVALID_SCHEMA", "{r}");
    let r = set_view(&mut ws, "plan", json!({ "tables": { "gone": { "entity_id": "nope" } }, "columns": { "place_address": "(SELECT count(*) FROM gone)" } }));
    assert_eq!(code(&r), "REFERENCE_BROKEN", "{r}");
    let r = set_view(&mut ws, "plan", json!({ "columns": { "nope": "1" } }));
    assert_eq!(code(&r), "INVALID_SCHEMA", "{r}");
    // what SQLite refuses when the table is read leaves that column empty and says why; the others are computed
    assert_eq!(set_view(&mut ws, "plan", json!({
        "tables": { "places": { "entity_id": "places" }, "m": { "entity_id": "media" }, "other": { "entity_id": "plan-other" } },
        "columns": {
            "place_address": "(SELECT l.address FROM places AS l WHERE l._id = self.place)",
            "place_kind": "(SELECT values_json FROM main.table_records LIMIT 1)",
            "cover": "(SELECT a, b FROM (SELECT 1 AS a, 2 AS b))",
            "cover_place": "(SELECT l.place_address FROM other AS l LIMIT 1)" } }))["status"], "rejected", "the bound table must exist");
    ok(&mut ws, &alice(), json!([{ "op": "entity.create", "entity_id": "plan-other", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "zz", "name": "别的行程",
        "payload": { "fields": [{ "field_id": "title", "name": "标题", "type": "text" }, { "field_id": "place_address", "name": "地址", "type": "text", "nullable": true }],
                     "view": { "columns": { "place_address": "upper(self.title)" } } } }]));
    assert_eq!(set_view(&mut ws, "plan", json!({
        "tables": { "places": { "entity_id": "places" }, "m": { "entity_id": "media" }, "other": { "entity_id": "plan-other" } },
        "columns": {
            "place_address": "(SELECT l.address FROM places AS l WHERE l._id = self.place)",
            "place_kind": "(SELECT values_json FROM main.table_records LIMIT 1)",
            "cover": "(SELECT a, b FROM (SELECT 1 AS a, 2 AS b))",
            "cover_place": "(SELECT l.place_address FROM other AS l LIMIT 1)" } }))["status"], "accepted");
    let q = sql(&ws, &alice(), r#"SELECT "地点地址", "地点分类", "封面素材", "封面地点" FROM plan WHERE _id = 'p1'"#).unwrap();
    assert_eq!(q["rows"][0], json!(["京都市东山区", null, null, null]), "{q}");
    let said: std::collections::BTreeMap<&str, &str> = q["diagnostics"].as_array().unwrap().iter().map(|d| (d["field_id"].as_str().unwrap(), d["message"].as_str().unwrap())).collect();
    assert!(said["place_kind"].contains("only the tables of view.tables"), "{q}");
    assert!(said["cover"].contains("column"), "{q}");
    assert!(said["cover_place"].contains("place_address"), "a bound table gives its own fields only: {q}");
    // the table of the query itself is not the view's to read either, whatever the query names
    assert_eq!(set_view(&mut ws, "plan", json!({ "tables": { "places": { "entity_id": "places" } }, "columns": { "cover": "(SELECT count(*) FROM media)", "place_kind": "(SELECT count(*) FROM t)" } }))["status"], "accepted");
    let q = ws.query(&alice(), &json!({ "sql": "SELECT p.\"封面素材\", p.\"地点分类\", (SELECT count(*) FROM t) FROM plan AS p WHERE p._id = 'p1'", "tables": { "t": "media", "media": "media", "plan": "plan" } })).unwrap();
    assert_eq!(q["rows"][0], json!([null, null, 5]), "{q}");
    assert_eq!(q["diagnostics"].as_array().unwrap().len(), 2, "{q}");
}

#[test]
fn a_reader_without_the_bound_table() {
    let (_env, h) = workspace();
    let mut ws = h.lock().unwrap();
    for id in ["plan", "visits", "media"] {
        ws.grant(&alice(), "bob", Some(id), &["read".into()]).unwrap();
    }
    // the derived columns that need the table are empty, the rest of the table is there
    let q = sql(&ws, &bob(), r#"SELECT _id, "标题", "地点地址", "封面素材" FROM plan WHERE _id = 'p1'"#).unwrap();
    assert_eq!(q["rows"][0], json!(["p1", "上午东山", null, "东山夜景"]), "{q}");
    let d = q["diagnostics"].as_array().unwrap();
    assert!(d.iter().any(|d| d["kind"] == "view_dependency" && d["alias"] == "places" && d["reason"] == "unreadable"), "{q}");
    // a table without records reads the body of what it binds: plan is readable, so it is there
    assert_eq!(sql(&ws, &bob(), "SELECT count(*) FROM visits").unwrap()["rows"][0][0], 3);
    ws.revoke(&alice(), "bob", Some("plan")).unwrap();
    let e = sql(&ws, &bob(), "SELECT count(*) FROM visits").unwrap_err();
    assert_eq!(e.code.as_str(), "DEPENDENCY_UNAVAILABLE", "{e}");
    assert_eq!(e.data.as_ref().unwrap()["target"]["entity_id"], "plan");
    // a table a view part binds is shown by it: it is not deleted from under the view
    let life = ws.read(&alice(), "media", None).unwrap()["life_rev"].clone();
    let r = commit(&mut ws, &alice(), json!([{ "op": "entity.delete", "entity_id": "media", "expect": { "rev": life } }]));
    assert_eq!(code(&r), "REFERENCE_BROKEN", "{r}");
    assert_eq!(r["errors"][0]["data"]["referrers"][0]["entity_id"], "plan", "{r}");
}

#[test]
fn copies_keep_the_view_part() {
    let (env, h) = workspace();
    let id = h.lock().unwrap().workspace_id.clone();
    let covers = r#"SELECT _id, "地点地址", "封面素材" FROM plan WHERE "地点" = 'east' ORDER BY _id"#;
    let expect = vec![json!(["p1", "京都市东山区", "东山夜景"]), json!(["p3", "京都市东山区", "东山夜景"])];
    // a clone of the workspace: every table is copied, and each view reads the copies
    let cloned = env.svc.clone_workspace(&alice(), &id).unwrap();
    let copy = env.svc.workspace(cloned["workspace_id"].as_str().unwrap()).unwrap();
    {
        let mut copy = copy.lock().unwrap();
        assert_eq!(rows(&sql(&copy, &alice(), covers).unwrap()), expect);
        let view = copy.read(&alice(), "plan", None).unwrap()["content"]["payload"]["view"].clone();
        assert_eq!(view["tables"]["media"], json!({ "entity_id": "media", "columns": { "name": "title", "place": "place", "role": "role", "priority": "priority" } }), "{view}");
        assert!(view["columns"]["cover"].as_str().unwrap().contains("FROM media AS m"), "the SQL and its aliases are kept: {view}");
        let q = sql(&copy, &alice(), r#"SELECT "地点", "次数" FROM visits ORDER BY 2 DESC, 1"#).unwrap();
        assert_eq!(rows(&q), vec![json!(["east", 2]), json!(["lake", 1]), json!(["ramen", 1])], "{q}");
        // the copy's own data decides: the original does not follow
        let m2 = copy.read(&alice(), "media", Some(&json!({ "kind": "table_record", "record_id": "m2" }))).unwrap()["content"]["rev"].as_u64().unwrap();
        ok(&mut copy, &alice(), json!([{ "op": "table.delete_records", "source_id": "media", "records": [{ "record_id": "m2", "expect": { "rev": m2 } }] }]));
        assert_eq!(rows(&sql(&copy, &alice(), covers).unwrap())[0][2], "春日东山");
    }
    let mut ws = h.lock().unwrap();
    assert_eq!(rows(&sql(&ws, &alice(), covers).unwrap()), expect);
    // a copy of one table in the same workspace binds the tables the original binds
    ok(&mut ws, &alice(), json!([
        { "op": "entity.clone", "entity_id": "plan", "new_entity_id": "plan2", "parent_id": "data", "order_key": "plan2", "name": "行程 2" },
        { "op": "entity.clone", "entity_id": "visits", "new_entity_id": "visits2", "parent_id": "data", "order_key": "visits2", "name": "到访次数 2" },
    ]));
    let q = sql(&ws, &alice(), r#"SELECT _id, "地点地址", "封面素材" FROM plan2 WHERE "地点" = 'east' ORDER BY _id"#).unwrap();
    assert_eq!(rows(&q), expect, "{q}");
    let q = sql(&ws, &alice(), r#"SELECT "次数" FROM visits2 WHERE "地点" = 'east'"#).unwrap();
    assert_eq!(rows(&q), vec![json!([2])], "{q}");
    assert_eq!(ws.read(&alice(), "visits2", None).unwrap()["content"]["payload"]["data_mode"], "view");
    // the tables a copy binds cannot go while it reads them
    let r = commit(&mut ws, &alice(), json!([{ "op": "entity.delete", "entity_id": "media" }]));
    assert_ne!(r["status"], "accepted", "{r}");
}

/// A thousand visits against a thousand pictures (Table 内核与扩展 TODO P0.5): the derived columns of every row are
/// read well inside the query's time limit, whole table and one page alike.
#[test]
fn a_thousand_visits_read_a_thousand_pictures_in_time() {
    let (_env, h) = workspace();
    let mut ws = h.lock().unwrap();
    let chunk = |table: &str, rows: Vec<(String, Value)>| {
        let rows: Vec<(&str, Value)> = rows.iter().map(|(id, v)| (id.as_str(), v.clone())).collect();
        insert(table, &rows)
    };
    for start in (0..200).step_by(100) {
        let rows = (start..start + 100).map(|i| (format!("pl{i:04}"), json!({ "title": format!("地点 {i}"), "address": format!("第 {i} 街"), "category": if i % 2 == 0 { "food" } else { "sight" } }))).collect();
        ok(&mut ws, &alice(), json!([chunk("places", rows)]));
    }
    for start in (0..1000).step_by(100) {
        let media = (start..start + 100).map(|i| (format!("md{i:04}"), json!({ "title": format!("图 {i}"), "place": place_ref(&format!("pl{:04}", i % 200)), "role": if i % 3 == 0 { "other" } else { "cover" }, "priority": i % 7 }))).collect();
        let plan = (start..start + 100).map(|i| (format!("st{i:04}"), json!({ "title": format!("行程 {i}"), "place": place_ref(&format!("pl{:04}", (i * 7) % 200)), "day": i % 9 + 1 }))).collect();
        ok(&mut ws, &alice(), json!([chunk("media", media), chunk("plan", plan)]));
    }
    let limit = std::time::Duration::from_millis(aiworkspace_store::sql::MAX_MILLIS);
    let timed = |text: &str| {
        let at = std::time::Instant::now();
        let q = sql(&ws, &alice(), text).unwrap();
        (q, at.elapsed())
    };
    let (q, whole) = timed(r#"SELECT COUNT(*), COUNT("地点地址"), COUNT("封面素材"), COUNT("封面地点") FROM plan"#);
    assert_eq!(q["rows"][0], json!([1005, 1003, 1003, 1003]), "{q}");
    let (q, page) = timed(r#"SELECT _id, "地点地址", "地点分类", "封面素材", "封面地点" FROM plan WHERE "地点分类#raw" = 'food' ORDER BY "第几天" DESC, _id LIMIT 200"#);
    assert_eq!(rows(&q).len(), 200, "{q}");
    eprintln!("1005 visits, 1005 pictures, 203 places: every derived column {whole:?}; a filtered, sorted page of 200 {page:?}");
    assert!(whole < limit && page < limit, "{whole:?} {page:?}");
}
