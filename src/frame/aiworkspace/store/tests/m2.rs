//! Kernel closure (内核架构改进 M2): bindings and their release, history resource retention, quota
//! admission and the maintenance channel, the restart scan, the history floor and show-clone access.

mod common;

use aiworkspace_store::workspace::{Caller, CommitOpts};
use common::*;
use serde_json::{json, Value};

fn asset_ops(object_id: &str) -> Value {
    json!([{ "op": "entity.create", "entity_id": "pic", "type_id": "buckyos.asset-ref", "parent_id": "data", "order_key": "p", "name": "pic", "payload": { "object_id": object_id } }])
}

#[test]
fn the_sweep_unbinds_what_nothing_retains_any_more() {
    let env = env();
    let id = env.svc.create_workspace(&alice(), "回收", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let h = env.svc.workspace(&id).unwrap();
    let (staged, cp, pic) = {
        let mut ws = h.lock().unwrap();
        let staged = ws.stage_asset(&alice(), b"a picture").unwrap();
        let oid = staged["object_id"].as_str().unwrap().to_string();
        ok(&mut ws, &alice(), asset_ops(&oid));
        let other = ws.stage_asset(&alice(), b"never referenced").unwrap()["object_id"].as_str().unwrap().to_string();
        let cp = ws.checkpoint(&alice()).unwrap();
        (other, cp, oid)
    };
    let (pic_key, staged_key, snapshot_key) = (format!("{id}/{pic}"), format!("{id}/{staged}"), format!("{id}/snapshot/{}", cp.snapshot_id));
    // nothing is released while it is fresh (an upload may still be about to be referenced)
    let r = env.svc.sweep().unwrap();
    assert_eq!((r["staged"].as_u64(), r["history"].as_u64()), (Some(0), Some(0)), "{r}");
    assert!(env.bound("alice", "assets", &staged_key).is_some());
    // two days later: the staged upload expired (24 h) and nothing references it — its binding goes; the picture
    // and the checkpoint stay bound
    env.advance(2 * 24 * 3_600_000);
    let r = env.svc.sweep().unwrap();
    assert_eq!(r["staged"], 1, "{r}");
    assert!(env.bound("alice", "assets", &staged_key).is_none(), "an expired, unreferenced upload is unbound");
    assert_eq!(env.bound("alice", "assets", &pic_key).as_deref(), Some(pic.as_str()));
    assert!(env.bound("alice", "objects", &snapshot_key).is_some());
    // delete the picture and the checkpoint: the snapshot goes at once, the history-only picture after its retention period
    let deleted = {
        let mut ws = h.lock().unwrap();
        let rev = ws.read(&alice(), "pic", None).unwrap()["life_rev"].as_u64().unwrap();
        let deleted = ok(&mut ws, &alice(), json!([{ "op": "entity.delete", "entity_id": "pic", "expect": { "rev": rev } }]));
        ws.delete_checkpoint(&alice(), &cp.snapshot_id).unwrap();
        deleted["commit_id"].clone()
    };
    assert!(env.bound("alice", "objects", &snapshot_key).is_none(), "a deleted checkpoint releases its retention set");
    env.advance(2 * 24 * 3_600_000);
    env.svc.sweep().unwrap();
    assert!(env.bound("alice", "assets", &pic_key).is_some(), "inside the retention period the history keeps it");
    env.advance(31 * 24 * 3_600_000);
    let r = env.svc.sweep().unwrap();
    assert_eq!(r["history"], 1, "{r}");
    assert!(env.bound("alice", "assets", &pic_key).is_none(), "after the retention period it is unbound");
    // the undo that would bring the picture back went with the history
    let mut ws = h.lock().unwrap();
    let epoch = ws.epoch.clone();
    let undone = ws.undo(&alice(), &json!({ "epoch": epoch, "commit_id": deleted, "idempotency_key": "undo-pic" }));
    assert_eq!(undone["code"], "NOT_UNDOABLE", "{undone}");
}

#[test]
fn purge_releases_at_once_and_closes_undo() {
    let env = env();
    let id = env.svc.create_workspace(&alice(), "清除", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let oid = ws.stage_asset(&alice(), b"doomed").unwrap()["object_id"].as_str().unwrap().to_string();
    ok(&mut ws, &alice(), asset_ops(&oid));
    ws.set_user_state(&alice(), &json!({ "block:pic/draft": 1 }), None).unwrap();
    let rev = ws.read(&alice(), "pic", None).unwrap()["life_rev"].as_u64().unwrap();
    let deleted = ok(&mut ws, &alice(), json!([{ "op": "entity.delete", "entity_id": "pic", "expect": { "rev": rev } }]));
    assert!(env.bound("alice", "assets", &format!("{id}/{oid}")).is_some(), "history keeps a deleted entity's asset");
    let purged = ws.purge_deleted(&alice(), None, None).unwrap();
    assert_eq!(purged["purged"], json!(["pic"]));
    assert!(env.bound("alice", "assets", &format!("{id}/{oid}")).is_none(), "purged content is released before any retention period");
    assert!(ws.get_user_state(&alice()).unwrap()["entries"].get("block:pic/draft").is_none());
    let (wid, epoch) = (ws.workspace_id.clone(), ws.epoch.clone());
    assert_eq!(code(&ws.commit(&json!({ "protocol_version": "1.0", "workspace_id": wid, "epoch": epoch, "idempotency_key": "r1",
        "operations": [{ "op": "entity.restore", "entity_id": "pic", "expect": { "rev": deleted["seq"] } }] }), &alice(), &Default::default())), "RESOURCE_RECLAIMED");
}

#[test]
fn quota_admission_and_the_maintenance_channel() {
    let mut env = env();
    env.svc.quota = Some(6_000);
    let id = env.svc.create_workspace(&alice(), "额度", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    assert_eq!(ws.quota, Some(6_000));
    let big = vec![b'x'; 4_000];
    ws.stage_asset(&alice(), &big).unwrap();
    // the next upload passes the quota; staged bytes are reclaimable, so: release and retry
    let e = ws.stage_asset(&alice(), &big).unwrap_err();
    assert_eq!((e.code.as_str(), e.data.as_ref().unwrap()["reclaimable_bytes"].as_u64()), ("QUOTA_EXCEEDED", Some(4_000)));
    assert!(e.code.retryable());
    // a Commit of that size is refused too, the maintenance methods are not
    let r = commit(&mut ws, &alice(), json!([{ "op": "entity.create", "entity_id": "big", "type_id": "buckyos.record", "parent_id": "data", "order_key": "b",
        "payload": { "schema": { "properties": [{ "key": "t", "name": "t", "type": "text" }] }, "props": { "t": "y".repeat(3_000) } } }]));
    assert_eq!(code(&r), "QUOTA_EXCEEDED", "{r}");
    let cleared = ws.clear_staged(&alice()).unwrap();
    assert_eq!(cleared["bytes"], 4_000);
    assert!(ws.stage_asset(&alice(), &big).is_ok(), "released space admits the upload");
    // with nothing to release the answer is the limit itself
    ws.clear_staged(&alice()).unwrap();
    ws.quota = Some(1);
    let e = ws.stage_asset(&alice(), b"tiny").unwrap_err();
    assert_eq!((e.code.as_str(), e.data.as_ref().unwrap()["reclaimable_bytes"].as_u64()), ("QUOTA_LIMIT", Some(0)));
    assert!(ws.purge_deleted(&alice(), None, None).is_ok(), "maintenance is accepted over quota");
}

#[test]
fn a_restart_marks_owned_runs_interrupted_before_anyone_asks() {
    let env = env();
    let id = project(&env);
    {
        let h = env.svc.workspace(&id).unwrap();
        let mut ws = h.lock().unwrap();
        let (run_id, _) = ws.wish_run_create(&alice(), "wish.xllm@1", &json!({ "wish_id": "w", "stage": "analyze" }), "k1", &json!({ "mode": "workspace_owner", "user_id": "alice" })).unwrap();
        ws.wish_run_set(&run_id, Some("running"), None, None, None, None).unwrap();
    }
    let env = env.reopen();
    let h = env.svc.workspace(&id).unwrap();
    let ws = h.lock().unwrap();
    let runs = ws.wish_runs_list(&alice(), None, 10).unwrap();
    let run = &runs[0];
    assert_eq!((run["state"].as_str(), run["detail"]["error"]["code"].as_str()), (Some("interrupted"), Some("INTERRUPTED")), "{run}");
}

#[test]
fn a_restart_writes_nothing_into_a_workspace_of_another_format() {
    let env = env();
    let id = project(&env);
    let dir = {
        let h = env.svc.workspace(&id).unwrap();
        let mut ws = h.lock().unwrap();
        let (run_id, _) = ws.wish_run_create(&alice(), "wish.xllm@1", &json!({ "wish_id": "w", "stage": "analyze" }), "k1", &json!({ "mode": "workspace_owner", "user_id": "alice" })).unwrap();
        ws.wish_run_set(&run_id, Some("running"), None, None, None, None).unwrap();
        ws.dir.clone()
    };
    env.svc.close(&id);
    rusqlite::Connection::open(dir.join("doc.sqlite")).unwrap()
        .execute("UPDATE workspace_meta SET value = '6' WHERE key = 'storage_schema_version'", []).unwrap();
    let env = env.reopen();
    let state: String = rusqlite::Connection::open(dir.join("local.sqlite")).unwrap().query_row("SELECT state FROM runs", [], |r| r.get(0)).unwrap();
    assert_eq!(state, "running");
    let e = env.svc.workspace(&id).err().unwrap();
    assert_eq!(e.code.as_str(), "UNSUPPORTED_VERSION");
    assert!(e.detail.contains(buckyos_api::completed_install::PRE_RELEASE_DATA_HINT), "{e}");
    assert_eq!(env.svc.list_workspaces(&alice()).unwrap()["workspaces"], json!([]));
}

/// 内核性能 H1: past the retention period the sweep drops what undoes and replays a Commit and raises the floor; the
/// Commit itself stays, with all that is read from it.
#[test]
fn history_past_its_retention_goes_and_the_commits_stay() {
    let env = env();
    let id = env.svc.create_workspace(&alice(), "历史", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let h = env.svc.workspace(&id).unwrap();
    let folder = |id: &str| json!([{ "op": "entity.create", "entity_id": id, "type_id": "buckyos.container", "parent_id": "data", "order_key": id, "name": id,
                                     "payload": { "kind": "folder", "title": id } }]);
    let (early, floor, epoch, first_request) = {
        let mut ws = h.lock().unwrap();
        let mut req = request(&mut ws, folder("a"));
        req["message"] = json!("the first folder");
        let early = ws.commit(&req, &alice(), &CommitOpts::default());
        assert_eq!(early["status"], "accepted", "{early}");
        ok(&mut ws, &alice(), json!([{ "op": "entity.create", "entity_id": "note", "type_id": "buckyos.annotation", "parent_id": "a", "order_key": "n",
                                      "payload": { "kind": "note", "target": { "entity_id": "a" }, "body": "old remark" } }]));
        ok(&mut ws, &alice(), folder("b"));
        (early, ws.head_seq, ws.epoch.clone(), req)
    };
    env.advance(20 * 24 * 3_600_000);
    let late = ok(&mut h.lock().unwrap(), &alice(), folder("c"));
    assert_eq!(env.svc.sweep().unwrap()["truncated"], 0);
    env.advance(11 * 24 * 3_600_000);
    let before = h.lock().unwrap().read(&alice(), "note", None).unwrap();
    assert_eq!(env.svc.sweep().unwrap()["truncated"], floor);
    assert_eq!(env.svc.sweep().unwrap()["truncated"], 0);

    let mut ws = h.lock().unwrap();
    assert_eq!(ws.info(&alice()).unwrap()["base_seq"], floor);
    let n = |sql: &str| -> u64 { rusqlite::Connection::open(ws.dir.join("doc.sqlite")).unwrap().query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!((n("SELECT COUNT(*) FROM commits"), n("SELECT MIN(seq) FROM commit_ops"), n("SELECT MIN(seq) FROM commit_deltas")), (ws.head_seq, floor + 1, floor + 1));
    // a change stream from below the floor cannot be given, one from the floor on is whole
    assert_eq!(ws.get_changes(&alice(), &epoch, floor - 1, 10, true).unwrap_err().code.as_str(), "BASE_TOO_OLD");
    let after = ws.get_changes(&alice(), &epoch, floor, 10, true).unwrap();
    assert!(after["changes"].as_array().unwrap().len() == 1 && after["changes"][0]["rows"].is_object(), "{after}");
    // what is read from the Commits: the same answer to the same request, who wrote a note and when
    assert_eq!(ws.commit(&first_request, &alice(), &CommitOpts::default())["seq"], early["seq"]);
    assert_eq!(ws.read(&alice(), "note", None).unwrap(), before);
    assert_eq!(ws.verify_refs().unwrap()["ok"], true);
    // the old Commit can no longer be undone, the late one can
    let undone = ws.undo(&alice(), &json!({ "epoch": epoch, "commit_id": early["commit_id"], "idempotency_key": "u1" }));
    assert_eq!(undone["code"], "NOT_UNDOABLE", "{undone}");
    let undone = ws.undo(&alice(), &json!({ "epoch": epoch, "commit_id": late["commit_id"], "idempotency_key": "u2" }));
    assert_eq!(undone["status"], "accepted", "{undone}");
}

#[test]
fn a_show_clone_follows_the_source_workspaces_current_grants() {
    let env = env();
    let id = project(&env);
    {
        let h = env.svc.workspace(&id).unwrap();
        let mut ws = h.lock().unwrap();
        ws.grant(&alice(), "bob", None, &["read".into()]).unwrap();
    }
    let clone = env.svc.clone_for_show(&id, "sh_1", "2099-01-01T00:00:00.000Z").unwrap();
    {
        let h = env.svc.workspace(&clone).unwrap();
        let ws = h.lock().unwrap();
        assert!(ws.read(&bob(), "tasks", None).is_ok(), "bob reads the clone through the source's grant");
        assert_eq!(ws.read(&Caller::user("carol"), "tasks", None).unwrap_err().code.as_str(), "NOT_FOUND");
    }
    {
        let h = env.svc.workspace(&id).unwrap();
        let mut ws = h.lock().unwrap();
        ws.revoke(&alice(), "bob", None).unwrap();
        assert!(ws.usage().unwrap()["clones"].as_i64().unwrap() > 0, "the clone counts on its source");
    }
    let h = env.svc.workspace(&clone).unwrap();
    let mut ws = h.lock().unwrap();
    assert_eq!(ws.read(&bob(), "tasks", None).unwrap_err().code.as_str(), "NOT_FOUND", "revoking on the source ends access to the clone");
    // the clone reads through the source's bindings; what it binds itself goes with it
    let own = ws.stage_asset(&alice(), b"written during the show").unwrap()["object_id"].as_str().unwrap().to_string();
    let source_asset = ws.read(&alice(), "diagram", None).unwrap()["content"]["payload"]["object_id"].as_str().unwrap().to_string();
    assert_eq!(ws.bucket("assets").unwrap(), "user/aiworkspace/alice/assets");
    drop(ws);
    assert!(env.bound("alice", "assets", &format!("{clone}/{own}")).is_some());
    env.svc.drop_clone(&clone).unwrap();
    assert!(env.bound("alice", "assets", &format!("{clone}/{own}")).is_none());
    assert!(env.bound("alice", "assets", &format!("{id}/{source_asset}")).is_some(), "the source's bindings stay");
    let h = env.svc.workspace(&id).unwrap();
    let ws = h.lock().unwrap();
    assert_eq!(ws.usage().unwrap()["clones"].as_i64().unwrap_or(0), 0);
}

#[test]
fn audio_and_video_have_their_own_limit_and_may_be_chunk_lists() {
    let env = env();
    let id = env.svc.create_workspace(&alice(), "媒体", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    // above one chunk, as the browser uploads a long video: a FileObject over a chunk list
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, head: &[u8], fill: u8| {
        let mut bytes = vec![fill; (32 << 20) + 4096];
        bytes[..head.len()].copy_from_slice(head);
        let path = dir.path().join(name);
        std::fs::write(&path, &bytes).unwrap();
        env.objects.store_file(&path, name).unwrap()
    };
    let video = file("clip.bin", b"\0\0\0\x18ftypisom\0\0\x02\0isommp41", 0);
    assert!(ndn_lib::ObjId::new(&env.objects.file_chunk(&video).unwrap()).unwrap().is_chunk_list());
    let (asset_limit, media_limit) = (32 << 20, 2 << 30);
    assert_eq!(code(&ws.stage_upload(&alice(), &video, asset_limit, 32 << 20).unwrap_err().to_json()), "LIMIT_EXCEEDED");
    let staged = ws.stage_upload(&alice(), &video, asset_limit, media_limit).unwrap();
    assert_eq!((staged["media_type"].as_str(), staged["size"].as_u64()), (Some("video/mp4"), Some((32 << 20) + 4096)));
    ok(&mut ws, &alice(), asset_ops(&video));
    let pic = ws.read(&alice(), "pic", None).unwrap();
    let content = &pic["content"]["payload"];
    assert_eq!((content["media_type"].as_str(), content["size"].as_u64(), pic["content"]["availability"].as_str()), (Some("video/mp4"), Some((32 << 20) + 4096), Some("available")), "{pic}");
    // anything else keeps the asset limit
    let other = file("blob.bin", b"", 0xfe);
    assert_eq!(code(&ws.stage_upload(&alice(), &other, asset_limit, media_limit).unwrap_err().to_json()), "LIMIT_EXCEEDED");
}

/// One Workspace and one trash folder that cannot be read do not keep the others from being swept.
#[test]
fn the_sweep_goes_on_past_a_broken_workspace() {
    let env = env();
    let mut ids: Vec<String> = (0..3).map(|i| env.svc.create_workspace(&alice(), &format!("w{i}"), None).unwrap()["workspace_id"].as_str().unwrap().to_string()).collect();
    let mut trash: Vec<String> = (0..3).map(|i| env.svc.create_workspace(&alice(), &format!("t{i}"), None).unwrap()["workspace_id"].as_str().unwrap().to_string()).collect();
    ids.sort();
    trash.sort();
    let mut keys = Vec::new();
    for id in ids.iter().chain(&trash) {
        let staged = env.svc.workspace(id).unwrap().lock().unwrap().stage_asset(&alice(), format!("of {id}").as_bytes()).unwrap();
        keys.push(format!("{id}/{}", staged["object_id"].as_str().unwrap()));
    }
    for id in &trash {
        env.svc.delete_workspace(&alice(), id).unwrap();
    }
    let broken = |dir: &std::path::Path| rusqlite::Connection::open(dir.join("local.sqlite")).unwrap().execute_batch("ALTER TABLE staged_assets RENAME TO lost").unwrap();
    broken(&env.svc.data_dir.join("workspaces").join(&ids[0]));
    let mut folders: Vec<_> = std::fs::read_dir(env.svc.data_dir.join("trash")).unwrap().map(|e| e.unwrap().path()).collect();
    folders.sort();
    broken(&folders[0]);
    env.advance(400 * 24 * 3_600_000);
    let r = env.svc.sweep().unwrap();
    assert_eq!((r["failed"].as_u64(), r["workspaces"].as_u64(), r["staged"].as_u64(), r["trash_dropped"].as_u64()), (Some(2), Some(2), Some(2), Some(2)), "{r}");
    assert!(folders[0].exists() && !folders[1].exists() && !folders[2].exists());
    let bound: Vec<bool> = keys.iter().map(|k| env.bound("alice", "assets", k).is_some()).collect();
    assert_eq!(bound, [true, false, false, true, false, false], "what a failed one holds stays for the next hour");
}
