//! `tree.clone` (扩展控件 P1, Q17): a Block subtree copied as one operation — new ids from the seed, own data cloned
//! and rebound, shared data kept shared, connectors copied only when both ends are inside, rich text forked as a new
//! lineage, the same result planned by the service and by an offline replica, undone as one.

use aiworkspace_core::wish::macro_digest;
use aiworkspace_core::access::Access;
use aiworkspace_core::model::*;
use aiworkspace_core::plan::{clone_id, plan_commit};
use aiworkspace_core::testkit::MemWorkspace;
use serde_json::{json, Value};

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

fn para(id: &str, text: &str) -> Value {
    json!({ "type": "paragraph", "attrs": { "block_id": id }, "content": [{ "type": "text", "text": text }] })
}

fn block(id: &str, parent: &str, key: &str, x: f64, payload: Value) -> Value {
    json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_CELL, "parent_id": parent, "order_key": key,
            "placement": { "x": x, "y": 0, "w": 100, "h": 50 }, "payload": payload })
}

/// Surface `s`: group `g` holding a note with its own rich text, a table view of shared data, and a connector
/// between the two; a connector from the note to a Block outside the group.
fn setup() -> MemWorkspace {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "s-content", "type_id": TYPE_CONTAINER, "parent_id": CANVAS_CONTENT_ID, "order_key": "a",
          "payload": { "kind": "folder", "system": "surface_content", "surface_id": "s" } },
        { "op": "entity.create", "entity_id": "s", "type_id": TYPE_CONTAINER, "parent_id": SURFACES_ID, "order_key": "a",
          "payload": { "kind": "surface", "layout": { "mode": "free" }, "content_folder_id": "s-content" } },
        { "op": "entity.create", "entity_id": "shared", "type_id": TYPE_TABLE, "parent_id": DATA_ID, "order_key": "a", "name": "shared",
          "payload": { "fields": [{ "field_id": "title", "name": "标题", "type": "text" }] } },
    ]));
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "g", "type_id": TYPE_CONTAINER, "parent_id": "s", "order_key": "a",
          "placement": { "x": 0, "y": 0, "w": 400, "h": 200 }, "payload": { "kind": "group", "title": "G" } },
        { "op": "entity.create", "entity_id": "note-doc", "type_id": TYPE_RICHTEXT, "parent_id": "s-content", "order_key": "a",
          "payload": { "content": { "type": "doc", "content": [para("p1", "原文")] } } },
        block("note", "g", "a", 0.0, json!({ "view": { "type": "richtext" }, "source_ref": { "entity_id": "note-doc" } })),
        block("tbl", "g", "b", 200.0, json!({ "view": { "type": "table" }, "source_ref": { "entity_id": "shared" } })),
        block("out", "s", "b", 600.0, json!({ "view": { "type": "shape" }, "title": "outside" })),
    ]));
    let end = |id: &str| json!({ "entity_id": id, "anchor": { "kind": "named", "id": "e" } });
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "line-in", "type_id": TYPE_CELL, "parent_id": "g", "order_key": "c", "placement": { "x": 100, "y": 25, "w": 100, "h": 1 },
          "payload": { "view": { "type": "connector" }, "start": end("note"), "end": end("tbl") } },
        { "op": "entity.create", "entity_id": "line-out", "type_id": TYPE_CELL, "parent_id": "g", "order_key": "d", "placement": { "x": 100, "y": 25, "w": 500, "h": 1 },
          "payload": { "view": { "type": "connector" }, "start": end("note"), "end": end("out") } },
    ]));
    ws
}

fn clone_op(seed: &str) -> Value {
    json!([{ "op": "tree.clone", "source_id": "g", "parent_id": "s", "placement": { "x": 0, "y": 300, "w": 400, "h": 200 }, "id_seed": seed }])
}

