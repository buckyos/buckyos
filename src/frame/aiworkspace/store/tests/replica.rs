//! The offline replica engine against a real backend Workspace (kernel side of
//! V15 and V17): local edits while disconnected, rebase on remote changes,
//! unknown results, conflicts, deleted targets and revoked permission — with
//! every local input still recoverable.

mod common;
use aiworkspace_core::materialize::{materialize, ObjectSink};
use aiworkspace_core::model::{EntityRow, MemStore};
use aiworkspace_core::replica::{dump_rows, load_rows, Replica};
use aiworkspace_core::WsResult;
use aiworkspace_store::workspace::{Caller, CommitOpts, Workspace};
use common::*;
use serde_json::{json, Map, Value};

/// Computes ids without storing anything: enough to compare content roots.
struct IdSink;
impl ObjectSink for IdSink {
    fn put_object(&mut self, obj_type: &str, canonical: &str) -> WsResult<String> {
        Ok(aiworkspace_core::canonical::build_obj_id(obj_type, canonical))
    }
    fn put_file(&mut self, bytes: &[u8]) -> WsResult<String> {
        let chunk = aiworkspace_core::canonical::chunk_id(bytes);
        Ok(aiworkspace_core::canonical::file_object(bytes.len() as u64, &chunk)?.0)
    }
}

fn root_of(m: &MemStore) -> String {
    materialize(m, &mut IdSink, &|_: &EntityRow| Ok(true), &mut |_, _| None).unwrap().content_root
}

fn bootstrap(ws: &mut Workspace, who: &Caller, peer: u64) -> Replica {
    let b = ws.replica_bootstrap(who).unwrap();
    let confirmed = load_rows(&replica_tables(fetched(&ws.objects, &b).to_str().unwrap())).unwrap();
    Replica::new(&who.principal, &ws.workspace_id, &ws.epoch, confirmed, b["head_seq"].as_u64().unwrap(), peer)
}

fn local(rep: &Replica, key: &str, ops: Value) -> Value {
    json!({ "protocol_version": "1.0", "workspace_id": rep.workspace_id, "epoch": rep.epoch, "idempotency_key": key, "session_id": "s1", "operations": ops })
}

fn working_cell(rep: &Replica, record: &str, field: &str) -> (Option<Value>, u64) {
    let r = &rep.working.records[&("tasks".to_string(), record.to_string())];
    (r.values.get(field).cloned(), r.value_rev(field))
}

/// What the browser Worker does with `take_confirmed_delta`: upsert by primary key, delete references.
fn apply_delta(disk: &mut Value, delta: &Value) {
    let keys: &[(&str, &[&str])] = &[
        ("entities", &["entity_id"]),
        ("tree_edges", &["child_id"]),
        ("table_fields", &["source_id", "field_id"]),
        ("table_records", &["source_id", "record_id"]),
        ("richtext_states", &["entity_id"]),
        ("refs", &["src_entity_id", "src_selector", "kind", "dst_workspace_id", "dst_entity_id", "dst_object_id", "dst_query_json"]),
        ("assets", &["object_id"]),
    ];
    let pk = |row: &Value, cols: &[&str]| cols.iter().map(|c| row[*c].to_string()).collect::<Vec<_>>();
    for (table, cols) in keys {
        let rows = disk[*table].as_array_mut().unwrap();
        if *table == "refs" {
            for gone in delta["refs_deleted"].as_array().unwrap() {
                rows.retain(|r| pk(r, cols) != pk(gone, cols));
            }
        }
        for row in delta[*table].as_array().unwrap() {
            rows.retain(|r| pk(r, cols) != pk(row, cols));
            rows.push(row.clone());
        }
    }
}

/// Pull everything after the confirmed position and rebase.
fn catch_up(ws: &Workspace, who: &Caller, rep: &mut Replica) -> Value {
    let changes = ws.get_changes(who, &rep.epoch.clone(), rep.confirmed_seq, 500, true).unwrap();
    rep.apply_remote(changes["changes"].as_array().unwrap()).unwrap()
}

