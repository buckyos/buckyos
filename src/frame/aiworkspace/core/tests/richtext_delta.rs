//! The delta of a rich text change holds the update bytes and the position versions it gave (内核性能 H2); a replica
//! reads the ast and the block index off the document it continues. Random histories: block operations, moves,
//! several operations in one Commit, editors that merge late — after every Commit the replica's state is the
//! planner's.

use aiworkspace_core::access::Access;
use aiworkspace_core::model::*;
use aiworkspace_core::plan::{plan_commit, CommitRequest, Limits, PlanEnv};
use aiworkspace_core::replica::{changes_to_rows, dump_rows, load_rows, rows_to_changes, state_digest};
use aiworkspace_core::richtext::{self, BlockOp, Position};
use base64::Engine;
use loro::LoroDoc;
use serde_json::{json, Value};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
    fn pick<T: Clone>(&mut self, of: &[T]) -> Option<T> {
        (!of.is_empty()).then(|| of[self.below(of.len())].clone())
    }
}

fn para(id: &str, text: &str) -> Value {
    json!({ "type": "paragraph", "attrs": { "block_id": id }, "content": [{ "type": "text", "text": text }] })
}

fn env(seq: u64) -> PlanEnv {
    PlanEnv { seq, principal: "alice".into(), origin: "human".into(), run_id: None, now: "2026-12-23T00:00:00.000Z".into(), internal: false, import: false, schema_checks: true, replay: false, peer_id: 7, limits: Limits::default(), creator: None, import_trust_needs_manage: false }
}

struct World {
    server: MemStore,
    replica: MemStore,
    seq: u64,
    next_id: usize,
}

impl World {
    /// Plan `ops` as one Commit and apply its delta to the replica; `None` when the planner refused it.
    fn commit(&mut self, ops: Vec<Value>) -> Option<Value> {
        let seq = self.seq + 1;
        let req = CommitRequest::parse(&json!({ "protocol_version": PROTOCOL_VERSION, "workspace_id": "ws", "epoch": "ep", "idempotency_key": format!("k{seq}"), "operations": ops })).unwrap();
        let changes = plan_commit(&self.server, &req, &env(seq), &Access::full("alice")).ok()?.overlay.into_changes();
        let rows = changes_to_rows(&changes).unwrap();
        self.server.apply(changes);
        self.seq = seq;
        // as it travels: text
        let rows: Value = serde_json::from_str(&rows.to_string()).unwrap();
        let applied = rows_to_changes(&self.replica, &rows).unwrap();
        self.replica.apply(applied);
        assert_eq!(self.server.richtexts["doc"].meta.ast, self.replica.richtexts["doc"].meta.ast, "ast after {seq}: {ops:?}");
        assert_eq!(json!(self.server.richtexts["doc"].meta.block_index), json!(self.replica.richtexts["doc"].meta.block_index), "block index after {seq}: {ops:?}");
        assert_eq!(state_digest(&self.server).unwrap(), state_digest(&self.replica).unwrap(), "state after {seq}");
        Some(rows)
    }

    fn block(&mut self, rng: &mut Rng) -> Value {
        self.next_id += 1;
        let n = self.next_id;
        match rng.below(5) {
            0 => json!({ "type": "bullet_list", "attrs": { "block_id": format!("l{n}") }, "content": [
                { "type": "list_item", "attrs": { "block_id": format!("i{n}") }, "content": [para(&format!("ip{n}"), "项")] },
                { "type": "list_item", "attrs": { "block_id": format!("j{n}") }, "content": [para(&format!("jp{n}"), "目")] }] }),
            1 => json!({ "type": "blockquote", "attrs": { "block_id": format!("q{n}") }, "content": [para(&format!("qp{n}"), "引")] }),
            _ => para(&format!("p{n}"), &format!("第 {n} 段")),
        }
    }

