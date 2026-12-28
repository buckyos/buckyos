//! Scale probes (phase-one doc §8.3). Not capacity promises: three repeatable
//! fixtures from a fixed-seed generator, fed through commits, with timings
//! printed for the performance report.
//!
//!   cargo test -p aiworkspace-store --release --test perf -- --ignored --nocapture

mod common;
use aiworkspace_core::richtext::{self, BlockOp, Position};
use aiworkspace_store::workspace::Workspace;
use base64::Engine;
use common::*;
use serde_json::{json, Value};
use std::time::Instant;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*: fixed seed → identical fixture on every run
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn file_size(ws: &Workspace) -> u64 {
    ["doc.sqlite", "doc.sqlite-wal"].iter().map(|f| std::fs::metadata(ws.dir.join(f)).map(|m| m.len()).unwrap_or(0)).sum()
}

fn rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmHWM:")).and_then(|l| l.split_whitespace().nth(1).map(str::to_string)))
        .and_then(|kb| kb.parse::<f64>().ok())
        .map(|kb| kb / 1024.0)
        .unwrap_or(0.0)
}

const ROWS: usize = 10_000;
const FIELDS: usize = 20;

fn big_table(ws: &mut Workspace) {
    let mut fields = vec![json!({ "field_id": "title", "name": "标题", "type": "text", "required": true })];
    for i in 1..FIELDS {
        let f = match i % 5 {
            0 => json!({ "field_id": format!("f{i}"), "name": format!("数值{i}"), "type": "number" }),
            1 => json!({ "field_id": format!("f{i}"), "name": format!("金额{i}"), "type": "decimal", "scale": 2 }),
            2 => json!({ "field_id": format!("f{i}"), "name": format!("日期{i}"), "type": "date" }),
            3 => json!({ "field_id": format!("f{i}"), "name": format!("状态{i}"), "type": "select",
                         "options": [{ "option_id": "a", "label": "甲" }, { "option_id": "b", "label": "乙" }, { "option_id": "c", "label": "丙" }] }),
            _ => json!({ "field_id": format!("f{i}"), "name": format!("文本{i}"), "type": "text" }),
        };
        fields.push(f);
    }
    ok(ws, &alice(), json!([{ "op": "entity.create", "entity_id": "big", "type_id": "buckyos.table-source", "parent_id": "data",
        "order_key": "p", "payload": { "title_field_id": "title", "fields": fields } }]));
    let mut rng = Rng(0x5eed_1234);
    for chunk in 0..ROWS / 1000 {
        let records: Vec<Value> = (0..1000)
            .map(|k| {
                let n = chunk * 1000 + k;
                let mut values = serde_json::Map::new();
                values.insert("title".into(), json!(format!("第 {n} 条记录")));
                for i in 1..FIELDS {
                    let v = match i % 5 {
                        0 => json!(rng.below(100_000)),
                        1 => json!(format!("{}.{:02}", rng.below(100_000), rng.below(100))),
                        2 => json!(format!("2026-{:02}-{:02}", 1 + rng.below(12), 1 + rng.below(28))),
                        3 => json!(["a", "b", "c"][rng.below(3) as usize]),
                        _ => json!(format!("文本内容 {}", rng.below(1_000_000))),
                    };
                    values.insert(format!("f{i}"), v);
                }
                json!({ "record_id": format!("r{n:05}"), "values": values })
            })
            .collect();
        ok(ws, &alice(), json!([{ "op": "table.insert_records", "source_id": "big", "records": records }]));
    }
}