#[test]
fn a_subtree_is_copied_with_its_own_data_and_inner_lines() {
    let mut ws = setup();
    let seq = ws.ok(clone_op("t1"));
    let id = |old: &str| clone_id("t1", old);
    let (g2, note2, tbl2, doc2) = (id("g"), id("note"), id("tbl"), id("note-doc"));
    // the structure, with the root at its new place
    assert_eq!(ws.store.edges[&g2].parent_id, "s");
    assert_eq!(ws.store.edges[&g2].placement, Some(json!({ "x": 0, "y": 300, "w": 400, "h": 200 })));
    assert_eq!((ws.store.edges[&note2].parent_id.as_str(), ws.store.edges[&tbl2].parent_id.as_str()), (g2.as_str(), g2.as_str()));
    assert_eq!(ws.store.edges[&note2].placement, ws.store.edges["note"].placement);
    // own data is cloned into the Surface's content folder, rebound and owned by the copy; shared data stays shared
    assert_eq!(ws.store.entities[&note2].payload["source_ref"]["entity_id"], doc2.as_str());
    assert_eq!(ws.store.edges[&doc2].parent_id, "s-content");
    assert!(ws.store.refs.iter().any(|r| r.kind == "owns" && r.src_entity_id == note2 && r.dst_entity_id == doc2));
    assert_eq!(ws.store.entities[&tbl2].payload["source_ref"]["entity_id"], "shared");
    assert!(!ws.store.entities.contains_key(&id("shared")));
    // the copy's rich text is its own lineage: editing it leaves the original as it was
    assert_ne!(ws.store.richtexts[&doc2].meta.lineage_id, ws.store.richtexts["note-doc"].meta.lineage_id);
    let hash = ws.store.richtexts[&doc2].meta.block_index["p1"].hash.clone();
    ws.ok(json!([{ "op": "richtext.replace_block", "entity_id": doc2, "block_id": "p1", "node": para("p1", "改过"), "expect": { "hash": hash } }]));
    assert_eq!(ws.store.richtexts["note-doc"].meta.ast["content"][0]["content"][0]["text"], "原文");
    // the inner line follows the copies, the one crossing the border is left out
    let line2 = id("line-in");
    assert_eq!(ws.store.entities[&line2].payload["start"]["entity_id"], note2.as_str());
    assert_eq!(ws.store.entities[&line2].payload["end"]["entity_id"], tbl2.as_str());
    assert!(!ws.store.entities.contains_key(&id("line-out")));
    // the history records the ids
    let recorded = &ws.history[(seq - 1) as usize][0].op;
    assert_eq!(recorded["new_ids"]["g"], g2.as_str());
    assert_eq!(recorded["new_ids"]["note-doc"], doc2.as_str());
    // undone as one: the copies and their own data go, the originals stay
    let seq = seq;
    ws.undo(seq).map_err(|f| f.to_json()).unwrap();
    for gone in [&g2, &note2, &tbl2, &doc2, &line2] {
        assert!(!ws.store.entities[gone].alive(), "{gone}");
    }
    assert!(ws.store.entities["note-doc"].alive() && ws.store.entities["g"].alive());
}

#[test]
fn the_same_request_plans_the_same_copy_everywhere() {
    // the service and an offline replica start from the same state and get the same rows
    let (a, b) = (setup(), setup());
    let req = MemWorkspace::request(clone_op("seed-1"));
    let env = a.env("alice", "human", None, false);
    let access = Access::full("alice");
    let plan = |ws: &MemWorkspace| {
        let p = plan_commit(&ws.store, &req, &env, &access).map_err(|f| f.to_json()).unwrap();
        let op = p.ops[0].op.clone();
        let mut ids: Vec<String> = p.overlay.into_changes().entities.keys().cloned().collect();
        ids.sort();
        (op, ids)
    };
    assert_eq!(plan(&a), plan(&b));
    // without a seed the ids derive from the Commit's seq and the op's index
    let mut c = setup();
    let seq = c.ok(json!([{ "op": "tree.clone", "source_id": "note", "parent_id": "s" }]));
    assert!(c.store.entities.contains_key(&clone_id(&format!("{seq}.0"), "note")));
}