/// The send loop of §6.4: one queued submission at a time, settle through the change stream.
fn send_all(ws: &mut Workspace, who: &Caller, rep: &mut Replica) -> Vec<(String, String)> {
    let mut outcomes = Vec::new();
    while let Some(req) = rep.next_to_send().unwrap() {
        let key = req["idempotency_key"].as_str().unwrap().to_string();
        rep.mark(&key, "sending", None).unwrap();
        let r = ws.commit(&req, who, &CommitOpts::default());
        let status = r["status"].as_str().unwrap().to_string();
        if status == "accepted" {
            catch_up(ws, who, rep); // the only path that advances the confirmed layer
        } else {
            rep.mark(&key, &status, Some(r)).unwrap();
        }
        outcomes.push((key, status));
    }
    outcomes
}

#[test]
fn offline_edit_rebase_and_send() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    ws.grant(&alice(), "bob", None, &["read".into(), "update".into(), "delete".into(), "structure".into()]).unwrap();
    let mut rep = bootstrap(&mut ws, &alice(), 4242);
    assert_eq!(root_of(&rep.confirmed), ws.checkpoint_ro(), "the replica starts as an exact copy of the readable state");

    // ---- offline: alice edits; nothing reaches the backend ----
    let head = ws.head_seq;
    let (_, rev) = working_cell(&rep, "task-42", "owner");
    assert_eq!(rep.submit_local(&local(&rep, "a/1", set_cell("task-42", "owner", json!("离线改一"), rev)))["status"], "saved_locally");
    // a second edit of the same cell builds on the first one's provisional version
    let (v, prov) = working_cell(&rep, "task-42", "owner");
    assert_eq!((v, prov > head), (Some(json!("离线改一")), true));
    rep.submit_local(&local(&rep, "a/2", set_cell("task-42", "owner", json!("离线改二"), prov)));
    assert_eq!(rep.pending[1].request["operations"][0]["values"][0]["expect"], json!({ "after": "a/1" }), "stored as a dependency, not a provisional number");
    let (_, rb) = working_cell(&rep, "task-44", "budget");
    rep.submit_local(&local(&rep, "a/3", set_cell("task-44", "budget", json!("20"), rb)));
    let (_, r41) = working_cell(&rep, "task-41", "owner");
    rep.submit_local(&local(&rep, "a/4", set_cell("task-41", "owner", json!("给已删记录的修改"), r41)));
    rep.submit_local(&local(&rep, "a/5", json!([
        { "op": "entity.create", "entity_id": "offline-grp", "type_id": "buckyos.container", "parent_id": "surface-main", "order_key": "n", "payload": { "kind": "group" } },
        { "op": "richtext.insert_blocks", "entity_id": "notes", "position": { "after": "n-title" },
          "blocks": [{ "type": "paragraph", "attrs": { "block_id": "offline-p" }, "content": [{ "type": "text", "text": "离线写的段落" }] }] }])));
    // invalid local input is refused locally by the same rules and is not queued
    let bad = rep.submit_local(&local(&rep, "a/bad", set_cell("task-42", "status", json!("option-nope"), 2)));
    assert_eq!((bad["status"].as_str(), rep.pending.len()), (Some("rejected"), 5));
    assert_eq!(ws.head_seq, head);
    assert_eq!(root_of(&rep.confirmed), ws.checkpoint_ro(), "local edits never touch the confirmed layer");

    // ---- the replica is closed and reopened: confirmed rows + pending rows are all there is ----
    let saved_rows = dump_rows(&rep.confirmed).unwrap();
    let saved_pending = rep.pending_json();
    let (seq, epoch) = (rep.confirmed_seq, rep.epoch.clone());
    let working_before = root_of(&rep.working);
    drop(rep);
    let mut rep = Replica::new("alice", &id, &epoch, load_rows(&saved_rows).unwrap(), seq, 4243);
    rep.restore_pending(saved_pending.as_array().unwrap());
    assert_eq!(rep.pending.len(), 5);
    assert_eq!(working_cell(&rep, "task-42", "owner").0, Some(json!("离线改二")), "the working view is rebuilt from confirmed + pending");
    assert_eq!(root_of(&rep.working), working_before);

    // ---- meanwhile bob works online ----
    let rv = cell_rev(&ws, &bob(), "task-44", "budget");
    ok(&mut ws, &bob(), set_cell("task-44", "budget", json!("99"), rv)); // collides with a/3
    let rv = cell_rev(&ws, &bob(), "task-43", "owner");
    ok(&mut ws, &bob(), set_cell("task-43", "owner", json!("bob 改的"), rv)); // independent
    let rec = ws.read(&bob(), "tasks", Some(&json!({ "kind": "table_record", "record_id": "task-41" }))).unwrap()["content"]["rev"].clone();
    ok(&mut ws, &bob(), json!([{ "op": "table.delete_records", "source_id": "tasks", "records": [{ "record_id": "task-41", "expect": { "rev": rec } }] }]));

    // ---- reconnect: catch up first, then send ----
    let mut disk = saved_rows.clone();
    assert_eq!(rep.take_confirmed_delta().unwrap()["entities"], json!([]), "nothing to persist before a remote change");
    let r = catch_up(&ws, &alice(), &mut rep);
    let delta = rep.take_confirmed_delta().unwrap();
    assert!(delta["table_records"].as_array().unwrap().len() == 3 && delta["entities"].as_array().unwrap().len() < rep.confirmed.entities.len(), "only changed rows: {delta}");
    apply_delta(&mut disk, &delta);
    assert_eq!(root_of(&load_rows(&disk).unwrap()), ws.checkpoint_ro(), "rows on disk + delta == confirmed layer");
    assert_eq!(r["confirmed_seq"], json!(ws.head_seq));
    assert_eq!(root_of(&rep.confirmed), ws.checkpoint_ro(), "confirmed layer == backend state after replaying the change stream");
    let state = |rep: &Replica, key: &str| rep.pending.iter().find(|p| p.key == key).map(|p| p.state.clone());
    assert_eq!(state(&rep, "a/3").as_deref(), Some("conflict"), "bob changed the same cell");
    assert_eq!(state(&rep, "a/4").as_deref(), Some("conflict"), "its record was deleted meanwhile");
    assert_eq!(rep.pending.iter().find(|p| p.key == "a/4").unwrap().result.as_ref().unwrap()["code"], "TARGET_DELETED");
    assert_eq!(working_cell(&rep, "task-44", "budget").0, Some(json!("99.00")), "the working view shows the accepted remote value");
    assert_eq!(working_cell(&rep, "task-43", "owner").0, Some(json!("bob 改的")));
    assert_eq!(working_cell(&rep, "task-42", "owner").0, Some(json!("离线改二")), "unaffected local edits survive the rebase");
    let outcomes = send_all(&mut ws, &alice(), &mut rep);
    assert_eq!(outcomes, vec![("a/1".to_string(), "accepted".to_string()), ("a/2".to_string(), "accepted".to_string()), ("a/5".to_string(), "accepted".to_string())]);
    // nothing was lost: the two refused inputs are still there to inspect or export
    let kept: Vec<&str> = rep.pending.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(kept, vec!["a/3", "a/4"]);
    assert_eq!(rep.pending[0].request["operations"][0]["values"][0]["value"], "20");
    assert_eq!(root_of(&rep.confirmed), ws.checkpoint_ro());
    // the incremental rows written after every catch-up rebuild exactly the confirmed layer (references included)
    apply_delta(&mut disk, &rep.take_confirmed_delta().unwrap());
    let reloaded = load_rows(&disk).unwrap();
    assert_eq!(root_of(&reloaded), ws.checkpoint_ro());
    assert_eq!(reloaded.refs, rep.confirmed.refs);
    assert_eq!(reloaded.richtexts["notes"].meta.ast, rep.confirmed.richtexts["notes"].meta.ast);
    assert_eq!(root_of(&rep.working), ws.checkpoint_ro(), "no undecided submission is left in the view");
    assert_eq!(cell_rev(&ws, &alice(), "task-42", "owner"), rep.working.records[&("tasks".into(), "task-42".into())].value_rev("owner"));
    // the deleted record was not resurrected by the late edit
    assert!(ws.read(&alice(), "tasks", Some(&json!({ "kind": "table_record", "record_id": "task-41" }))).is_err());
    let notes = ws.read(&alice(), "notes", None).unwrap();
    assert_eq!(notes["content"]["content"]["content"][1]["attrs"]["block_id"], "offline-p");
    assert_eq!(rep.working.richtexts["notes"].meta.ast, notes["content"]["content"]);
}