#[test]
#[ignore]
fn scale_probes() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    println!("\n== fixture: {ROWS} records x {FIELDS} fields ==");
    let t = Instant::now();
    big_table(&mut ws);
    println!("load (10 commits of 1000 inserts)      {:>9.1} ms   db {:.1} MiB", ms(t), file_size(&ws) as f64 / 1048576.0);

    // single cell write: one record row, independent of table size
    let mut samples = Vec::new();
    for i in 0..200 {
        let rid = format!("r{:05}", i * 37);
        let rev = ws.read(&alice(), "big", Some(&json!({ "kind": "table_cell", "record_id": rid, "field_id": "f4" }))).unwrap()["content"]["rev"].as_u64().unwrap();
        let t = Instant::now();
        ok(&mut ws, &alice(), json!([{ "op": "table.set_values", "source_id": "big", "values": [{ "record_id": rid, "field_id": "f4", "value": format!("改 {i}"), "expect": { "rev": rev } }] }]));
        samples.push(ms(t));
        assert_eq!(ws.last_stats.records, 1, "a single cell write must touch exactly one record row");
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!("single cell commit (synchronous=FULL)   p50 {:>6.2} ms  p95 {:>6.2} ms", samples[100], samples[190]);

    // 1000-row batch in one commit: time inside the writer's critical section
    let values: Vec<Value> = (0..1000).map(|i| json!({ "record_id": format!("r{:05}", i * 7), "field_id": "f5", "value": i, "expect": { "rev": 0 } })).collect();
    let values: Vec<Value> = values
        .into_iter()
        .map(|mut v| {
            let rid = v["record_id"].as_str().unwrap().to_string();
            let rev = ws.read(&alice(), "big", Some(&json!({ "kind": "table_cell", "record_id": rid, "field_id": "f5" }))).unwrap()["content"]["rev"].clone();
            v["expect"]["rev"] = rev;
            v
        })
        .collect();
    let t = Instant::now();
    let batch = ok(&mut ws, &alice(), json!([{ "op": "table.set_values", "source_id": "big", "values": values }]));
    println!("1000-row batch commit                  {:>9.1} ms   rows written {}", ms(t), ws.last_stats.records);
    let t = Instant::now();
    let req = json!({ "epoch": ws.epoch, "commit_id": batch["commit_id"], "idempotency_key": "undo-batch" });
    assert_eq!(ws.undo(&alice(), &req)["status"], "accepted");
    println!("undo of the 1000-row batch             {:>9.1} ms", ms(t));

    // SQL over the logical table: filter + sort, a page of 100
    let q = r#"SELECT _id, "金额1" FROM big WHERE "状态3#raw" = 'b' ORDER BY ("金额1" IS NULL), "金额1" DESC, _id LIMIT 100"#;
    let t = Instant::now();
    let p1 = sql(&ws, &alice(), q).unwrap();
    let first = ms(t);
    let t = Instant::now();
    sql(&ws, &alice(), &q.replace("LIMIT 100", "LIMIT 100 OFFSET 100")).unwrap();
    println!("sql filter+sort, page of 100           first {:>6.1} ms  next {:>6.1} ms   ({} rows)", first, ms(t), p1["rows"].as_array().unwrap().len());
    let t = Instant::now();
    sql(&ws, &alice(), "SELECT count(*) FROM big").unwrap();
    println!("sql count(*)                           {:>9.1} ms", ms(t));
    let t = Instant::now();
    ws.query(&alice(), &json!({ "text": "zzz-not-there", "at": "big" })).unwrap();
    println!("text query over the table               {:>9.1} ms", ms(t));

    let t = Instant::now();
    let cp = ws.checkpoint(&alice()).unwrap();
    println!("checkpoint (materialize all)           {:>9.1} ms", ms(t));
    let t = Instant::now();
    assert_eq!(ws.checkpoint(&alice()).unwrap().content_root, cp.content_root);
    println!("checkpoint again (cached objects)      {:>9.1} ms", ms(t));
    let t = Instant::now();
    let ex = ws.export(&alice(), "share", true, None).unwrap();
    let pkg = std::fs::metadata(fetched(&ws.objects, &ex)).unwrap().len();
    println!("export share package                   {:>9.1} ms   {:.1} MiB", ms(t), pkg as f64 / 1048576.0);
    let t = Instant::now();
    let rep = ws.replica_bootstrap(&alice()).unwrap();
    println!("replica bootstrap                      {:>9.1} ms   {:.1} MiB", ms(t), std::fs::metadata(fetched(&ws.objects, &rep)).unwrap().len() as f64 / 1048576.0);
    // the temporary clone of a show (第三期规划 §8.3, M0 target ≤ 1 s): both databases, objects shared
    drop(ws);
    let t = Instant::now();
    let clone = env.svc.clone_for_show(&id, "sh_perf", "").unwrap();
    println!("show clone (doc + local, objects shared) {:>7.1} ms", ms(t));
    let t = Instant::now();
    env.svc.drop_clone(&clone).unwrap();
    println!("show clone removed                     {:>9.1} ms", ms(t));
    let mut ws = h.lock().unwrap();

    println!("\n== fixture: rich text, ~1000 blocks / ~100k chars ==");
    let blocks: Vec<Value> = (0..1000)
        .map(|i| json!({ "type": "paragraph", "attrs": { "block_id": format!("b{i:04}") },
                         "content": [{ "type": "text", "text": format!("第 {i} 段。{}", "这是一段用于容量探测的正文内容，包含中文与 ASCII mixed text。".repeat(2)) }] }))
        .collect();
    let chars: usize = blocks.iter().map(|b| b["content"][0]["text"].as_str().unwrap().chars().count()).sum();
    let t = Instant::now();
    ok(&mut ws, &alice(), json!([{ "op": "entity.create", "entity_id": "bigdoc", "type_id": "buckyos.richtext", "parent_id": "data",
        "order_key": "q", "payload": { "content": { "type": "doc", "content": blocks } } }]));
    println!("create ({chars} chars)                  {:>9.1} ms", ms(t));
    let st = ws.get_collab_state(&alice(), "bigdoc").unwrap();
    let client = richtext::load_doc(&base64::engine::general_purpose::STANDARD.decode(st["snapshot"].as_str().unwrap()).unwrap(), std::iter::empty()).unwrap();
    client.set_peer_id(99).unwrap();
    let lineage = st["lineage_id"].as_str().unwrap().to_string();
    let mut samples = Vec::new();
    for i in 0..100 {
        // an editor keystroke batch: one small CRDT update per commit
        let vv = client.oplog_vv();
        richtext::apply_block_ops(&client, &[BlockOp::Insert { position: Position::After(format!("b{:04}", i * 9)),
            blocks: vec![json!({ "type": "paragraph", "attrs": { "block_id": format!("k{i}") }, "content": [{ "type": "text", "text": "输入" }] })] }]).unwrap();
        let update = richtext::export_updates(&client, &vv).unwrap();
        let t = Instant::now();
        ok(&mut ws, &alice(), json!([{ "op": "richtext.apply_update", "entity_id": "bigdoc", "lineage_id": lineage,
            "update": base64::engine::general_purpose::STANDARD.encode(update) }]));
        samples.push(ms(t));
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!("apply_update commit                     p50 {:>6.2} ms  p95 {:>6.2} ms", samples[50], samples[95]);
    let idx = ws.read(&alice(), "bigdoc", None).unwrap()["content"]["blocks"]["b0500"]["hash"].clone();
    let t = Instant::now();
    ok(&mut ws, &alice(), json!([{ "op": "richtext.replace_block", "entity_id": "bigdoc", "block_id": "b0500", "expect": { "hash": idx },
        "node": { "type": "paragraph", "attrs": { "block_id": "b0500" }, "content": [{ "type": "text", "text": "块级替换" }] } }]));
    println!("block-level replace commit             {:>9.1} ms", ms(t));

    println!("\n== fixture: 1000 entities (groups, cells, records) ==");
    let t = Instant::now();
    // groups and Blocks live on a Surface (phase two §4.5)
    let mut ops = vec![
        json!({ "op": "entity.create", "entity_id": "probe-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "p",
                "payload": { "kind": "folder", "system": "surface_content", "surface_id": "probe" } }),
        json!({ "op": "entity.create", "entity_id": "probe", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "p",
                "payload": { "kind": "surface", "layout": { "mode": "free" }, "content_folder_id": "probe-content" } }),
    ];
    let mut key = None::<String>;
    for g in 0..20 {
        ops.push(json!({ "op": "entity.create", "entity_id": format!("g{g}"), "type_id": "buckyos.container", "parent_id": "probe",
                         "order_key": format!("r{g:02}x"), "placement": { "x": 0, "y": g * 400, "w": 1000, "h": 300 }, "payload": { "kind": "group" } }));
        for c in 0..49 {
            let k = aiworkspace_core::order_key::order_key_between(key.as_deref(), None).unwrap();
            ops.push(json!({ "op": "entity.create", "entity_id": format!("g{g}c{c}"), "type_id": "buckyos.cell", "parent_id": format!("g{g}"),
                             "order_key": k, "placement": { "x": c * 10, "y": 10, "w": 200, "h": 120 },
                             "payload": { "source_ref": { "entity_id": "tasks" }, "view": { "type": "table" }, "title": format!("视图 {g}-{c}") } }));
            key = Some(k);
        }
        key = None;
    }
    ok(&mut ws, &alice(), Value::Array(ops));
    println!("create 1000 entities in one commit     {:>9.1} ms", ms(t));
    let t = Instant::now();
    let outline = ws.outline(&alice()).unwrap();
    println!("outline of {} entities               {:>9.1} ms", outline["entities"].as_array().unwrap().len(), ms(t));
    let t = Instant::now();
    assert_eq!(ws.verify_refs().unwrap()["ok"], true);
    println!("reference index full rebuild + compare {:>9.1} ms", ms(t));
    // deleting a source referenced by ~980 cells is refused with the referrer list
    let life = ws.read(&alice(), "tasks", None).unwrap()["life_rev"].clone();
    let t = Instant::now();
    let r = commit(&mut ws, &alice(), json!([{ "op": "entity.delete", "entity_id": "tasks", "subtree": { "delete": ["task-42-details"] }, "expect": { "rev": life } }]));
    println!("delete referenced source (refused)     {:>9.1} ms   {}", ms(t), code(&r));

    let head = ws.head_seq;
    let size = file_size(&ws);
    drop(ws);
    env.svc.close(&id);
    let t = Instant::now();
    let h = env.svc.workspace(&id).unwrap();
    let ws = h.lock().unwrap();
    let open = ms(t);
    let t = Instant::now();
    ws.read(&alice(), "bigdoc", None).unwrap();
    ws.get_collab_state(&alice(), "bigdoc").unwrap();
    println!("\nreopen workspace                       {:>9.1} ms   first rich text load {:.1} ms", open, ms(t));
    println!("head_seq {head}, doc.sqlite(+wal) {:.1} MiB, peak RSS {:.0} MiB", size as f64 / 1048576.0, rss_mb());
}

// The scenes of the kernel performance TODO (`notepads/aiws-kernel-performance-todo.md` §2), one test each: large
// Workspaces where an operation once grew with the square of its size. Numbers only, no thresholds.
//
//   cargo test -p aiworkspace-store --release --test perf kernel_ -- --ignored --nocapture --test-threads=1

fn p50(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.total_cmp(b));
    samples[samples.len() / 2]
}

