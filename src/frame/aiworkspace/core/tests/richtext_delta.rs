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