    fn position(&self, rng: &mut Rng, blocks: &[String]) -> Value {
        match (rng.below(6), rng.pick(blocks)) {
            (0, _) | (_, None) => json!({ "start": true }),
            (1, _) => json!({ "end": true }),
            (2, Some(b)) => json!({ "first_child_of": b }),
            (3, Some(b)) => json!({ "before": b }),
            (_, Some(b)) => json!({ "after": b }),
        }
    }

    fn op(&mut self, rng: &mut Rng) -> Value {
        let index = self.server.richtexts["doc"].meta.block_index.clone();
        let blocks: Vec<String> = index.keys().cloned().collect();
        let target = rng.pick(&blocks).unwrap();
        let info = &index[&target];
        match rng.below(6) {
            0 | 1 => json!({ "op": "richtext.insert_blocks", "entity_id": "doc", "position": self.position(rng, &blocks), "blocks": [self.block(rng)] }),
            2 => json!({ "op": "richtext.delete_blocks", "entity_id": "doc", "blocks": [{ "block_id": target, "expect": { "hash": info.hash, "struct_rev": info.struct_rev } }] }),
            3 => {
                let paragraphs: Vec<String> = index.iter().filter(|(_, b)| b.node_type == "paragraph").map(|(id, _)| id.clone()).collect();
                let id = rng.pick(&paragraphs).unwrap_or(target);
                json!({ "op": "richtext.replace_block", "entity_id": "doc", "block_id": id, "expect": { "hash": index[&id].hash }, "node": para(&id, &format!("改 {}", rng.below(9))) })
            }
            _ => json!({ "op": "richtext.move_block", "entity_id": "doc", "block_id": target, "expect": { "struct_rev": info.struct_rev }, "position": self.position(rng, &blocks) }),
        }
    }
}

/// What an editor does between two saves: an edit or a move on its own copy, sent as an update.
fn editor_update(editor: &LoroDoc, rng: &mut Rng, n: usize) -> Option<Vec<u8>> {
    let before = editor.oplog_vv();
    let ast = richtext::decode_ast(editor).ok()?;
    let ids: Vec<String> = richtext::index_blocks(&ast).into_iter().filter(|(_, l)| l.node["type"] == "paragraph").map(|(id, _)| id).collect();
    let id = rng.pick(&ids)?;
    let op = match rng.below(3) {
        0 => BlockOp::Insert { position: Position::End, blocks: vec![para(&format!("e{n}"), "编辑器")] },
        1 => BlockOp::Move { block_id: id, position: Position::Start },
        _ => BlockOp::Replace { node: para(&id, &format!("写 {n}")), block_id: id },
    };
    richtext::apply_block_ops(editor, &[op]).ok()?;
    richtext::export_updates(editor, &before).ok()
}