fn blank(env: &Env) -> std::sync::Arc<std::sync::Mutex<Workspace>> {
    let id = env.svc.create_workspace(&alice(), "perf", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    env.svc.workspace(&id).unwrap()
}

fn small_table(id: &str, unique: bool) -> Value {
    json!({ "op": "entity.create", "entity_id": id, "type_id": "buckyos.table-source", "parent_id": "data", "order_key": format!("p{id}x"), "name": id,
            "payload": { "fields": [{ "field_id": "title", "name": "标题", "type": "text" }, { "field_id": "n", "name": "数值", "type": "number", "unique": unique },
                                    { "field_id": "note", "name": "备注", "type": "text" }] } })
}

fn rows(from: usize, n: usize) -> Vec<Value> {
    (from..from + n).map(|k| json!({ "record_id": format!("r{k:07}"), "values": { "title": format!("第 {k} 条记录"), "n": k, "note": format!("一些备注文字 {k}") } })).collect()
}

fn insert_rows(ws: &mut Workspace, table: &str, n: usize) {
    for from in (0..n).step_by(1000) {
        ok(ws, &alice(), json!([{ "op": "table.insert_records", "source_id": table, "records": rows(from, 1000) }]));
    }
}

fn canvas(id: &str, prefix: &str, blocks: usize) -> Vec<Value> {
    let mut ops = vec![
        json!({ "op": "entity.create", "entity_id": format!("{id}-content"), "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": format!("p{id}x"),
                "payload": { "kind": "folder", "system": "surface_content", "surface_id": id } }),
        json!({ "op": "entity.create", "entity_id": id, "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": format!("p{id}x"),
                "payload": { "kind": "surface", "layout": { "mode": "free" }, "content_folder_id": format!("{id}-content"), "title": id } }),
    ];
    let mut key = None::<String>;
    for c in 0..blocks {
        let k = aiworkspace_core::order_key::order_key_between(key.as_deref(), None).unwrap();
        ops.push(json!({ "op": "entity.create", "entity_id": format!("{prefix}{c}"), "type_id": "buckyos.cell", "parent_id": id, "order_key": k,
                         "placement": { "x": c * 10, "y": 10, "w": 200, "h": 120 },
                         "payload": { "source_ref": { "entity_id": "t" }, "view": { "type": "table" }, "title": format!("视图 {prefix}{c}") } }));
        key = Some(k);
    }
    ops
}

/// `n` entities: canvases of 98 views of the table `t`.
fn canvases(ws: &mut Workspace, n: usize) {
    ok(ws, &alice(), json!([small_table("t", false)]));
    for s in 0..n / 100 {
        let id = format!("s{s:03}");
        ok(ws, &alice(), Value::Array(canvas(&id, &format!("{id}-c"), 98)));
    }
}

fn retitle(ws: &Workspace, id: &str, title: &str) -> Value {
    let rev = ws.read(&alice(), id, None).unwrap()["content"]["key_revs"]["title"].clone();
    json!({ "op": "entity.set_keys", "entity_id": id, "keys": [{ "key": "title", "value": title, "expect": { "rev": rev } }] })
}

#[test]
#[ignore]
fn kernel_delete_and_undo_a_canvas() {
    let env = env();
    let h = blank(&env);
    let mut ws = h.lock().unwrap();
    ok(&mut ws, &alice(), json!([small_table("t", false)]));
    let t = Instant::now();
    ok(&mut ws, &alice(), Value::Array(canvas("s", "c", 2000)));
    println!("create a canvas of 2000 blocks                      {:>9.1} ms", ms(t));
    let life = ws.read(&alice(), "s", None).unwrap()["life_rev"].clone();
    let ids: Vec<String> = (0..2000).map(|c| format!("c{c}")).collect();
    let t = Instant::now();
    let r = ok(&mut ws, &alice(), json!([{ "op": "entity.delete", "entity_id": "s", "subtree": { "delete": ids }, "expect": { "rev": life } }]));
    println!("delete it                                           {:>9.1} ms", ms(t));
    let req = json!({ "epoch": ws.epoch, "commit_id": r["commit_id"], "idempotency_key": "undo-canvas" });
    let t = Instant::now();
    assert_eq!(ws.undo(&alice(), &req)["status"], "accepted");
    println!("undo the deletion                                   {:>9.1} ms", ms(t));
}

#[test]
#[ignore]
fn kernel_insert_records() {
    let env = env();
    let h = blank(&env);
    let mut ws = h.lock().unwrap();
    ok(&mut ws, &alice(), json!([small_table("t", false),
        { "op": "entity.create", "entity_id": "tree", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "w", "name": "tree",
          "payload": { "fields": [{ "field_id": "title", "name": "T", "type": "text" },
                                  { "field_id": "parent", "name": "P", "type": "object_ref", "ref_purpose": "record", "ref_table": "tree" }], "tree": { "parent_field": "parent" } } }]));
    let t = Instant::now();
    ok(&mut ws, &alice(), json!([{ "op": "table.insert_records", "source_id": "t", "records": rows(0, 10_000) }]));
    println!("insert 10000 records in one op                      {:>9.1} ms", ms(t));
    let records: Vec<Value> = (0..4000)
        .map(|k| {
            let mut values = json!({ "title": format!("任务 {k}") });
            if k >= 20 {
                values["parent"] = json!({ "entity_id": "tree", "selector": { "kind": "table_record", "record_id": format!("r{:07}", k % 20) }, "version": { "mode": "live_head" } });
            }
            json!({ "record_id": format!("r{k:07}"), "values": values })
        })
        .collect();
    let t = Instant::now();
    ok(&mut ws, &alice(), json!([{ "op": "table.insert_records", "source_id": "tree", "records": records }]));
    println!("insert 4000 records with a parent in a tree table   {:>9.1} ms", ms(t));
}

#[test]
#[ignore]
fn kernel_edit_beside_50000_records() {
    const N: usize = 50_000;
    let env = env();
    let h = blank(&env);
    let mut ws = h.lock().unwrap();
    ok(&mut ws, &alice(), json!([small_table("t", false), small_table("u", true)]));
    ok(&mut ws, &alice(), Value::Array(canvas("s", "c", 200)));
    insert_rows(&mut ws, "t", N);
    let ops: Vec<Value> = (0..200).map(|k| retitle(&ws, &format!("c{k}"), &format!("批量 {k}"))).collect();
    let t = Instant::now();
    ok(&mut ws, &alice(), Value::Array(ops));
    println!("retitle 200 blocks in one commit                    {:>9.1} ms", ms(t));
    insert_rows(&mut ws, "u", N);
    for (label, table, field) in [("plain field", "t", "title"), ("unique field", "u", "n")] {
        let mut samples = Vec::new();
        for k in 0..40usize {
            let rid = format!("r{:07}", k * 37);
            let rev = ws.read(&alice(), table, Some(&json!({ "kind": "table_cell", "record_id": rid, "field_id": field }))).unwrap()["content"]["rev"].clone();
            let value = if field == "n" { json!(10_000_000 + k) } else { json!(format!("新标题 {k}")) };
            let t = Instant::now();
            ok(&mut ws, &alice(), json!([{ "op": "table.set_values", "source_id": table, "values": [{ "record_id": rid, "field_id": field, "value": value, "expect": { "rev": rev } }] }]));
            samples.push(ms(t));
        }
        println!("edit one cell of a 50000-row table, {label:<12}    {:>9.2} ms", p50(samples));
    }
}

#[test]
#[ignore]
fn kernel_move_one_block() {
    for n in [1000usize, 10_000] {
        let env = env();
        let h = blank(&env);
        let mut ws = h.lock().unwrap();
        canvases(&mut ws, n);
        let mut samples = Vec::new();
        for k in 0..60usize {
            let id = format!("s{:03}-c{}", k % (n / 100), k % 98);
            let rev = ws.read(&alice(), &id, None).unwrap()["struct_rev"].clone();
            let t = Instant::now();
            ok(&mut ws, &alice(), json!([{ "op": "tree.place", "entity_id": id, "placement": { "x": k, "y": 3, "w": 200, "h": 120 }, "expect": { "rev": rev } }]));
            samples.push(ms(t));
        }
        println!("move one block, {n:>5} entities                      {:>9.2} ms", p50(samples));
    }
}

#[test]
#[ignore]
fn kernel_read_with_5000_members() {
    let env = env();
    let h = blank(&env);
    let mut ws = h.lock().unwrap();
    canvases(&mut ws, 1100);
    ws.acl_set(&alice(), &json!([{ "subject": "bob", "resource": "/", "allow": ["read"] }])).unwrap();
    let targets: Vec<Value> = (0..11).flat_map(|s| (0..98).map(move |c| json!({ "entity_id": format!("s{s:03}-c{c}") }))).take(1000).collect();
    for members in [0usize, 5000] {
        if members > 0 {
            ws.acl_set_group(&alice(), "team", None, None).unwrap();
            for k in 0..members / 500 {
                let add: Vec<String> = (0..500).map(|i| format!("user{k}x{i}")).collect();
                ws.acl_members(&alice(), "team", &add, &[]).unwrap();
            }
            ws.acl_set(&alice(), &json!([{ "subject": "@team", "resource": "/", "allow": ["read"] }])).unwrap();
        }
        let t = Instant::now();
        for target in &targets {
            ws.read_as(&bob(), target).unwrap();
        }
        println!("read 1000 objects, {members:>4} group members              {:>9.1} ms", ms(t));
        let t = Instant::now();
        assert!(ws.read_many(&bob(), &targets).iter().all(Result::is_ok));
        println!("the same in one request, {members:>4} group members        {:>9.1} ms", ms(t));
    }
}

#[test]
#[ignore]
fn kernel_replica() {
    for (entities, records) in [(3000usize, 20_000usize), (10_000, 100_000)] {
        let env = env();
        let h = blank(&env);
        let mut ws = h.lock().unwrap();
        canvases(&mut ws, entities);
        insert_rows(&mut ws, "t", records);
        let boot = ws.replica_bootstrap(&alice()).unwrap();
        let confirmed = aiworkspace_core::replica::load_rows(&replica_tables(fetched(&ws.objects, &boot).to_str().unwrap())).unwrap();
        let mut rep = aiworkspace_core::replica::Replica::new("alice", &ws.workspace_id, &ws.epoch, confirmed, boot["head_seq"].as_u64().unwrap(), 77);
        let place = |ws: &Workspace, id: &str| {
            let rev = ws.read(&alice(), id, None).unwrap()["struct_rev"].clone();
            request(ws, json!([{ "op": "tree.place", "entity_id": id, "placement": { "x": 5, "y": 3, "w": 200, "h": 120 }, "expect": { "rev": rev } }]))
        };
        let remote = |ws: &mut Workspace, rep: &aiworkspace_core::replica::Replica, req: &Value| {
            assert_eq!(ws.commit(req, &alice(), &Default::default())["status"], "accepted");
            ws.get_changes(&alice(), &rep.epoch, rep.confirmed_seq, 500, true).unwrap()["changes"].as_array().unwrap().clone()
        };
        println!("replica of {entities} entities, {records} records");
        let access = aiworkspace_core::access::Access::full("alice");
        let t = Instant::now();
        assert!(aiworkspace_core::read::outline(&rep.working, &access).unwrap().len() >= entities);
        println!("  outline                                           {:>9.1} ms", ms(t));
        let req = place(&ws, "s000-c1");
        let t = Instant::now();
        assert_eq!(rep.submit_local(&req)["status"], "saved_locally");
        println!("  a local move                                      {:>9.2} ms", ms(t));
        let events = remote(&mut ws, &rep, &req);
        let t = Instant::now();
        rep.apply_remote(&events).unwrap();
        println!("  its confirmation, nothing else pending            {:>9.1} ms", ms(t));
        let req = place(&ws, "s000-c2");
        let events = remote(&mut ws, &rep, &req);
        let t = Instant::now();
        rep.apply_remote(&events).unwrap();
        println!("  a remote change, nothing pending                  {:>9.1} ms", ms(t));
        let (mine, theirs) = (place(&ws, "s000-c3"), place(&ws, "s000-c4"));
        assert_eq!(rep.submit_local(&mine)["status"], "saved_locally");
        let events = remote(&mut ws, &rep, &theirs);
        let t = Instant::now();
        rep.apply_remote(&events).unwrap();
        println!("  a remote change, one local edit pending           {:>9.1} ms", ms(t));
    }
}

fn history_bytes(ws: &Workspace) -> f64 {
    let conn = rusqlite::Connection::open(ws.dir.join("doc.sqlite")).unwrap();
    let n: i64 = conn.query_row("SELECT coalesce(sum(length(CAST(rows_json AS BLOB))), 0) FROM commit_deltas", [], |r| r.get(0)).unwrap();
    n as f64 / 1048576.0
}

#[test]
#[ignore]
fn kernel_history_growth() {
    let env = env();
    let h = blank(&env);
    let mut ws = h.lock().unwrap();
    let blocks: Vec<Value> = (0..4000)
        .map(|i| json!({ "type": "paragraph", "attrs": { "block_id": format!("p{i:05}") },
                         "content": [{ "type": "text", "text": format!("第 {i} 段。这是一段正文内容，包含中文、English words 与数字。这是一段正文内容。") }] }))
        .collect();
    ok(&mut ws, &alice(), json!([{ "op": "entity.create", "entity_id": "doc", "type_id": "buckyos.richtext", "parent_id": "data", "order_key": "r",
        "payload": { "content": { "type": "doc", "content": blocks } } }, { "op": "entity.create", "entity_id": "dir", "type_id": "buckyos.dir", "parent_id": "data", "order_key": "s", "payload": { "members": {} } }]));
    let before = history_bytes(&ws);
    let mut samples = Vec::new();
    for k in 0..10 {
        let id = format!("p{:05}", k * 3);
        let hash = ws.read(&alice(), "doc", None).unwrap()["content"]["blocks"][&id]["hash"].clone();
        let t = Instant::now();
        ok(&mut ws, &alice(), json!([{ "op": "richtext.replace_block", "entity_id": "doc", "block_id": id, "expect": { "hash": hash },
            "node": { "type": "paragraph", "attrs": { "block_id": id }, "content": [{ "type": "text", "text": format!("改写 {k}") }] } }]));
        samples.push(ms(t));
    }
    println!("replace one block of 4000                           {:>9.1} ms   history +{:.2} MiB each", p50(samples), (history_bytes(&ws) - before) / 10.0);
    let before = history_bytes(&ws);
    let t = Instant::now();
    for k in 0..400 {
        let object = ws.stage_asset(&alice(), format!("file {k}").as_bytes()).unwrap()["object_id"].clone();
        ok(&mut ws, &alice(), json!([{ "op": "dir.set_member", "entity_id": "dir", "name": format!("IMG_{k:05}.jpg"), "member": { "kind": "file", "object_id": object }, "expect": { "rev": 0 } }]));
    }
    println!("400 files into one directory, a commit each         {:>9.1} ms   history +{:.1} MiB", ms(t), history_bytes(&ws) - before);
    for together in [10, 100] {
        let id = format!("dir{together}");
        ok(&mut ws, &alice(), json!([{ "op": "entity.create", "entity_id": id, "type_id": "buckyos.dir", "parent_id": "data", "order_key": "s", "payload": { "members": {} } }]));
        let (before, t) = (history_bytes(&ws), Instant::now());
        for first in (0..400).step_by(together) {
            let files = (first..first + together)
                .map(|k| aiworkspace_store::directory::DirUpload {
                    name: format!("IMG_{k:05}.jpg"),
                    object_id: ws.stage_asset(&alice(), format!("file {k}").as_bytes()).unwrap()["object_id"].as_str().unwrap().into(),
                    link: None,
                })
                .collect();
            for added in ws.finish_dir_uploads(&alice(), &id, files, (1 << 20, 1 << 20)).unwrap() {
                added.unwrap();
            }
        }
        println!("  {together:>3} files a commit                                {:>9.1} ms   history +{:.1} MiB", ms(t), history_bytes(&ws) - before);
    }
}

#[test]
#[ignore]
fn kernel_answers_of_a_class() {
    const PEOPLE: usize = 100;
    const TASKS: usize = 20;
    let env = env();
    let src = blank(&env);
    let id = {
        let mut ws = src.lock().unwrap();
        let fx: Value = serde_json::from_str(include_str!("../../fixtures/presentation/commits.json")).unwrap();
        for c in fx["commits"].as_array().unwrap() {
            ok(&mut ws, &alice(), c["operations"].clone());
        }
        for feed in ["tasks", "my_responses", "responses", "participants", "results"] {
            aiworkspace_store::session::feed_sample(&mut ws, &alice(), feed, false).unwrap();
        }
        ws.workspace_id.clone()
    };
    let v = env.svc.session_create(&alice(), &json!({ "workspace_id": id, "path_id": "path-intro", "policy": {} })).unwrap();
    let mut s = env.svc.sessions.require(v["session"]["session_id"].as_str().unwrap()).unwrap();
    let presenter = env.svc.require_actor(&s, &alice(), None).unwrap();
    let invite = env.svc.session_invite(&s, &presenter, &json!({ "kind": "at" })).unwrap();
    let invite = env.svc.sessions.invite_by_token(invite["invite"]["token"].as_str().unwrap()).unwrap().unwrap();
    let t = Instant::now();
    let class: Vec<_> = (0..PEOPLE)
        .map(|i| {
            let who = aiworkspace_store::workspace::Caller::user(&format!("student{i:03}"));
            env.svc.session_join(&s, &who, Some(&invite), Some(&who.principal)).unwrap().0
        })
        .collect();
    println!("{PEOPLE} people join                                     {:>9.1} ms", ms(t));
    env.svc.session_start(&mut s, &presenter).unwrap();
    for q in 0..TASKS {
        let r = env.svc.session_task(&s, &presenter, &json!({ "op": "create", "command_id": format!("k{q}"), "task": { "title": format!("Q{q}"), "mode": "open" } })).unwrap();
        let task = r["task_id"].as_str().unwrap();
        let t = Instant::now();
        for (i, who) in class.iter().enumerate() {
            env.svc.session_respond(&s, who, &json!({ "task_id": task, "content": { "choice": i % 4 }, "command_id": format!("a{q}-{i}") })).unwrap();
        }
        if [0, 4, 9, 19].contains(&q) {
            println!("one answer to question {:>2}                           {:>9.2} ms", q + 1, ms(t) / PEOPLE as f64);
        }
    }
}

fn now_open() -> (f64, usize) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb: f64 = status.lines().find_map(|l| l.strip_prefix("VmRSS:")).and_then(|l| l.split_whitespace().next()?.parse().ok()).unwrap_or(0.0);
    (kb / 1024.0, std::fs::read_dir("/proc/self/fd").map_or(0, |d| d.count()))
}