#[test]
fn unknown_results_revoked_permission_and_epoch_change() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    ws.grant(&alice(), "bob", None, &["read".into(), "update".into()]).unwrap();
    let mut rep = bootstrap(&mut ws, &bob(), 777);
    let (_, rev) = working_cell(&rep, "task-42", "owner");
    rep.submit_local(&local(&rep, "b/1", set_cell("task-42", "owner", json!("bob 离线"), rev)));
    let (_, rev) = working_cell(&rep, "task-43", "owner");
    rep.submit_local(&local(&rep, "b/2", set_cell("task-43", "owner", json!("bob 第二条"), rev)));

    // 1. the commit reaches the backend but the response is lost
    let req = rep.next_to_send().unwrap().unwrap();
    rep.mark("b/1", "sending", None).unwrap();
    assert_eq!(ws.commit(&req, &bob(), &CommitOpts::default())["status"], "accepted");
    rep.mark("b/1", "unknown", None).unwrap();
    assert!(rep.next_to_send().unwrap().is_some(), "an undecided submission does not block independent ones");
    // meanwhile someone else changes the same cell again: an `unknown` row must not be judged by content
    let rv = cell_rev(&ws, &alice(), "task-42", "owner");
    ok(&mut ws, &alice(), set_cell("task-42", "owner", json!("alice 又改"), rv));
    let head = ws.head_seq;
    let r = catch_up(&ws, &bob(), &mut rep);
    assert_eq!(r["settled"], json!(["b/1"]), "recognized by its key in the change stream");
    assert_eq!((rep.pending.len(), ws.head_seq), (1, head), "settled without a second application");
    assert_eq!(working_cell(&rep, "task-42", "owner").0, Some(json!("alice 又改")));

    // 2. the response is lost and the commit never arrived: get_submission says not_found → resend unchanged
    let req = rep.next_to_send().unwrap().unwrap();
    rep.mark("b/2", "unknown", None).unwrap();
    catch_up(&ws, &bob(), &mut rep);
    assert_eq!(rep.pending[0].state, "unknown", "still undecided after catching up");
    assert_eq!(ws.get_submission(&bob(), &rep.epoch, "b/2").unwrap()["status"], "not_found");
    rep.mark("b/2", "queued", None).unwrap();
    assert_eq!(rep.next_to_send().unwrap().unwrap(), req, "same key, same content");

    // 3. permission is revoked while offline: the backend refuses, the input stays
    ws.grant(&alice(), "bob", None, &["read".into()]).unwrap();
    let outcomes = send_all(&mut ws, &bob(), &mut rep);
    assert_eq!(outcomes, vec![("b/2".to_string(), "rejected".to_string())]);
    assert_eq!(rep.pending[0].result.as_ref().unwrap()["code"], "PERMISSION_DENIED");
    assert_eq!(rep.pending[0].request["operations"][0]["values"][0]["value"], "bob 第二条", "recoverable");
    assert_eq!(working_cell(&rep, "task-43", "owner").0, Some(json!("赵")), "and no longer shown as if it were accepted");
    assert_eq!(root_of(&rep.working), root_of(&rep.confirmed));

    // 4. a lock_required object cannot be edited through the replica
    let meta = ws.read(&alice(), "notes", None).unwrap()["meta_rev"].clone();
    ok(&mut ws, &alice(), json!([{ "op": "entity.set_write_policy", "entity_id": "notes", "policy": "lock_required", "expect": { "rev": meta } }]));
    catch_up(&ws, &bob(), &mut rep);
    let r = rep.submit_local(&local(&rep, "b/3", json!([{ "op": "richtext.insert_blocks", "entity_id": "notes", "position": { "end": true },
        "blocks": [{ "type": "paragraph", "attrs": { "block_id": "x1" } }] }])));
    assert_eq!(r["code"], "LOCK_REQUIRED");

    // 5. the Workspace is restored from a package: the old epoch is dead, nothing is replayed onto the new history
    let pkg = { let r = ws.export(&alice(), "share", true, None).unwrap(); fetched(&ws.objects, &r) };
    drop(ws);
    env.svc.import(&alice(), &pkg, "restore", true).unwrap();
    let h = env.svc.workspace(&id).unwrap();
    let ws = h.lock().unwrap();
    assert_eq!(ws.get_changes(&bob(), &rep.epoch, rep.confirmed_seq, 10, true).unwrap_err().code.as_str(), "EPOCH_MISMATCH");
    let req = rep.pending[0].request.clone();
    drop(ws);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    assert_eq!(ws.commit(&req, &bob(), &CommitOpts::default())["code"], "EPOCH_MISMATCH");
    assert_eq!(rep.pending.len(), 1, "pending input is kept for the user, not discarded");
    // the replica turns a live intent into a conflict to resend onto the new history (D07), never replays it
    rep.mark(&req["idempotency_key"].as_str().unwrap().to_string(), "queued", None).unwrap();
    rep.epoch_mismatch("history replaced");
    assert_eq!((rep.pending[0].state.as_str(), rep.pending[0].result.as_ref().unwrap()["code"].as_str()), ("conflict", Some("EPOCH_MISMATCH")));
    assert_eq!(rep.pending[0].request, req, "the request is kept for the user");
    assert_eq!(root_of(&rep.working), root_of(&rep.confirmed), "it left the working view");
}