#[test]
fn a_replica_reads_the_same_rich_text_off_the_updates() {
    let (mut accepted, mut multiple, mut merged) = (0, 0, 0);
    for seed in 0..12u64 {
        let mut rng = Rng(seed * 7919 + 1);
        let mut w = World { server: MemStore::with_root(), replica: MemStore::with_root(), seq: 0, next_id: 0 };
        // created and edited in one Commit
        w.commit(vec![
            json!({ "op": "entity.create", "entity_id": "doc", "type_id": TYPE_RICHTEXT, "parent_id": DATA_ID, "order_key": "c", "name": "doc",
                    "payload": { "content": { "type": "doc", "content": [para("a", "甲"), para("b", "乙"), para("c", "丙")] } } }),
            json!({ "op": "richtext.insert_blocks", "entity_id": "doc", "position": { "after": "a" }, "blocks": [para("a2", "甲二")] }),
        ]).expect("created");
        let mut editor = richtext::fork(&w.server.richtexts["doc"].doc);
        editor.set_peer_id(900_000 + seed).unwrap();
        for step in 0..60 {
            let mut ops: Vec<Value> = (0..[1, 1, 1, 2, 3][rng.below(5)]).map(|_| w.op(&mut rng)).collect();
            let late = rng.below(4) == 0;
            if late {
                if rng.below(3) == 0 {
                    let news = richtext::export_updates(&w.server.richtexts["doc"].doc, &editor.oplog_vv()).unwrap();
                    richtext::import_update(&editor, &news).unwrap();
                }
                let Some(update) = editor_update(&editor, &mut rng, step + 100 * seed as usize) else { continue };
                let op = json!({ "op": "richtext.apply_update", "entity_id": "doc", "lineage_id": w.server.richtexts["doc"].meta.lineage_id, "update": B64.encode(update) });
                ops.insert(rng.below(ops.len() + 1), op);
            }
            let several = ops.len() > 1;
            if w.commit(ops).is_some() {
                accepted += 1;
                multiple += usize::from(several);
                merged += usize::from(late);
            } else if late {
                // refused with the rest of its Commit: the editor starts over from the accepted text
                editor = richtext::fork(&w.server.richtexts["doc"].doc);
                editor.set_peer_id(1000 + seed * 100 + step as u64).unwrap();
            }
            if step % 20 == 19 {
                // the replica was closed and opened again
                let mut rows = dump_rows(&w.replica).unwrap();
                rows.as_object_mut().unwrap().entry("refs_deleted").or_insert(json!([]));
                w.replica = load_rows(&rows).unwrap();
            }
        }
    }
    assert!(accepted > 300 && multiple > 80 && merged > 50, "the histories were too poor: {accepted} accepted, {multiple} of several operations, {merged} merged");
}

#[test]
fn an_edit_of_a_long_text_leaves_a_short_delta() {
    let mut w = World { server: MemStore::with_root(), replica: MemStore::with_root(), seq: 0, next_id: 0 };
    let content: Vec<Value> = (0..800).map(|i| para(&format!("p{i}"), &format!("第 {i} 段的文字，写得不长也不短"))).collect();
    w.commit(vec![json!({ "op": "entity.create", "entity_id": "doc", "type_id": TYPE_RICHTEXT, "parent_id": DATA_ID, "order_key": "c", "name": "doc",
                          "payload": { "content": { "type": "doc", "content": content } } })]).unwrap();
    let hash = w.server.richtexts["doc"].meta.block_index["p400"].hash.clone();
    let rows = w.commit(vec![json!({ "op": "richtext.replace_block", "entity_id": "doc", "block_id": "p400", "expect": { "hash": hash }, "node": para("p400", "改过") })]).unwrap();
    assert!(rows.to_string().len() < 3000, "{} bytes", rows.to_string().len());
    let struct_rev = w.server.richtexts["doc"].meta.block_index["p400"].struct_rev;
    let rows = w.commit(vec![json!({ "op": "richtext.move_block", "entity_id": "doc", "block_id": "p400", "expect": { "struct_rev": struct_rev }, "position": { "start": true } })]).unwrap();
    assert!(rows.to_string().len() < 3000, "{} bytes", rows.to_string().len());
}

/// An editor that opened the text before somebody else's operation: what it types reaches the backend late.
struct Late {
    editor: LoroDoc,
    sent: loro::VersionVector,
}