#[test]
fn clones_land_where_their_parent_allows() {
    let mut ws = setup();
    // into a composite the root needs a slot
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "d-board", "type_id": TYPE_BLOCK_DEF, "parent_id": DATA_ID, "order_key": "z", "name": "did:bns:alice#board",
          "payload": { "def_id": "board", "kind": "composite", "title": "Board", "manifest_version": 2, "ident": { "author_did": "did:bns:alice", "name": "board" },
                       "composition": { "layout": { "algorithm": "stack" }, "slots": { "cards": {} } } } },
        { "op": "entity.create", "entity_id": "b1", "type_id": TYPE_CONTAINER, "parent_id": "s", "order_key": "z", "placement": { "x": 0, "y": 600, "w": "auto", "h": "auto" },
          "payload": { "kind": "composite", "def_ref": { "entity_id": "d-board" } } },
    ]));
    let into = |slot: Value| json!([{ "op": "tree.clone", "source_id": "out", "parent_id": "b1", "placement": { "x": "auto", "y": "auto", "w": 100, "h": 50 }, "slot": slot, "id_seed": "b" }]);
    assert_eq!(code(&ws.fail(json!([{ "op": "tree.clone", "source_id": "out", "parent_id": "b1", "placement": { "x": "auto", "y": "auto", "w": 100, "h": 50 }, "id_seed": "b" }]))), "INVALID_SCHEMA");
    ws.ok(into(json!("cards")));
    // a copy of the composite keeps sharing its definition and copies its children
    let seq = ws.ok(json!([{ "op": "tree.clone", "source_id": "b1", "parent_id": "s", "placement": { "x": 500, "y": 600, "w": "auto", "h": "auto" }, "id_seed": "c" }]));
    let b2 = clone_id("c", "b1");
    assert_eq!(ws.store.entities[&b2].payload["def_ref"]["entity_id"], "d-board");
    let child = clone_id("c", &clone_id("b", "out"));
    assert_eq!(ws.store.edges[&child].parent_id, b2);
    assert_eq!(ws.store.entities[&child].payload["slot"], "cards");
    assert!(seq > 0);
    // what cannot be copied this way
    for (source, parent) in [("s", "s"), ("shared", "s"), ("note", DATA_ID)] {
        let f = ws.fail(json!([{ "op": "tree.clone", "source_id": source, "parent_id": parent, "id_seed": "x" }]));
        assert!(matches!(code(&f), "INVALID_OPERATION"), "{source} → {parent}: {f}");
    }
    // the same seed twice collides
    let f = ws.fail(into(json!("cards")));
    assert_eq!(f["errors"][0]["sub_code"], "ID_CONFLICT", "{f}");
}

#[test]
fn a_button_copied_with_its_blocks_reads_the_copies() {
    let mut ws = setup();
    let on = |todo: &str| json!({ "click": { "kind": "wish", "wish_id": "front", "ui": {
        "blocks": { "todo": { "cell_id": todo }, "goal": { "cell_id": "out" } },
        "backends": { "run": { "wish_id": "back" } }, "config": { "os": "linux" } } } });
    ws.ok(json!([block("go", "g", "e", 0.0, json!({ "view": { "type": "button" }, "on": on("tbl") }))]));
    ws.ok(clone_op("t1"));
    // the block copied along is the copy's; the one outside, the macros and the presets are as they were
    assert_eq!(ws.store.entities[&clone_id("t1", "go")].payload["on"], on(&clone_id("t1", "tbl")));
    assert_eq!(ws.store.entities["go"].payload["on"], on("tbl"));
    let wrong = ws.commit(json!([block("bad", "s", "z", 0.0, json!({ "view": { "type": "button" }, "on": { "click": { "kind": "wish", "wish_id": "front", "ui": { "blocks": { "todo": "tbl" } } } } }))]));
    assert!(wrong.is_err());
}