/// A commit accepted by a newer backend (an anchor kind this core does not know) must not stop
/// the replica: it is applied as it is and reads back as `unsupported`.
#[test]
fn replica_keeps_anchors_it_does_not_know() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let mut rep = bootstrap(&mut ws, &alice(), 4343);
    // stand-in for a newer backend: the import path keeps what a strict write would refuse
    let req = json!({ "protocol_version": "1.0", "workspace_id": ws.workspace_id, "epoch": ws.epoch, "idempotency_key": "newer/1",
        "operations": [{ "op": "entity.create", "entity_id": "note-future", "type_id": "buckyos.annotation", "parent_id": "data",
            "order_key": "zz", "payload": { "target": { "entity_id": "notes", "selector": { "kind": "richtext_line", "line": 2 } },
                "range": { "kind": "richtext_columns", "from": 1 }, "kind": "note", "body": "来自新版本" } }] });
    let r = ws.commit(&req, &alice(), &CommitOpts { internal: true, import: true, undoes: None, as_principal: None, maintenance: false, as_source: false, as_build: false, as_session: false, authorize_as: None, attribution: None, commit_id: None, import_trust_needs_manage: false });
    assert_eq!(r["status"], "accepted", "{r}");
    catch_up(&ws, &alice(), &mut rep);
    let read = aiworkspace_core::read::read(&rep.working, &aiworkspace_core::access::Access::full("alice"), "note-future", None).unwrap();
    assert_eq!(read["content"]["anchor"], json!({ "state": "unsupported", "level": "entity" }));
}

