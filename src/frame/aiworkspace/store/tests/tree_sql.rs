//! Tree views, relative dates, people and record references in SQL (树形表格 TODO H3, H7; 待办与日历 TODO R3, R5): the
//! compiled view SQL against the core evaluator row for row — the tree order with its depth, children and context
//! columns over good and broken data, conditions, sorts and groups over relative values with a known and an unknown
//! base date and in the reader's zone — and what an Agent writes by hand (`WITH RECURSIVE`, `"<field>@rel"`, `tz`).

mod common;
use aiworkspace_core::filter::{run_query_in, QuerySpec};
use aiworkspace_core::sqlview::{compile_view, Projection, ViewDef};
use aiworkspace_store::zones::TzZones;
use aiworkspace_store::{CommitOpts, Workspace};
use common::*;
use serde_json::{json, Value};

const PLAN: &str = "\"/data/计划\"";

fn plan_fields(order_field: bool) -> Value {
    let mut fields = json!([
        { "field_id": "title", "name": "标题", "type": "text" },
        { "field_id": "parent", "name": "上级", "type": "object_ref", "ref_purpose": "record", "ref_table": "plan", "nullable": true },
        { "field_id": "n", "name": "数量", "type": "number", "nullable": true },
        { "field_id": "who", "name": "负责人", "type": "person", "multiple": true, "nullable": true },
        { "field_id": "lead", "name": "牵头", "type": "person", "nullable": true },
        { "field_id": "due", "name": "截止", "type": "date", "nullable": true },
        { "field_id": "at", "name": "时刻", "type": "datetime", "nullable": true },
        { "field_id": "kind", "name": "类别", "type": "select", "nullable": true, "options": [{ "option_id": "a", "label": "甲", "color": "#2e9d5b", "icon": "check" }, { "option_id": "b", "label": "乙" }] }
    ]);
    if order_field {
        fields.as_array_mut().unwrap().push(json!({ "field_id": "order", "name": "顺序", "type": "text", "nullable": true }));
    }
    fields
}