/// Folder `v`: the bench `b` with a button to the page `t`; `t` shows its goal, its list, a history, a table of its own
/// that every copy goes on sharing, and the Workspace's `shared` table filtered by the page parameter `task`.
fn sample() -> MemWorkspace {
    let mut ws = setup();
    let page = |id: &str, key: &str, config: Value| vec![
        json!({ "op": "entity.create", "entity_id": format!("{id}-content"), "type_id": TYPE_CONTAINER, "parent_id": CANVAS_CONTENT_ID, "order_key": format!("b{key}"),
                "payload": { "kind": "folder", "system": "surface_content", "surface_id": id } }),
        json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_CONTAINER, "parent_id": "v", "order_key": key,
                "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": id, "content_folder_id": format!("{id}-content"), "config": config } }),
    ];
    let table = |id: &str, more: Value| {
        let mut fields = vec![json!({ "field_id": "title", "name": "标题", "type": "text" })];
        fields.extend(more.as_array().cloned().unwrap_or_default());
        json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_TABLE, "parent_id": "t-content", "order_key": id, "payload": { "fields": fields } })
    };
    let mut ops = vec![json!({ "op": "entity.create", "entity_id": "v", "type_id": TYPE_CONTAINER, "parent_id": SURFACES_ID, "order_key": "v", "payload": { "kind": "folder", "title": "样板" } })];
    ops.extend(page("b", "a", json!({})));
    ops.extend(page("t", "b", json!({ "params": { "embedded": true, "definitions": [{ "id": "task", "type": "text", "default": "none" }] } })));
    ws.ok(json!(ops));
    let view = |id: &str, source: &str, more: Value| {
        let mut payload = json!({ "view": { "type": "table" }, "source_ref": { "entity_id": source } });
        payload.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
        block(id, "t", &id.replace('-', ""), 0.0, payload)
    };
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "goal-doc", "type_id": TYPE_RICHTEXT, "parent_id": "t-content", "order_key": "a", "payload": { "content": { "type": "doc", "content": [para("p1", "目标")] } } },
        // the list refers to the checks and comes first: its copy has to wait for theirs
        table("checks", json!([])),
        table("list", json!([{ "field_id": "check", "name": "检查", "type": "object_ref", "nullable": true, "ref_purpose": "record", "ref_table": "checks" }])),
        table("history", json!([])),
        table("prices", json!([])),
        block("goal", "t", "a", 0.0, json!({ "view": { "type": "richtext" }, "source_ref": { "entity_id": "goal-doc" } })),
        view("list-view", "list", json!({})),
        view("checks-view", "checks", json!({})),
        view("history-view", "history", json!({ "data_ownership": "fresh" })),
        view("prices-view", "prices", json!({ "data_ownership": "shared" })),
        view("shared-view", "shared", json!({ "filter": { "op": "cmp", "field_id": "title", "operator": "eq", "value": { "$param": "task" } } })),
        block("open", "b", "a", 0.0, json!({ "view": { "type": "button" }, "on": { "click": { "kind": "open", "destination": { "entity_id": "goal" }, "surface": { "entity_id": "t" } } } })),
    ]));
    let row = |id: &str, values: Value| json!({ "record_id": id, "values": values });
    ws.ok(json!([
        { "op": "table.insert_records", "source_id": "checks", "records": [row("c1", json!({ "title": "冒烟" }))] },
        { "op": "table.insert_records", "source_id": "history", "records": [row("h1", json!({ "title": "上次" }))] },
        { "op": "table.insert_records", "source_id": "prices", "records": [row("x1", json!({ "title": "价目" }))] },
    ]));
    ws.ok(json!([{ "op": "table.insert_records", "source_id": "list", "records": [row("l1", json!({ "title": "验收", "check": { "entity_id": "checks", "selector": { "kind": "table_record", "record_id": "c1" } } }))] }]));
    ws
}

fn rows(ws: &MemWorkspace, table: &str) -> Vec<String> {
    ws.store.records.iter().filter(|((t, _), r)| t == table && r.alive()).map(|((_, id), _)| id.clone()).collect()
}