#[test]
fn an_asset_uploaded_after_the_replica_was_made_is_noted_and_then_plans_locally() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let mut rep = bootstrap(&mut ws, &alice(), 4444);
    let made = rep.submit_local(&local(&rep, "dir/1", json!([{ "op": "entity.create", "entity_id": "files", "type_id": "buckyos.dir", "parent_id": "data", "order_key": "zz", "payload": { "members": {} } }])));
    assert_eq!(made["status"], "saved_locally", "{made}");
    // uploaded from the replica's window: the service has it, the replica does not yet
    let staged = ws.stage_asset(&alice(), b"uploaded later").unwrap();
    let object_id = staged["object_id"].as_str().unwrap().to_string();
    let add = || json!([{ "op": "dir.set_member", "entity_id": "files", "name": "later.txt", "member": { "kind": "file", "object_id": object_id }, "expect": { "rev": 0 } }]);
    let refused = rep.submit_local(&local(&rep, "dir/2", add()));
    assert_eq!(refused["code"], "DEPENDENCY_UNAVAILABLE", "{refused}");
    rep.note_asset(aiworkspace_core::model::AssetInfo { object_id: object_id.clone(), media_type: staged["media_type"].as_str().unwrap().to_string(), size: staged["size"].as_u64().unwrap() });
    let saved = rep.submit_local(&local(&rep, "dir/3", add()));
    assert_eq!(saved["status"], "saved_locally", "{saved}");
    assert_eq!(rep.working.entities["files"].payload["members"]["later.txt"]["size"], json!(14));
    assert_eq!(send_all(&mut ws, &alice(), &mut rep), vec![("dir/1".to_string(), "accepted".to_string()), ("dir/3".to_string(), "accepted".to_string())]);
    assert_eq!(root_of(&rep.confirmed), ws.checkpoint_ro());
}