/// What Workspaces cost while they stay open: the timers open every one, and nothing closes them.
#[test]
#[ignore]
fn kernel_100_open_workspaces() {
    let first = env();
    let mut ids = Vec::new();
    for _ in 0..100 {
        let h = blank(&first);
        let mut ws = h.lock().unwrap();
        canvases(&mut ws, 1000);
        insert_rows(&mut ws, "t", 2000);
        ids.push(ws.workspace_id.clone());
    }
    let env = first.reopen();
    let before = now_open();
    let t = Instant::now();
    for id in &ids {
        env.svc.workspace(id).unwrap();
    }
    let opened = now_open();
    println!("open 100 workspaces                               {:>9.1} ms   +{:.1} MiB, +{} files", ms(t), opened.0 - before.0, opened.1 - before.1);
    for id in &ids {
        let h = env.svc.workspace(id).unwrap();
        let ws = h.lock().unwrap();
        ws.outline(&alice()).unwrap();
        sql(&ws, &alice(), "SELECT * FROM \"~t\" LIMIT 200").unwrap();
    }
    let read = now_open();
    println!("  and read the outline and a page of each                         +{:.1} MiB, +{} files", read.0 - before.0, read.1 - before.1);
}

/// A wish looks at everything its Workspace holds before the model is asked anything.
#[test]
#[ignore]
fn kernel_wish_stage() {
    use aiworkspace_store::wish::context::{Stage, StageKind, StageOptions};
    let env = env();
    let h = blank(&env);
    let mut ws = h.lock().unwrap();
    canvases(&mut ws, 1000);
    for n in 0..20 {
        let id = format!("t{n:02}");
        ok(&mut ws, &alice(), json!([small_table(&id, false)]));
        insert_rows(&mut ws, &id, 5000);
    }
    let video = ws.stage_asset(&alice(), &vec![7u8; 30 << 20]).unwrap()["object_id"].clone();
    ok(&mut ws, &alice(), json!([
        { "op": "entity.create", "entity_id": "video", "type_id": "buckyos.asset-ref", "parent_id": "data", "order_key": "y", "payload": { "object_id": video, "media_type": "application/octet-stream", "file_name": "video.bin" } },
        { "op": "entity.create", "entity_id": "wish", "type_id": "buckyos.wish", "parent_id": "s000-content", "order_key": "w", "name": "分析",
          "payload": { "title": "分析", "prompt": "按月汇总", "executor": "xllm", "output_mode": "overwrite", "inputs": [{ "entity_id": "t00" }, { "entity_id": "video" }],
                       "output": { "container_id": "s000-content", "surface_id": "s000", "name": "结果" } } },
    ]));
    for (name, kind) in [("analysis", StageKind::Analyze), ("coding", StageKind::Code)] {
        let dir = tempfile::tempdir().unwrap();
        let o = StageOptions { kind, location: Value::Null, request: json!({}), catalog: json!([]), controls: json!({ "controls": [] }), map_budget_chars: 16_000,
                               materialize: kind != StageKind::Analyze, manifest: None, release: None };
        let before = rss_mb();
        let t = Instant::now();
        Stage::open(ws.wish_snapshot(&alice()).unwrap(), "wish", "run", &dir.path().join("run"), &o).unwrap();
        println!("the stage of a wish's {name:<8} (100000 records)     {:>9.1} ms   peak +{:.1} MiB", ms(t), rss_mb() - before);
    }
}