#[test]
fn a_page_made_from_a_sample_has_its_own_data_an_empty_history_and_the_shared_tables() {
    let mut ws = sample();
    let seq = ws.ok(json!([{ "op": "tree.clone", "source_id": "t", "parent_id": "v", "id_seed": "n1", "title": "登录", "params": { "task": "t-7" } }]));
    let id = |old: &str| clone_id("n1", old);
    let page = &ws.store.entities[&id("t")].payload;
    assert_eq!((page["title"].as_str(), page["content_folder_id"].as_str()), (Some("登录"), Some(id("t-content").as_str())));
    assert_eq!(page["config"]["params"]["defaults"], json!({ "task": "t-7" }));
    assert_eq!(ws.store.entities[&id("t-content")].payload["surface_id"], id("t").as_str());
    assert_eq!(ws.store.edges[&id("t-content")].parent_id, CANVAS_CONTENT_ID);
    assert!(ws.store.entities["t"].payload["config"]["params"].get("defaults").is_none());
    let source = |view: &str| ws.store.entities[&id(view)].payload["source_ref"]["entity_id"].as_str().unwrap().to_string();
    for (view, data) in [("goal", "goal-doc"), ("list-view", "list"), ("checks-view", "checks"), ("history-view", "history")] {
        assert_eq!(source(view), id(data), "{view}");
        assert_eq!(ws.store.edges[&id(data)].parent_id, id("t-content"), "{view}");
        assert!(ws.store.refs.iter().any(|r| r.kind == "owns" && r.src_entity_id == id(view) && r.dst_entity_id == id(data)), "{view}");
    }
    assert_eq!((source("prices-view").as_str(), source("shared-view").as_str()), ("prices", "shared"));
    // the list follows the checks copied with it; the history starts empty and the sample keeps its own
    assert_eq!((rows(&ws, &id("list")), rows(&ws, &id("checks")), rows(&ws, &id("history"))), (vec!["l1".to_string()], vec!["c1".to_string()], vec![]));
    assert_eq!(ws.store.records[&(id("list"), "l1".to_string())].values["check"]["entity_id"], id("checks").as_str());
    assert_eq!(rows(&ws, "history"), ["h1"]);
    // what is added to the sample comes with the next page and leaves this one as it is
    ws.ok(json!([{ "op": "table.insert_records", "source_id": "checks", "records": [{ "record_id": "c2", "values": { "title": "升级" } }] }]));
    ws.ok(json!([{ "op": "tree.clone", "source_id": "t", "parent_id": "v", "id_seed": "n2" }]));
    assert_eq!((rows(&ws, &clone_id("n2", "checks")).len(), rows(&ws, &id("checks")).len()), (2, 1));
    // undone as one
    ws.undo(seq).map_err(|f| f.to_json()).unwrap();
    for gone in ["t", "t-content", "goal", "goal-doc", "list", "history"] {
        assert!(!ws.store.entities[&id(gone)].alive(), "{gone}");
    }
    assert!(ws.store.entities["t"].alive() && ws.store.entities["prices"].alive());
}