#[test]
fn sparse_order_pages_over_a_thousand_records_match_the_replica() {
    use common::memquery::{run_query, QuerySpec};
    use aiworkspace_core::model::ReadCtx;
    use aiworkspace_core::sqlview::{compile_view, Projection, ViewDef};

    let env = env();
    let id = env.svc.create_workspace(&alice(), "Row order", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    let rows: Vec<_> = (0..1000).rev().map(|i| json!({ "record_id": format!("r{i:04}"), "values": {} })).collect();
    ok(&mut ws, &alice(), json!([
        { "op": "entity.create", "entity_id": "rows", "parent_id": "data", "type_id": "buckyos.table-source", "order_key": "a",
          "payload": { "fields": [{ "field_id": "title", "name": "Title", "type": "text" }] } },
        { "op": "table.insert_records", "source_id": "rows", "records": rows }
    ]));
    ok(&mut ws, &alice(), json!([{ "op": "table.insert_records", "source_id": "rows", "records": [{ "record_id": "a_new", "values": {} }] }]));
    let rep = bootstrap(&mut ws, &alice(), 51);
    let table = rep.working.entity("rows").unwrap().unwrap();
    let fields = rep.working.fields("rows").unwrap();
    let mut expected: Vec<String> = (0..1000).map(|i| format!("r{i:04}")).chain(std::iter::once("a_new".to_string())).collect();
    for view in [
        json!({}),
        json!({ "row_order": { "r0999": "0000000000000001!r0499!p" } }),
        json!({ "row_order": { "r0999": "00000000000000ff!r0499!p" } }),
        json!({ "row_order": (0..1000).map(|i| (format!("r{i:04}"), json!(format!("0000000000000000!wish!{:04x}x", 999-i)))).collect::<Map<_, _>>() }),
    ] {
        let def = ViewDef::of_params(&view);
        match def.row_order.as_ref().map(Map::len) {
            Some(1) if expected[499] == "r0499" && expected[500] != "r0999" => { let moved = expected.remove(999); expected.insert(500, moved); }
            Some(1000) => { expected = (0..1000).rev().map(|i| format!("r{i:04}")).chain(std::iter::once("a_new".to_string())).collect(); }
            _ => {}
        }
        let c = compile_view("t", &fields, &def, Projection::Display).unwrap();
        assert!(c.sql.len() < 1024, "{}", c.sql);
        let mut spec = QuerySpec { limit: 137, row_order: def.row_order, ..Default::default() };
        for (page, chunk) in expected.chunks(spec.limit).enumerate() {
            let mut params = c.params.clone();
            params.extend([json!(spec.limit), json!(page * spec.limit)]);
            let q = ws.query(&alice(), &json!({ "sql": format!("{} LIMIT ? OFFSET ?", c.sql), "tables": { "t": "rows" }, "params": params })).unwrap();
            let online: Vec<_> = q["rows"].as_array().unwrap().iter().map(|r| r[0].as_str().unwrap()).collect();
            let q = run_query(&rep.working, &table, &spec).unwrap();
            let offline: Vec<_> = q["rows"].as_array().unwrap().iter().map(|r| r["record_id"].as_str().unwrap()).collect();
            assert_eq!(online, chunk);
            assert_eq!(offline, chunk);
            spec.cursor = q["next_cursor"].as_str().map(str::to_owned);
        }
        assert!(spec.cursor.is_none());
    }
}

#[test]
fn viewport_offline_roundtrip_preserves_the_full_edge() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let mut rep = bootstrap(&mut ws, &alice(), 412);
    let v = json!({"anchor":"bottom-left","dx":16,"dy":12,"w":336,"h":56,"role":"toolbar",
        "phone":{"anchor":"top-right","dy":10,"w":280}});
    let mut op = local(&rep, "viewport/1", json!([{
        "op":"entity.create", "entity_id":"bar", "type_id":"buckyos.cell", "parent_id":"surface-main",
        "order_key":"z", "payload":{"view":{"type":"label"},"title":"Pinned"},"placement":{"viewport":v}
    }]));
    op["protocol_version"] = json!("1.3");
    let saved = rep.submit_local(&op);
    assert_eq!(saved["status"], "saved_locally", "{saved}");
    let rev = rep.working.edges["bar"].struct_rev;
    op["idempotency_key"] = json!("viewport/2");
    op["operations"] = json!([{"op":"tree.place","entity_id":"bar","expect":{"rev":rev},"placement":{"viewport":v}}]);
    op["operations"][0]["placement"]["viewport"]["dx"] = json!(30);
    assert_eq!(rep.submit_local(&op)["status"], "saved_locally");
    assert_eq!(send_all(&mut ws, &alice(), &mut rep), vec![("viewport/1".into(),"accepted".into()),("viewport/2".into(),"accepted".into())]);
    let r = ws.read(&alice(), "bar", None).unwrap();
    assert_eq!(r["placement"]["viewport"]["dx"], 30);
    assert_eq!(r["placement"]["viewport"]["phone"], v["phone"]);
    assert_eq!(rep.confirmed.edges["bar"].placement.as_ref(), Some(&r["placement"]));
    assert_eq!(root_of(&rep.confirmed), ws.checkpoint_ro());
}