fn workspace(env: &Env) -> std::sync::Arc<std::sync::Mutex<Workspace>> {
    let id = env.svc.create_workspace(&alice(), "树", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    env.svc.workspace(&id).unwrap()
}

fn create_plan(ws: &mut Workspace, order_field: bool, base: Option<Value>) {
    let mut payload = json!({ "fields": plan_fields(order_field), "tree": { "parent_field": "parent" } });
    if order_field {
        payload["tree"]["order_field"] = json!("order");
    }
    if let Some(b) = base {
        payload["base_date"] = b;
    }
    ok(ws, &alice(), json!([{ "op": "entity.create", "entity_id": "plan", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "p", "name": "计划", "payload": payload }]));
}

/// A commit that runs no admission rule, as an import does: the way broken trees get into a table.
fn import(ws: &mut Workspace, ops: Value) {
    let req = request(ws, ops);
    let r = ws.commit(&req, &alice(), &CommitOpts { internal: true, import: true, ..Default::default() });
    assert_eq!(r["status"], "accepted", "{r}");
}

fn records(ws: &mut Workspace, rows: Vec<Value>) {
    for chunk in rows.chunks(400) {
        import(ws, json!([{ "op": "table.insert_records", "source_id": "plan", "records": chunk }]));
    }
}

/// A forest of `n` records, four levels deep, with values spread over every field; then what admission would refuse:
/// a cycle with a tail, a self parent, a parent that is gone, a chain of 70.
fn forest(ws: &mut Workspace, n: usize, order_field: bool) {
    let people = ["did:bns:alice", "did:bns:bob", "did:bns:carol"];
    let mut rows = Vec::new();
    for i in 0..n {
        let mut v = json!({ "title": format!("项{i:03}") });
        // a parent among the earlier records: roots every seventh
        if i % 7 != 0 && i > 0 {
            v["parent"] = json!(format!("r{:03}", (i * 5 + 3) % i));
        }
        if i % 4 != 0 {
            v["n"] = json!((i * 37) % 11);
        }
        match i % 5 {
            0 => {}
            1 => v["who"] = json!([people[i % 3]]),
            2 => v["who"] = json!([people[i % 3], people[(i + 1) % 3]]),
            3 => v["who"] = json!([]),
            _ => v["lead"] = json!(people[(i / 5) % 3]),
        }
        if i % 3 == 0 {
            v["kind"] = json!(if i % 2 == 0 { "a" } else { "b" });
        }
        if order_field && i % 6 != 0 {
            v["order"] = json!(format!("a{}", (i * 11) % 13));
        }
        rows.push(json!({ "record_id": format!("r{i:03}"), "values": v }));
    }
    // the chain under r001 keeps four levels honest; depth comes from the parents above
    let rec = |id: &str, parent: Option<&str>, n: i64| {
        let mut v = json!({ "title": id, "n": n });
        if let Some(p) = parent {
            v["parent"] = json!(p);
        }
        json!({ "record_id": id, "values": v })
    };
    rows.extend([rec("cy-c", Some("cy-b"), 3), rec("cy-b", Some("cy-d"), 9), rec("cy-d", Some("cy-c"), 1), rec("cy-tail", Some("cy-d"), 5), rec("cy-leaf", Some("cy-tail"), 2)]);
    rows.push(rec("self", Some("self"), 4));
    rows.push(rec("self-kid", Some("self"), 6));
    rows.extend([rec("orphan-parent", None, 1), rec("orphan", Some("orphan-parent"), 8), rec("orphan-kid", Some("orphan"), 2)]);
    for i in 0..70 {
        rows.push(rec(&format!("deep{i:02}"), (i > 0).then(|| format!("deep{:02}", i - 1)).as_deref(), (i % 10) as i64));
    }
    records(ws, rows);
    let rev = ws.read(&alice(), "plan", Some(&json!({ "kind": "table_record", "record_id": "orphan-parent" }))).unwrap()["content"]["rev"].clone();
    import(ws, json!([{ "op": "table.delete_records", "source_id": "plan", "records": [{ "record_id": "orphan-parent", "expect": { "rev": rev } }] }]));
}

type TreeRow = (String, i64, bool, bool);

/// The evaluator's rows of a view: `(id, depth, has_children, context)` (flat rows: depth −1), its total and groups.
fn evaluated(ws: &Workspace, view: &Value, viewer: Option<&str>) -> (Vec<TreeRow>, u64, Option<Value>) {
    let def = ViewDef::of_params(view);
    let spec = QuerySpec { limit: 100_000, best_effort: true, filter: def.filter.clone(), sorts: def.sorts.clone(), group: def.group.clone(), row_order: def.row_order.clone(), tree: def.as_tree, ..Default::default() };
    let out = ws.read_ctx(|ctx| run_query_in(ctx, &ctx.entity("plan")?.unwrap(), &spec, &TzZones::of(viewer))).unwrap();
    let rows = out["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let t = &r["tree"];
            (r["record_id"].as_str().unwrap().to_string(), t["depth"].as_i64().unwrap_or(-1), t["has_children"] == json!(true), t["context"] == json!(true))
        })
        .collect();
    (rows, out["total"].as_u64().unwrap(), out.get("groups").cloned())
}

/// The same view through its compiled SQL, as `doc.query` runs it for alice.
fn compiled(ws: &Workspace, view: &Value, viewer: Option<&str>) -> (Vec<TreeRow>, u64, Option<Value>, String) {
    let access = ws.access(&alice()).unwrap();
    let (c, tree) = ws
        .read_ctx(|ctx| {
            let table = ctx.entity("plan")?.unwrap();
            let def = ViewDef::of_params(view).of_table(ctx, &access, &table, viewer)?;
            let fields = aiworkspace_core::filter::live_fields(ctx, "plan")?;
            let tree = def.tree.is_some() && def.group.is_none();
            compile_view(PLAN, &fields, &def, Projection::Display).map(|c| (c, tree))
        })
        .unwrap();
    let mut params = json!({ "sql": c.sql, "params": c.params, "max_rows": 5000 });
    if let Some(tz) = viewer {
        params["tz"] = json!(tz);
    }
    let q = ws.query(&alice(), &params).unwrap_or_else(|e| panic!("{view}: {e}\n{}", c.sql));
    let columns: Vec<&str> = q["columns"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
    let at = |name: &str| columns.iter().position(|c| *c == name);
    let rows = q["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let id = r[0].as_str().unwrap().to_string();
            match tree {
                true => (id, r[at("_depth").unwrap()].as_i64().unwrap(), r[at("_has_children").unwrap()] == json!(1), r[at("_context").unwrap()] == json!(1)),
                false => (id, -1, false, false),
            }
        })
        .collect();
    let mut count = json!({ "sql": c.count_sql });
    if let Some(tz) = viewer {
        count["tz"] = json!(tz);
    }
    let total = ws.query(&alice(), &count).unwrap()["rows"][0][0].as_u64().unwrap();
    let groups = c.group_sql.as_ref().map(|g| {
        let mut p = json!({ "sql": g });
        if let Some(tz) = viewer {
            p["tz"] = json!(tz);
        }
        let q = ws.query(&alice(), &p).unwrap_or_else(|e| panic!("{view}: {e}\n{g}"));
        Value::Array(q["rows"].as_array().unwrap().iter().map(|r| json!({ "key": r[0], "count": r[1] })).collect())
    });
    (rows, total, groups, c.sql)
}