#[test]
fn a_wish_without_a_macro_comes_with_the_page_and_updates_its_table_there() {
    let mut ws = sample();
    let field = json!({ "field_id": "title", "name": "标题", "type": "text" });
    let manifest = json!({
        "inputs": { "list": { "entity_id": "checks", "type_id": TYPE_TABLE, "fields": [field] } },
        "results": { "list": { "type": "table_rows", "input": "list", "fields": [field], "key": ["标题"] } },
    });
    let input = |name: &str, id: &str| json!({ "name": name, "entity_id": id, "selector": { "kind": "entity" }, "version": { "mode": "follow" } });
    let wish = |id: &str, key: &str, program: Value| json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_WISH, "parent_id": "t-content", "order_key": key, "payload": {
        "title": id, "prompt": "整理", "executor": "xllm", "output_mode": "overwrite", "inputs": [input("list", "checks"), input("all", "shared")], "program": program } });
    ws.ok(json!([
        // before the table it reads, so its copy has to wait
        wish("tidy", "aa", json!({ "language": "agent", "api_version": 3, "manifest": manifest, "digest": macro_digest("", &manifest), "produces": ["list"] })),
        block("tidy-view", "t", "aa", 0.0, json!({ "view": { "type": "wish" }, "source_ref": { "entity_id": "tidy" } })),
    ]));
    ws.ok(json!([{ "op": "tree.clone", "source_id": "t", "parent_id": "v", "id_seed": "n1" }]));
    let id = |old: &str| clone_id("n1", old);
    assert_eq!(ws.store.entities[&id("tidy-view")].payload["source_ref"]["entity_id"], id("tidy").as_str());
    let copy = &ws.store.entities[&id("tidy")].payload;
    assert_eq!((copy["inputs"][0]["entity_id"].as_str(), copy["inputs"][1]["entity_id"].as_str()), (Some(id("checks").as_str()), Some("shared")));
    let program = &copy["program"];
    assert_eq!(program["manifest"]["inputs"]["list"]["entity_id"], id("checks").as_str());
    assert_eq!(program["digest"], macro_digest("", &program["manifest"]).as_str());
    assert_eq!(ws.store.entities["tidy"].payload["program"]["manifest"], manifest);
}

#[test]
fn a_folder_of_canvases_is_copied_with_what_links_them() {
    let mut ws = sample();
    let link = |to: &str| json!({ "type": "object_link", "attrs": { "ref": { "entity_id": to }, "label": to } });
    let text = |ws: &MemWorkspace, doc: &str| ws.store.richtext(doc).unwrap().unwrap().meta.ast["content"][0]["content"].clone();
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "way", "type_id": TYPE_RICHTEXT, "parent_id": "b-content", "order_key": "a",
          "payload": { "content": { "type": "doc", "content": [{ "type": "paragraph", "attrs": { "block_id": "p1" }, "content": [link("t"), link("shared")] }] } } },
        block("way-view", "b", "b", 100.0, json!({ "view": { "type": "richtext" }, "source_ref": { "entity_id": "way" } })),
    ]));
    ws.ok(json!([{ "op": "tree.clone", "source_id": "v", "parent_id": SURFACES_ID, "id_seed": "r1", "title": "0.8", "params": { "task": "r" } }]));
    let id = |old: &str| clone_id("r1", old);
    assert_eq!(ws.store.entities[&id("v")].payload["title"], "0.8");
    assert_eq!((ws.store.edges[&id("b")].parent_id.as_str(), ws.store.edges[&id("t")].parent_id.as_str()), (id("v").as_str(), id("v").as_str()));
    assert_eq!(ws.store.entities[&id("open")].payload["on"]["click"], json!({ "kind": "open", "destination": { "entity_id": id("goal") }, "surface": { "entity_id": id("t") } }));
    assert_eq!(ws.store.edges[&id("list")].parent_id, id("t-content"));
    // a link in a text goes to the page copied with it, and to what is not copied as before
    let targets = |content: Value| content.as_array().unwrap().iter().map(|n| n["attrs"]["ref"]["entity_id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(targets(text(&ws, &id("way"))), [id("t"), "shared".to_string()]);
    assert_eq!(targets(text(&ws, "way")), ["t", "shared"]);
    // nothing is left behind by one that cannot be done
    let before = ws.store.entities.len();
    for (more, why) in [(json!({ "params": { "other": 1 } }), "INVALID_OPERATION"), (json!({ "parent_id": "t" }), "INVALID_OPERATION")] {
        let mut op = json!({ "op": "tree.clone", "source_id": "v", "parent_id": SURFACES_ID, "id_seed": "r2" });
        op.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap());
        assert_eq!(code(&ws.fail(json!([op]))), why);
    }
    assert_eq!(code(&ws.fail(json!([{ "op": "tree.clone", "source_id": "goal", "parent_id": "t", "title": "x" }]))), "INVALID_OPERATION");
    assert_eq!(ws.store.entities.len(), before);
}