impl Late {
    fn open(w: &World, peer: u64) -> Late {
        let editor = richtext::fork(&w.server.richtexts["doc"].doc);
        editor.set_peer_id(peer).unwrap();
        let sent = editor.oplog_vv();
        Late { editor, sent }
    }
    fn type_at_end(&self, block_id: &str, text: &str) {
        fn find(list: &loro::LoroList, id: &str) -> Option<loro::LoroText> {
            for i in 0..list.len() {
                let Some(map) = list.get(i).and_then(|v| v.into_container().ok()).and_then(|c| c.into_map().ok()) else { continue };
                let children = map.get("children").and_then(|v| v.into_container().ok()).and_then(|c| c.into_list().ok());
                let mine = map.get("attributes").and_then(|v| v.into_container().ok()).and_then(|c| c.into_map().ok()).and_then(|a| a.get("block_id")).and_then(|v| v.into_value().ok()).and_then(|v| v.into_string().ok());
                if mine.is_some_and(|m| m.as_str() == id) {
                    return children.and_then(|l| l.get(0)).and_then(|v| v.into_container().ok()).and_then(|c| c.into_text().ok());
                }
                if let Some(found) = children.and_then(|l| find(&l, id)) {
                    return Some(found);
                }
            }
            None
        }
        let list = self.editor.get_map("doc").get("children").unwrap().into_container().unwrap().into_list().unwrap();
        let run = find(&list, block_id).expect("the block's text");
        run.insert(run.len_unicode(), text).unwrap();
        self.editor.commit();
    }
    fn update(&self) -> Vec<u8> {
        richtext::export_updates(&self.editor, &self.sent).unwrap()
    }
    fn catch_up(&self, w: &World) {
        let news = richtext::export_updates(&w.server.richtexts["doc"].doc, &self.editor.oplog_vv()).unwrap();
        assert!(richtext::import_update(&self.editor, &news).unwrap());
    }
    fn op(&self, w: &World, update: &[u8], seen: bool) -> Value {
        let mut op = json!({ "op": "richtext.apply_update", "entity_id": "doc", "lineage_id": w.server.richtexts["doc"].meta.lineage_id, "update": B64.encode(update) });
        if seen {
            op["seen"] = json!(B64.encode(self.editor.oplog_vv().encode()));
        }
        op
    }
}

fn two_paragraphs() -> World {
    let mut w = World { server: MemStore::with_root(), replica: MemStore::with_root(), seq: 0, next_id: 0 };
    w.commit(vec![json!({ "op": "entity.create", "entity_id": "doc", "type_id": TYPE_RICHTEXT, "parent_id": DATA_ID, "order_key": "c", "name": "doc",
        "payload": { "content": { "type": "doc", "content": [para("a", "甲"), para("b", "乙")] } } })]).unwrap();
    w
}

fn plan(w: &World, op: Value) -> Result<(), Value> {
    let seq = w.seq + 1;
    let req = CommitRequest::parse(&json!({ "protocol_version": PROTOCOL_VERSION, "workspace_id": "ws", "epoch": "ep", "idempotency_key": format!("k{seq}"), "operations": [op] })).unwrap();
    plan_commit(&w.server, &req, &env(seq), &Access::full("alice")).map(|_| ()).map_err(|f| f.to_json())
}

fn text_of(w: &World, block_id: &str) -> Option<String> {
    let blocks = richtext::index_blocks(&w.server.richtexts["doc"].meta.ast);
    Some(blocks.get(block_id)?.node["content"].as_array().into_iter().flatten().filter_map(|n| n["text"].as_str()).collect())
}

fn order_of(w: &World) -> Vec<String> {
    w.server.richtexts["doc"].meta.ast["content"].as_array().unwrap().iter().map(|n| n["attrs"]["block_id"].as_str().unwrap().to_string()).collect()
}

fn replace(w: &World, id: &str, text: &str) -> Value {
    json!({ "op": "richtext.replace_block", "entity_id": "doc", "block_id": id, "expect": { "hash": w.server.richtexts["doc"].meta.block_index[id].hash }, "node": para(id, text) })
}

fn move_after(w: &World, id: &str, after: &str) -> Value {
    json!({ "op": "richtext.move_block", "entity_id": "doc", "block_id": id, "expect": { "struct_rev": w.server.richtexts["doc"].meta.block_index[id].struct_rev }, "position": { "after": after } })
}