fn same(ws: &Workspace, view: Value, viewer: Option<&str>) -> Vec<TreeRow> {
    let (want, total, groups) = evaluated(ws, &view, viewer);
    let (got, count, sql_groups, sql) = compiled(ws, &view, viewer);
    assert_eq!(got, want, "{view} (tz {viewer:?})\n{sql}");
    assert_eq!(count, total, "{view}: count");
    if let Some(g) = groups {
        assert_eq!(sql_groups, Some(g), "{view}: groups");
    }
    want
}

fn cmp(field: &str, operator: &str, value: Value) -> Value {
    json!({ "op": "cmp", "field_id": field, "operator": operator, "value": value })
}

#[test]
fn tree_views_match_the_evaluator_over_good_and_broken_data() {
    for order_field in [true, false] {
        let env = env();
        let h = workspace(&env);
        let mut ws = h.lock().unwrap();
        create_plan(&mut ws, order_field, None);
        forest(&mut ws, 120, order_field);
        let row_order = json!({ "r014": "0000000000000000!x!a", "r007": "0000000000000000!x!b", "r021": "0000000000000000!x!c", "r003": "0000000000000000!x!d", "deep05": "0000000000000000!x!e" });
        let views = [
            json!({ "tree": true }),
            json!({ "tree": true, "sorts": [{ "field_id": "n", "direction": "desc" }] }),
            json!({ "tree": true, "sorts": [{ "field_id": "title", "direction": "desc" }] }),
            json!({ "tree": true, "sorts": [{ "field_id": "kind", "direction": "asc" }, { "field_id": "n", "direction": "asc" }] }),
            json!({ "tree": true, "row_order": row_order }),
            json!({ "tree": true, "filter": cmp("n", "eq", json!(5)) }),
            json!({ "tree": true, "filter": cmp("n", "gte", json!(9)), "sorts": [{ "field_id": "n", "direction": "asc" }] }),
            json!({ "tree": true, "filter": cmp("title", "starts_with", json!("deep6")) }),
            json!({ "tree": true, "filter": cmp("title", "eq", json!("cy-leaf")) }),
            json!({ "tree": true, "filter": cmp("title", "eq", json!("nothing")) }),
            json!({ "tree": true, "filter": cmp("parent", "eq", json!("r001")) }),
            json!({ "tree": true, "filter": cmp("parent", "in", json!(["r001", "cy-d", "orphan-parent"])) }),
            json!({ "tree": true, "filter": { "op": "cmp", "field_id": "parent", "operator": "is_empty" } }),
            json!({ "tree": true, "filter": cmp("who", "eq", json!("did:bns:bob")) }),
            // a grouped view is flat
            json!({ "tree": true, "group": "kind" }),
            // the same table read as a list
            json!({}),
            json!({ "filter": cmp("n", "eq", json!(5)) }),
            json!({ "filter": cmp("parent", "ne", json!("r001")) }),
            json!({ "filter": cmp("who", "ne", json!("did:bns:bob")) }),
            json!({ "filter": cmp("who", "in", json!(["did:bns:bob", "did:bns:carol"])) }),
            json!({ "filter": cmp("who", "has_all", json!(["did:bns:alice", "did:bns:bob"])) }),
            json!({ "filter": cmp("who", "has_any", json!(["did:bns:carol"])) }),
            json!({ "filter": { "op": "cmp", "field_id": "who", "operator": "is_empty" } }),
            json!({ "filter": cmp("lead", "eq", json!("did:bns:alice")) }),
            json!({ "filter": cmp("lead", "in", json!(["did:bns:alice", "did:bns:carol"])) }),
            json!({ "filter": { "op": "not", "arg": cmp("lead", "eq", json!("did:bns:alice")) } }),
        ];
        let mut shown = Vec::new();
        for v in views {
            shown.push(same(&ws, v, None));
        }
        // what the rules say, read off the whole tree
        let all = &shown[0];
        let at = |id: &str| all.iter().find(|r| r.0 == id).unwrap_or_else(|| panic!("{id} not shown")).clone();
        assert_eq!(all.len(), 120 + 5 + 2 + 2 + 70, "every record once");
        // cy-c → cy-b → cy-d → cy-c: cut at cy-b, which keeps its child cy-c
        assert_eq!((at("cy-b").1, at("cy-c").1, at("cy-d").1, at("cy-tail").1, at("cy-leaf").1), (0, 1, 2, 3, 4), "the cycle is cut at its smallest id");
        assert_eq!((at("self").1, at("self-kid").1), (0, 1));
        assert_eq!((at("orphan").1, at("orphan-kid").1), (0, 1), "a parent that is gone is none");
        assert_eq!((at("deep31").1, at("deep32").1, at("deep63").1, at("deep64").1, at("deep69").1), (31, 0, 31, 0, 5), "every 32 levels a record starts over");
        assert!(at("deep30").2 && !at("deep31").2 && !at("deep69").2, "the record cut off is no child");
        // a filter shows the path: the matches and their ancestors, the ancestors as context
        let leaf = &shown[8];
        assert_eq!(leaf.iter().map(|r| (r.0.as_str(), r.3)).collect::<Vec<_>>(), [("cy-b", true), ("cy-c", true), ("cy-d", true), ("cy-tail", true), ("cy-leaf", false)]);
        assert!(shown[9].is_empty());
        // pages of the compiled SQL join up
        let (_, _, _, sql) = compiled(&ws, &json!({ "tree": true }), None);
        let mut paged = Vec::new();
        for offset in (0..all.len()).step_by(64) {
            let q = ws.query(&alice(), &json!({ "sql": format!("{sql} LIMIT 64 OFFSET {offset}") })).unwrap();
            paged.extend(q["rows"].as_array().unwrap().iter().map(|r| r[0].as_str().unwrap().to_string()));
        }
        assert_eq!(paged, all.iter().map(|r| r.0.clone()).collect::<Vec<_>>());
    }
}