#[path = "common/footprint.rs"]
mod footprints;

#[test]
fn offline_footprints_preserve_the_body_its_author_and_opaque_extension_keys() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let who = footprints::author();
    ok(&mut ws, &who, json!([footprints::create()]));
    let mut rep = bootstrap(&mut ws, &who, 173);
    let mut left = footprints::put("leave", 900000);
    footprints::attach_postcard(&mut ws, &mut left);
    for file in [&left["postcard"], &left["object"]["stamp"]] {
        rep.note_asset(ws.asset_info(file.as_str().unwrap()).unwrap().unwrap());
    }
    left["object"]["origin"] = json!({"app_id":"aiworkspace","workspace_id":id,"source_id":"foot"});
    left["object"]["x_fields"] = json!({"expect":{"rev":999999}});
    let saved = rep.submit_local(&local(&rep, "visit/1", json!([left])));
    assert_eq!(saved["status"], "saved_locally", "{saved}");
    let r = ok(&mut ws, &who, json!([footprints::put("arrive", 0)]));
    catch_up(&ws, &who, &mut rep);
    let request = rep.next_to_send().unwrap().unwrap();
    assert_eq!(request["operations"][0], left);
    let accepted = ws.commit(&request, &who, &CommitOpts::default());
    assert_eq!(accepted["status"], "accepted", "{accepted}");
    rep.mark("visit/1", "unknown", None).unwrap();
    catch_up(&ws, &who, &mut rep);
    assert!(rep.pending.is_empty());
    let rid = accepted["footprints"][0]["record_id"].as_str().unwrap();
    let row = &rep.confirmed.records[&("foot".into(), rid.into())];
    assert_eq!(row.meta["footprint_id"], left["object"]);
    assert_eq!(row.meta["stamp"]["postcard"], left["postcard"]);
    assert_eq!(row.values["added_by"], "alice");
    assert_eq!(root_of(&rep.confirmed), ws.checkpoint_ro());
    let epoch = ws.epoch.clone();
    let removed = ws.undo(&who, &json!({"epoch":epoch,"commit_id":r["commit_id"],"idempotency_key":"undo/arrive"}));
    assert_eq!(removed["status"], "accepted", "{removed}");
    catch_up(&ws, &who, &mut rep);
    assert_eq!(root_of(&rep.confirmed), ws.checkpoint_ro());
}