#[test]
fn a_late_edit_is_kept_or_reported_never_dropped() {
    for seen in [false, true] {
        // nothing in between, or another block replaced: the edit is in the text
        for other in [false, true] {
            let mut w = two_paragraphs();
            let late = Late::open(&w, 41);
            late.type_at_end("a", "，半句话");
            if other {
                let op = replace(&w, "b", "丙");
                w.commit(vec![op]).unwrap();
            }
            let op = late.op(&w, &late.update(), seen);
            w.commit(vec![op]).unwrap();
            assert_eq!(text_of(&w, "a").as_deref(), Some("甲，半句话"));
        }
        // its block was moved, replaced or deleted: refused by name of the block, nothing changed
        let cases: [(&str, fn(&World) -> Value, &str); 3] = [
            ("moved", |w| move_after(w, "a", "b"), "REVISION_CONFLICT"),
            ("replaced", |w| replace(w, "a", "丁"), "REVISION_CONFLICT"),
            ("deleted", |w| {
                let info = &w.server.richtexts["doc"].meta.block_index["a"];
                json!({ "op": "richtext.delete_blocks", "entity_id": "doc", "blocks": [{ "block_id": "a", "expect": { "hash": info.hash, "struct_rev": info.struct_rev } }] })
            }, "TARGET_DELETED"),
        ];
        for (name, other, code) in cases {
            let mut w = two_paragraphs();
            let late = Late::open(&w, 42);
            late.type_at_end("a", "，半句话");
            let op = other(&w);
            w.commit(vec![op]).unwrap();
            let before = w.server.richtexts["doc"].meta.ast.clone();
            let refused = plan(&w, late.op(&w, &late.update(), seen)).unwrap_err();
            assert_eq!(refused["status"], "conflict", "{name}: {refused}");
            assert_eq!(refused["conflicts"][0]["code"], code, "{name}");
            assert_eq!(refused["conflicts"][0]["selector"]["block_id"], "a", "{name}");
            assert_eq!(w.server.richtexts["doc"].meta.ast, before, "{name}");
        }
    }
}

#[test]
fn an_editor_that_caught_up_sends_its_edit_onto_the_moved_block() {
    let mut w = two_paragraphs();
    let late = Late::open(&w, 43);
    late.type_at_end("a", "，半句话");
    let op = move_after(&w, "a", "b");
    w.commit(vec![op]).unwrap();
    late.catch_up(&w);
    // the text it had typed is gone from its own copy as well: it types it again where the block is now
    late.type_at_end("a", "，半句话");
    let op = late.op(&w, &late.update(), true);
    w.commit(vec![op.clone()]).unwrap();
    assert_eq!(order_of(&w), ["b", "a"]);
    assert_eq!(text_of(&w, "a").as_deref(), Some("甲，半句话"));
    // the same update again changes nothing and is no conflict
    w.commit(vec![op]).unwrap();
    assert_eq!(text_of(&w, "a").as_deref(), Some("甲，半句话"));
    // an edit that was taken back before the move reached the editor lost nothing
    let late = Late::open(&w, 44);
    late.type_at_end("b", "多");
    richtext::apply_block_ops(&late.editor, &[BlockOp::Insert { position: Position::End, blocks: vec![para("n", "新段")] }]).unwrap();
    let op = move_after(&w, "b", "a");
    w.commit(vec![op]).unwrap();
    assert!(plan(&w, late.op(&w, &late.update(), true)).is_err());
}

#[test]
fn an_edit_accepted_before_the_move_travels_with_the_block() {
    let mut w = two_paragraphs();
    let late = Late::open(&w, 45);
    late.type_at_end("a", "，半句话");
    let update = late.update();
    let op = late.op(&w, &update, true);
    w.commit(vec![op.clone()]).unwrap();
    let mv = move_after(&w, "a", "b");
    w.commit(vec![mv]).unwrap();
    assert_eq!((order_of(&w), text_of(&w, "a").as_deref()), (vec!["b".to_string(), "a".to_string()], Some("甲，半句话")));
    // delivered a second time after the move
    w.commit(vec![op]).unwrap();
    assert_eq!(text_of(&w, "a").as_deref(), Some("甲，半句话"));
}