#[test]
fn an_agent_walks_the_tree_with_a_recursive_query() {
    let env = env();
    let h = workspace(&env);
    let mut ws = h.lock().unwrap();
    create_plan(&mut ws, true, None);
    ok(&mut ws, &alice(), json!([{ "op": "table.insert_records", "source_id": "plan", "records": [
        { "record_id": "fly", "values": { "title": "买机票", "order": "a1" } },
        { "record_id": "compare", "values": { "title": "比较航班", "parent": "fly", "order": "a0" } },
        { "record_id": "seats", "values": { "title": "选座", "parent": "fly", "order": "a1" } },
        { "record_id": "pay", "values": { "title": "付款", "parent": "compare" } },
        { "record_id": "hotel", "values": { "title": "订酒店", "order": "a0", "who": ["did:bns:bob", "did:bns:carol"], "lead": "did:bns:alice", "kind": "a" } },
    ] }]));
    // the parent column is the parent's record id: every descendant of one record
    let q = sql(&ws, &alice(), r#"WITH RECURSIVE sub(id, depth) AS (
            SELECT _id, 0 FROM "/data/计划" WHERE _id = 'fly'
            UNION ALL SELECT t._id, sub.depth + 1 FROM "/data/计划" t JOIN sub ON t."上级" = sub.id)
        SELECT id, depth FROM sub ORDER BY depth, id"#).unwrap();
    assert_eq!(q["rows"], json!([["fly", 0], ["compare", 1], ["seats", 1], ["pay", 2]]), "{q}");
    // people read as text (one) and as a JSON list (several)
    let q = sql(&ws, &alice(), r#"SELECT "负责人", "牵头", "类别", "上级" FROM "/data/计划" WHERE _id = 'hotel'"#).unwrap();
    assert_eq!(q["rows"][0], json!(["[\"did:bns:bob\",\"did:bns:carol\"]", "did:bns:alice", "甲", null]), "{q}");
    // a table Block of the table shows the tree, with the three columns; `tree: false` shows the list
    ok(&mut ws, &alice(), json!([
        { "op": "entity.create", "entity_id": "s-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "a", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "s" } },
        { "op": "entity.create", "entity_id": "s", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "a", "name": "画布", "payload": { "kind": "surface", "layout": { "mode": "free" }, "content_folder_id": "s-content" } },
        { "op": "entity.create", "entity_id": "tree-view", "type_id": "buckyos.cell", "parent_id": "s", "order_key": "a", "placement": { "x": 0, "y": 0, "w": 400, "h": 300 },
          "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "plan" } } },
        { "op": "entity.create", "entity_id": "list-view", "type_id": "buckyos.cell", "parent_id": "s", "order_key": "b", "placement": { "x": 0, "y": 320, "w": 400, "h": 300 },
          "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "plan" }, "tree": false } },
    ]));
    let shows = |ws: &Workspace, cell: &str| -> Value {
        let m = meta(ws, &alice(), cell);
        let view_sql = m["shows"]["view_sql"].as_str().unwrap_or_else(|| panic!("{m}")).to_string();
        sql(ws, &alice(), &view_sql).unwrap()
    };
    let tree = shows(&ws, "tree-view");
    let columns: Vec<&str> = tree["columns"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
    assert_eq!(&columns[columns.len() - 3..], ["_depth", "_has_children", "_context"]);
    let depth = columns.len() - 3;
    assert_eq!(tree["rows"].as_array().unwrap().iter().map(|r| (r[0].as_str().unwrap(), r[depth].as_i64().unwrap())).collect::<Vec<_>>(), [("hotel", 0), ("fly", 0), ("compare", 1), ("pay", 2), ("seats", 1)]);
    let list = shows(&ws, "list-view");
    assert!(!list["columns"].as_array().unwrap().iter().any(|c| c == "_depth"));
    assert_eq!(ids(&list), ["compare", "fly", "hotel", "pay", "seats"], "creation order (one Commit: by id)");
    let bad = commit(&mut ws, &alice(), json!([{ "op": "entity.create", "entity_id": "bad-view", "type_id": "buckyos.cell", "parent_id": "s", "order_key": "c", "placement": { "x": 0, "y": 640, "w": 400, "h": 300 },
        "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "plan" }, "tree": "no" } }]));
    assert_eq!(code(&bad), "INVALID_SCHEMA", "{bad}");
}

fn ids(q: &Value) -> Vec<String> {
    q["rows"].as_array().unwrap().iter().map(|r| r[0].as_str().unwrap().to_string()).collect()
}

fn dated(ws: &mut Workspace) {
    let rows = [
        ("a", json!({ "due": "D-3", "at": "D0T09:15" })),
        ("b", json!({ "due": "2027-03-22", "at": "2027-03-24T00:30:00Z" })),
        ("c", json!({ "due": "D0", "at": "D0T22:30+09:00" })),
        ("d", json!({ "due": "2027-03-10", "at": "2027-03-23T23:00:00Z" })),
        ("e", json!({})),
        ("f", json!({ "due": "D-10", "at": "D1T06:10+08:00" })),
        ("g", json!({ "due": "D-3", "at": "D-1T23:59" })),
        ("h", json!({ "due": "2027-03-21", "at": "D0T00:00Z" })),
    ];
    let records: Vec<Value> = rows
        .iter()
        .map(|(id, v)| {
            let mut v = v.clone();
            v["title"] = json!(id);
            json!({ "record_id": id, "values": v })
        })
        .collect();
    ok(ws, &alice(), json!([{ "op": "table.insert_records", "source_id": "plan", "records": records }]));
}

fn date_views() -> Vec<Value> {
    let mut views = vec![json!({})];
    for dir in ["asc", "desc"] {
        views.push(json!({ "sorts": [{ "field_id": "due", "direction": dir }] }));
        views.push(json!({ "sorts": [{ "field_id": "at", "direction": dir }] }));
        views.push(json!({ "sorts": [{ "field_id": "due", "direction": dir }, { "field_id": "at", "direction": "desc" }] }));
    }
    for op in ["eq", "ne", "lt", "lte", "gt", "gte"] {
        for v in ["D-3", "2027-03-21", "D0", "2027-03-10"] {
            views.push(json!({ "filter": cmp("due", op, json!(v)) }));
        }
        for v in ["D0T09:15", "D0T00:15Z", "2027-03-24T00:15:00Z", "D0T22:30+09:00", "D-1T23:59"] {
            views.push(json!({ "filter": cmp("at", op, json!(v)) }));
        }
    }
    views.push(json!({ "filter": cmp("due", "in", json!(["D-3", "2027-03-10", "D5"])) }));
    views.push(json!({ "filter": cmp("at", "in", json!(["D0T09:15", "2027-03-23T23:00:00Z"])) }));
    views.push(json!({ "filter": { "op": "cmp", "field_id": "due", "operator": "is_empty" } }));
    views.push(json!({ "filter": { "op": "cmp", "field_id": "at", "operator": "is_not_empty" } }));
    views.push(json!({ "filter": { "op": "not", "arg": cmp("due", "lte", json!("D-3")) } }));
    views.push(json!({ "group": "due" }));
    views.push(json!({ "group": "due", "filter": cmp("due", "gte", json!("D-3")) }));
    views
}

#[test]
fn relative_dates_match_the_evaluator_with_and_without_a_base_date() {
    for (base, viewer) in [
        (json!({ "date": "2027-03-24" }), None),
        (json!({ "date": "2027-03-24" }), Some("Asia/Shanghai")),
        (json!({ "date": "2027-03-24", "tz": "Asia/Tokyo" }), Some("America/Los_Angeles")),
        (json!({ "date": null, "name": "出发日" }), None),
        (json!({ "date": null, "tz": "Asia/Tokyo" }), Some("Asia/Shanghai")),
    ] {
        let env = env();
        let h = workspace(&env);
        let mut ws = h.lock().unwrap();
        create_plan(&mut ws, false, Some(base.clone()));
        dated(&mut ws);
        for v in date_views() {
            same(&ws, v, viewer);
        }
    }
}

#[test]
fn sql_gives_the_computed_date_and_the_relative_form() {
    let env = env();
    let h = workspace(&env);
    let mut ws = h.lock().unwrap();
    // the base date is one cell of another table
    ok(&mut ws, &alice(), json!([
        { "op": "entity.create", "entity_id": "trip", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "t", "name": "概要",
          "payload": { "fields": [{ "field_id": "name", "name": "名称", "type": "text" }, { "field_id": "depart", "name": "出发日", "type": "date", "nullable": true }] } },
        { "op": "table.insert_records", "source_id": "trip", "records": [{ "record_id": "summary", "values": { "name": "京都" } }] },
    ]));
    create_plan(&mut ws, false, Some(json!({ "ref": { "entity_id": "trip", "selector": { "kind": "table_cell", "record_id": "summary", "field_id": "depart" } }, "tz": "Asia/Tokyo" })));
    dated(&mut ws);
    let read = |ws: &Workspace, who: &aiworkspace_store::Caller, id: &str, tz: Option<&str>| -> Value {
        let mut p = json!({ "sql": format!(r#"SELECT "截止", "截止@rel", "时刻", "时刻@rel" FROM plan WHERE _id = '{id}'"#) });
        if let Some(tz) = tz {
            p["tz"] = json!(tz);
        }
        ws.query(who, &p).unwrap()["rows"][0].clone()
    };
    // not set yet: the relative form alone
    assert_eq!(read(&ws, &alice(), "a", None), json!([null, "D-3", null, "D0T09:15"]));
    assert_eq!(read(&ws, &alice(), "b", None), json!(["2027-03-22", null, "2027-03-24T00:30:00.000Z", null]));
    assert_eq!(sql(&ws, &alice(), r#"SELECT count(*) FROM "/data/计划" WHERE "截止" <= '2027-03-21'"#).unwrap()["rows"][0][0], 2, "b's neighbours d and h");
    // set: one cell written, every relative value computed — 09:15 in Tokyo, whoever reads
    let rev = ws.read(&alice(), "trip", Some(&json!({ "kind": "table_cell", "record_id": "summary", "field_id": "depart" }))).unwrap()["content"]["rev"].clone();
    ok(&mut ws, &alice(), json!([{ "op": "table.set_values", "source_id": "trip", "values": [{ "record_id": "summary", "field_id": "depart", "value": "2027-03-24", "expect": { "rev": rev } }] }]));
    assert_eq!(read(&ws, &alice(), "a", None), json!(["2027-03-21", "D-3", "2027-03-24T00:15:00.000Z", "D0T09:15"]));
    assert_eq!(read(&ws, &alice(), "a", Some("Asia/Shanghai")), json!(["2027-03-21", "D-3", "2027-03-24T00:15:00.000Z", "D0T09:15"]));
    assert_eq!(read(&ws, &alice(), "c", None)[2], "2027-03-24T13:30:00.000Z", "an offset in the value wins");
    assert_eq!(sql(&ws, &alice(), r#"SELECT _id FROM "/data/计划" WHERE "截止" <= '2027-03-21' ORDER BY "截止", _id"#).unwrap()["rows"], json!([["d"], ["f"], ["a"], ["g"], ["h"]]));
    // the whole table as an Agent reads it: the base date as this reader has it
    let table = ws.read(&alice(), "plan", None).unwrap();
    assert_eq!(table["content"]["base"], json!({ "date": "2027-03-24", "tz": "Asia/Tokyo", "name": "出发日" }), "{table}");
    // a member who may read the plan but not the summary: no base date, no error
    ws.grant(&alice(), "bob", Some("plan"), &["read".into()]).unwrap();
    assert_eq!(read(&ws, &bob(), "a", None), json!([null, "D-3", null, "D0T09:15"]));
    assert_eq!(ws.read(&bob(), "plan", None).unwrap()["content"]["base"], json!({ "date": null, "tz": "Asia/Tokyo" }));
    // a floating time is the reader's own wall clock: `tz` names the reader's zone
    let rev = ws.read(&alice(), "plan", None).unwrap()["content"]["key_revs"]["base_date"].clone();
    ok(&mut ws, &alice(), json!([{ "op": "entity.set_keys", "entity_id": "plan", "keys": [{ "key": "base_date", "value": { "date": "2027-03-24" }, "expect": { "rev": rev } }] }]));
    assert_eq!(read(&ws, &alice(), "a", Some("Asia/Shanghai"))[2], "2027-03-24T01:15:00.000Z");
    assert_eq!(read(&ws, &alice(), "a", Some("America/New_York"))[2], "2027-03-24T13:15:00.000Z");
    assert_eq!(read(&ws, &alice(), "a", None)[2], "2027-03-24T09:15:00.000Z", "UTC when the request names no zone");
    let e = ws.query(&alice(), &json!({ "sql": "SELECT 1", "tz": "Mars/Olympus" })).unwrap_err();
    assert_eq!(e.code.as_str(), "INVALID_OPERATION", "{e}");
}

/// A tree view of 20 000 records answers inside the query budget (树形表格 TODO Q2: the tree is computed in SQL).
#[test]
fn a_large_tree_is_read_inside_the_budget() {
    let env = env();
    let h = workspace(&env);
    let mut ws = h.lock().unwrap();
    create_plan(&mut ws, true, None);
    let n = 20_000usize;
    let rows: Vec<Value> = (0..n)
        .map(|i| {
            let mut v = json!({ "title": format!("项{i:05}"), "n": i % 97, "order": format!("a{:04}", (i * 7919) % 10_000) });
            // five levels: 20 roots, each record under one a level up
            if i >= 20 {
                v["parent"] = json!(format!("r{:05}", (i - 20) / 9));
            }
            json!({ "record_id": format!("r{i:05}"), "values": v })
        })
        .collect();
    records(&mut ws, rows);
    let started = std::time::Instant::now();
    let (first, _, _, sql) = compiled(&ws, &json!({ "tree": true }), None);
    let whole = started.elapsed();
    assert_eq!(first.len(), 5000, "the row budget of one query");
    let started = std::time::Instant::now();
    let page = ws.query(&alice(), &json!({ "sql": format!("{sql} LIMIT 200 OFFSET 15000") })).unwrap();
    let paged = started.elapsed();
    assert_eq!(page["rows"].as_array().unwrap().len(), 200);
    let started = std::time::Instant::now();
    let (filtered, total, _, _) = compiled(&ws, &json!({ "tree": true, "filter": cmp("n", "eq", json!(13)) }), None);
    let with_filter = started.elapsed();
    assert_eq!(total as usize, (0..n).filter(|i| i % 97 == 13).count());
    assert!(filtered.iter().filter(|r| !r.3).count() == total as usize && filtered.iter().any(|r| r.3));
    eprintln!("tree of {n}: first page {whole:?}, a later page {paged:?}, filtered {with_filter:?}");
}