/// What a replica keeps by taking rows back and laying them over again is what one opened afresh on the same confirmed
/// layer and submissions computes, whatever arrives, is confirmed, refused or discarded in between.
#[test]
fn the_working_view_is_the_one_a_fresh_replica_computes() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    ws.grant(&alice(), "bob", None, &["read".into(), "update".into(), "delete".into(), "structure".into(), "append".into()]).unwrap();
    let mut rep = bootstrap(&mut ws, &alice(), 4242);
    let mut seed = 0x9e37_79b9_u64;
    let mut below = |n: u64| {
        seed ^= seed >> 12;
        seed ^= seed << 25;
        seed ^= seed >> 27;
        seed.wrapping_mul(0x2545F4914F6CDD1D) % n
    };
    let digest = |m: &MemStore| aiworkspace_core::replica::state_digest(m).unwrap();
    let mut done = std::collections::BTreeMap::new();
    // an edit of what is there now, as either side sees it: `m` is its view
    let mut edit = |m: &MemStore, n: usize, below: &mut dyn FnMut(u64) -> u64| {
        let group = format!("g{}", below(6));
        let live = m.entities.get(&group).filter(|e| e.alive()).map(|e| (e.life_rev, m.edges[&group].struct_rev));
        let record = ["task-41", "task-42", "task-43", "task-44"][below(4) as usize];
        let field = ["owner", "title"][below(2) as usize];
        match (below(5), live) {
            (0, None) if !m.entities.contains_key(&group) => json!([{ "op": "entity.create", "entity_id": group, "type_id": "buckyos.container", "parent_id": "surface-main", "order_key": format!("n{n}x"), "payload": { "kind": "group" } }]),
            (1, Some((life, _))) => json!([{ "op": "entity.delete", "entity_id": group, "expect": { "rev": life } }]),
            (2, Some((_, rev))) => json!([{ "op": "tree.place", "entity_id": group, "order_key": format!("p{n}x"), "expect": { "rev": rev } }]),
            (3, _) => json!([{ "op": "richtext.insert_blocks", "entity_id": "notes", "position": { "after": "n-title" },
                               "blocks": [{ "type": "paragraph", "attrs": { "block_id": format!("p-{n}") }, "content": [{ "type": "text", "text": format!("第 {n} 段") }] }] }]),
            _ => {
                let r = &m.records[&("tasks".to_string(), record.to_string())];
                set_cell(record, field, json!(format!("{n}")), r.value_rev(field))
            }
        }
    };
    for n in 0..220 {
        let what = match below(8) {
            0..=2 => {
                let ops = edit(&rep.working, n, &mut below);
                rep.submit_local(&local(&rep, &format!("a/{n}"), ops))["status"].as_str().unwrap().to_string()
            }
            3 | 4 => {
                let ops = edit(&rep.confirmed, n, &mut below);
                let r = commit(&mut ws, &bob(), ops);
                catch_up(&ws, &alice(), &mut rep);
                format!("remote {}", r["status"].as_str().unwrap())
            }
            5 | 6 => match rep.next_to_send() {
                Ok(Some(req)) => {
                    let key = req["idempotency_key"].as_str().unwrap().to_string();
                    rep.mark(&key, "sending", None).unwrap();
                    let r = ws.commit(&req, &alice(), &CommitOpts::default());
                    let status = r["status"].as_str().unwrap().to_string();
                    if status == "accepted" {
                        catch_up(&ws, &alice(), &mut rep);
                    } else {
                        rep.mark(&key, &status, Some(r)).unwrap();
                    }
                    format!("sent {status}")
                }
                _ => continue,
            },
            _ if !rep.pending.is_empty() => {
                let key = rep.pending[below(rep.pending.len() as u64) as usize].key.clone();
                rep.discard(&key).unwrap();
                "discarded".to_string()
            }
            _ => continue,
        };
        *done.entry(what.clone()).or_insert(0) += 1;
        let mut fresh = Replica::new("alice", &id, &rep.epoch, rep.confirmed.clone(), rep.confirmed_seq, 4242);
        fresh.accepted = rep.accepted.clone();
        fresh.restore_pending(rep.pending_json().as_array().unwrap());
        assert_eq!(digest(&rep.working), digest(&fresh.working), "step {n}: {what}");
        assert_eq!(rep.pending_json(), fresh.pending_json(), "step {n}: {what}");
        assert_eq!(rep.overlay_rows(), fresh.overlay_rows());
        assert_eq!(rep.working.refs, fresh.working.refs);
        assert_eq!(rep.working.edges, fresh.working.edges);
    }
    assert!(["saved_locally", "remote accepted", "sent accepted", "discarded"].iter().all(|k| done.get(*k).is_some_and(|n| *n > 8)), "{done:?}");
    let conflicts = rep.pending.iter().filter(|p| p.state == "conflict").count();
    eprintln!("{done:?}, {conflicts} conflicts");
}
