//! The directory control (目录控件 TODO §3.1, §3.5): who added a member, recorded by the service; `append` moves its
//! own members only, `update` and the owner any; `mount` is the owner's, on an empty directory without a Source.

use aiworkspace_core::access::{Access, Cap, CapSet};
use aiworkspace_core::canonical::{chunk_id, file_object};
use aiworkspace_core::materialize::{materialize_template, ObjectSink};
use aiworkspace_core::model::*;
use aiworkspace_core::testkit::MemWorkspace;
use serde_json::{json, Value};

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

fn sub(v: &Value) -> &str {
    v["errors"][0]["sub_code"].as_str().or_else(|| v["sub_code"].as_str()).unwrap_or("")
}

fn friend(name: &str) -> Access {
    Access::granted(name, CapSet(Cap::Read as u16 | Cap::Append as u16 | Cap::Comment as u16 | Cap::Export as u16), [])
}

fn editor(name: &str) -> Access {
    Access::granted(name, CapSet(Cap::Read as u16 | Cap::Append as u16 | Cap::Update as u16), [])
}

fn run(ws: &mut MemWorkspace, who: &Access, internal: bool, build: impl FnOnce(&MemWorkspace) -> Value) -> Result<u64, Value> {
    let ops = build(ws);
    let env = ws.env(&who.principal, "human", None, internal);
    ws.commit_with(who, &env, &MemWorkspace::request(ops)).map_err(|f| f.to_json())
}

fn photo(ws: &mut MemWorkspace, bytes: &[u8]) -> String {
    let (id, _) = file_object(bytes.len() as u64, &chunk_id(bytes)).unwrap();
    ws.store.assets.insert(id.clone(), AssetInfo { object_id: id.clone(), media_type: "image/jpeg".into(), size: bytes.len() as u64 });
    id
}

fn photos() -> (MemWorkspace, String, String, String) {
    let mut ws = MemWorkspace::new();
    let (a, b, c) = (photo(&mut ws, b"maya-1"), photo(&mut ws, b"tom-1"), photo(&mut ws, b"alice-1"));
    ws.ok(json!([{ "op": "entity.create", "entity_id": "d", "type_id": TYPE_DIR, "parent_id": DATA_ID, "order_key": "a", "name": "photos", "payload": { "members": {} } }]));
    (ws, a, b, c)
}

fn rev(ws: &MemWorkspace, name: &str) -> u64 {
    ws.store.entities["d"].key_rev(&format!("m:{name}"))
}

fn member(ws: &MemWorkspace, name: &str) -> Value {
    ws.store.entities["d"].payload["members"][name].clone()
}

fn set(ws: &MemWorkspace, name: &str, m: Value) -> Value {
    json!({ "op": "dir.set_member", "entity_id": "d", "name": name, "member": m, "expect": { "rev": rev(ws, name) } })
}

fn remove(ws: &MemWorkspace, name: &str) -> Value {
    json!({ "op": "dir.remove_member", "entity_id": "d", "name": name, "expect": { "rev": rev(ws, name) } })
}

#[test]
fn the_service_records_who_added_a_member_and_ignores_a_claimed_one() {
    let (mut ws, a, _, c) = photos();
    let maya = friend("did:bns:maya");
    let op = set(&ws, "kyoto/1.jpg", json!({ "kind": "file", "object_id": a, "added_by": "alice" }));
    let folder = set(&ws, "kyoto", json!({ "kind": "folder", "added_by": "alice" }));
    let seq = run(&mut ws, &maya, false, |w: &MemWorkspace| json!([folder, op])).unwrap();
    assert_eq!(member(&ws, "kyoto/1.jpg")["added_by"], "did:bns:maya");
    assert_eq!(member(&ws, "kyoto"), json!({ "kind": "folder", "added_by": "did:bns:maya" }));
    // history carries the recorded value, so a replica replays it as it was
    let recorded = &ws.history[(seq - 1) as usize][1].op;
    assert_eq!(recorded["member"]["added_by"], "did:bns:maya", "{recorded}");
    // a directory created with members is its creator's
    ws.ok(json!([{ "op": "entity.create", "entity_id": "d2", "type_id": TYPE_DIR, "parent_id": DATA_ID, "order_key": "b",
        "payload": { "members": { "x.jpg": { "kind": "file", "object_id": c, "added_by": "did:bns:maya" } } } }]));
    assert_eq!(ws.store.entities["d2"].payload["members"]["x.jpg"]["added_by"], "alice");
    // a bad recorded value is refused even on an internal path
    let f = run(&mut ws, &Access::full("alice"), true, |w: &MemWorkspace| json!([set(w, "y.jpg", json!({ "kind": "file", "object_id": c, "added_by": "" }))])).unwrap_err();
    assert_eq!(code(&f), "INVALID_SCHEMA", "{f}");
}

#[test]
fn append_moves_its_own_members_and_update_or_the_owner_any() {
    let (mut ws, a, b, c) = photos();
    let (maya, tom, ed, alice) = (friend("did:bns:maya"), friend("tom"), editor("ed"), Access::full("alice"));
    run(&mut ws, &maya, false, |w: &MemWorkspace| json!([set(w, "m.jpg", json!({ "kind": "file", "object_id": a }))])).unwrap();
    run(&mut ws, &tom, false, |w: &MemWorkspace| json!([set(w, "t.jpg", json!({ "kind": "file", "object_id": b }))])).unwrap();
    // tom cannot remove, overwrite or rename maya's
    let f = run(&mut ws, &tom, false, |w: &MemWorkspace| json!([remove(w, "m.jpg")])).unwrap_err();
    assert_eq!(code(&f), "PERMISSION_DENIED", "{f}");
    let f = run(&mut ws, &tom, false, |w: &MemWorkspace| json!([set(w, "m.jpg", json!({ "kind": "file", "object_id": b }))])).unwrap_err();
    assert_eq!(code(&f), "PERMISSION_DENIED", "{f}");
    // nor link a child directory or replace the whole map
    ws.ok(json!([{ "op": "entity.create", "entity_id": "sub", "type_id": TYPE_DIR, "parent_id": DATA_ID, "order_key": "c", "payload": { "members": {} } }]));
    let f = run(&mut ws, &tom, false, |w: &MemWorkspace| json!([set(w, "sub", json!({ "kind": "dir", "entity_id": "sub" }))])).unwrap_err();
    assert_eq!(code(&f), "PERMISSION_DENIED", "{f}");
    let crev = ws.store.entities["d"].content_rev;
    let f = run(&mut ws, &tom, false, |w: &MemWorkspace| json!([{ "op": "dir.replace", "entity_id": "d", "members": {}, "expect": { "rev": crev } }])).unwrap_err();
    assert_eq!(code(&f), "PERMISSION_DENIED", "{f}");
    // maya renames her own (a remove and a set in one Commit): still hers
    run(&mut ws, &maya, false, |w: &MemWorkspace| json!([remove(w, "m.jpg"), set(w, "maya.jpg", json!({ "kind": "file", "object_id": a }))])).unwrap();
    assert_eq!(member(&ws, "maya.jpg")["added_by"], "did:bns:maya");
    // and overwrites her own
    run(&mut ws, &maya, false, |w: &MemWorkspace| json!([set(w, "maya.jpg", json!({ "kind": "file", "object_id": c }))])).unwrap();
    assert_eq!(member(&ws, "maya.jpg")["added_by"], "did:bns:maya");
    // an editor renames maya's: it stays maya's; the owner removes tom's
    run(&mut ws, &ed, false, |w: &MemWorkspace| json!([remove(w, "maya.jpg"), set(w, "kyoto.jpg", json!({ "kind": "file", "object_id": c }))])).unwrap();
    assert_eq!(member(&ws, "kyoto.jpg")["added_by"], "did:bns:maya");
    run(&mut ws, &alice, false, |w: &MemWorkspace| json!([remove(w, "t.jpg")])).unwrap();
    assert!(member(&ws, "t.jpg").is_null());
    // a member nobody is recorded for (older content) is the owner's: append cannot remove it
    run(&mut ws, &alice, true, |w: &MemWorkspace| json!([set(w, "old.jpg", json!({ "kind": "file", "object_id": b }))])).unwrap();
    assert!(member(&ws, "old.jpg").get("added_by").is_none());
    let f = run(&mut ws, &maya, false, |w: &MemWorkspace| json!([remove(w, "old.jpg")])).unwrap_err();
    assert_eq!(code(&f), "PERMISSION_DENIED", "{f}");
    // a replace by an editor keeps who added the files it keeps; a new one is the editor's
    let crev = ws.store.entities["d"].content_rev;
    run(&mut ws, &ed, false, |w: &MemWorkspace| json!([{ "op": "dir.replace", "entity_id": "d", "expect": { "rev": crev },
        "members": { "k.jpg": { "kind": "file", "object_id": c }, "n.jpg": { "kind": "file", "object_id": a, "added_by": "did:bns:maya" } } }])).unwrap();
    assert_eq!((member(&ws, "k.jpg")["added_by"].clone(), member(&ws, "n.jpg")["added_by"].clone()), (json!("did:bns:maya"), json!("ed")));
}

#[test]
fn undo_keeps_who_added_a_member() {
    let (mut ws, a, _, _) = photos();
    let maya = friend("did:bns:maya");
    run(&mut ws, &maya, false, |w: &MemWorkspace| json!([set(w, "m.jpg", json!({ "kind": "file", "object_id": a }))])).unwrap();
    let seq = run(&mut ws, &maya, false, |w: &MemWorkspace| json!([remove(w, "m.jpg")])).unwrap();
    ws.undo(seq).map_err(|f| f.to_json()).unwrap();
    assert_eq!(member(&ws, "m.jpg")["added_by"], "did:bns:maya");
}

#[test]
fn a_template_carries_no_uploader() {
    struct Sink(Vec<String>);
    impl ObjectSink for Sink {
        fn put_object(&mut self, t: &str, text: &str) -> aiworkspace_core::WsResult<String> {
            self.0.push(text.to_string());
            Ok(aiworkspace_core::canonical::named_object(t, &serde_json::from_str(text).unwrap())?.0)
        }
        fn put_file(&mut self, bytes: &[u8]) -> aiworkspace_core::WsResult<String> {
            Ok(file_object(bytes.len() as u64, &chunk_id(bytes))?.0)
        }
    }
    let (mut ws, a, _, _) = photos();
    run(&mut ws, &friend("did:bns:maya"), false, |w: &MemWorkspace| json!([set(w, "m.jpg", json!({ "kind": "file", "object_id": a }))])).unwrap();
    run(&mut ws, &friend("did:bns:maya"), false, |w| json!([{"op":"dir.link","entity_id":"d","name":"m.jpg","link":{"shift_s":60},"expect":{"rev":rev(w,"m.jpg")}}])).unwrap();
    let mut sink = Sink(vec![]);
    materialize_template(&ws.store, &mut sink, &|_| Ok(true)).unwrap();
    let dir = sink.0.iter().find(|t| t.contains("m.jpg") && t.contains("\"members\"")).expect("the directory's content");
    assert!(!dir.contains("added_by") && !dir.contains("added_at") && !dir.contains("links") && !dir.contains("did:bns:maya"), "{dir}");
}

#[test]
fn only_the_owner_mounts_an_empty_directory_without_a_source() {
    let (mut ws, a, _, _) = photos();
    let mount = |ws: &MemWorkspace, id: &str, path: &str| {
        let rev = ws.store.entities[id].key_rev("mount");
        json!([{ "op": "entity.set_keys", "entity_id": id, "keys": [{ "key": "mount", "value": path, "expect": { "rev": rev } }] }])
    };
    let alice = Access::full("alice");
    // not the owner
    let f = run(&mut ws, &editor("ed"), false, |w: &MemWorkspace| mount(w, "d", "cyfs:///home/alice/Trips/Kyoto")).unwrap_err();
    assert_eq!(code(&f), "PERMISSION_DENIED", "{f}");
    // not a folder of a home
    for bad in ["/home/alice/x", "cyfs:///srv/x", "cyfs:///home/alice", "cyfs:///home/alice/../bob/x", "cyfs://zone/home/alice/x"] {
        let f = run(&mut ws, &alice, false, |w: &MemWorkspace| mount(w, "d", bad)).unwrap_err();
        assert_eq!(code(&f), "INVALID_SCHEMA", "{bad}: {f}");
    }
    run(&mut ws, &alice, false, |w: &MemWorkspace| mount(w, "d", "cyfs:///home/alice/Trips/Kyoto")).unwrap();
    assert_eq!(ws.store.entities["d"].payload["mount"], "cyfs:///home/alice/Trips/Kyoto");
    // its files change through the workspace's routes, never as members
    let f = run(&mut ws, &alice, false, |w: &MemWorkspace| json!([set(w, "m.jpg", json!({ "kind": "file", "object_id": a }))])).unwrap_err();
    assert_eq!(sub(&f), "DIR_MOUNTED", "{f}");
    // a client's mount_uploads is ignored; the service's is kept; clearing the mount clears it
    let set_uploads = |ws: &MemWorkspace, v: Value| {
        let rev = ws.store.entities["d"].key_rev("mount_uploads");
        json!([{ "op": "entity.set_keys", "entity_id": "d", "keys": [{ "key": "mount_uploads", "value": v, "expect": { "rev": rev } }] }])
    };
    run(&mut ws, &alice, false, |w: &MemWorkspace| set_uploads(w, json!({ "x.jpg": "did:bns:maya" }))).unwrap();
    assert!(ws.store.entities["d"].payload.get("mount_uploads").is_none());
    run(&mut ws, &alice, true, |w: &MemWorkspace| set_uploads(w, json!({ "x.jpg": "did:bns:maya" }))).unwrap();
    assert_eq!(ws.store.entities["d"].payload["mount_uploads"], json!({ "x.jpg": "did:bns:maya" }));
    // a copy is not mounted
    ws.ok(json!([{ "op": "entity.clone", "entity_id": "d", "new_entity_id": "d-copy", "parent_id": DATA_ID, "order_key": "z" }]));
    let copy = &ws.store.entities["d-copy"].payload;
    assert!(copy.get("mount").is_none() && copy.get("mount_uploads").is_none(), "{copy:?}");
    let rev = ws.store.entities["d"].key_rev("mount");
    run(&mut ws, &alice, false, |w: &MemWorkspace| json!([{ "op": "entity.unset_keys", "entity_id": "d", "keys": [{ "key": "mount", "expect": { "rev": rev } }] }])).unwrap();
    let d = &ws.store.entities["d"].payload;
    assert!(d.get("mount").is_none() && d.get("mount_uploads").is_none(), "{d:?}");
    // a directory with members, or with a Source, is not mounted
    run(&mut ws, &alice, false, |w: &MemWorkspace| json!([set(w, "m.jpg", json!({ "kind": "file", "object_id": a }))])).unwrap();
    let f = run(&mut ws, &alice, false, |w: &MemWorkspace| mount(w, "d", "cyfs:///home/alice/Trips/Kyoto")).unwrap_err();
    assert_eq!(sub(&f), "DIR_NOT_EMPTY", "{f}");
    ws.ok(json!([{ "op": "entity.create", "entity_id": "src", "type_id": TYPE_DIR, "parent_id": DATA_ID, "order_key": "y",
        "payload": { "members": {}, "source": { "kind": "zone", "path": "/home/alice/list.json" } } }]));
    let f = run(&mut ws, &alice, false, |w: &MemWorkspace| mount(w, "src", "cyfs:///home/alice/Trips/Kyoto")).unwrap_err();
    assert!(matches!(code(&f), "INVALID_SCHEMA" | "INVALID_OPERATION"), "{f}");
}

#[test]
fn corrections_are_validated_and_move_with_the_photo() {
    let (mut ws, a, b, _) = photos();
    let maya = friend("maya");
    run(&mut ws, &maya, false, |w| json!([set(w, "m.jpg", json!({"kind":"file","object_id":a,"added_at":"2000-01-01T00:00:00Z"}))])).unwrap();
    let at = member(&ws,"m.jpg")["added_at"].clone();
    assert!(at.is_string() && at != "2000-01-01T00:00:00Z");
    let link = |w: &MemWorkspace, value: Value| json!([{"op":"dir.link","entity_id":"d","name":"m.jpg","link":value,"expect":{"rev":rev(w,"m.jpg")}}]);
    for bad in [json!({"geo":{"lat":91,"lon":0}}),json!({"date":"2026-02-30"}),json!({"shift_s":0.5}),json!({"place":"a"}),json!({"rating":5})] {
        assert!(run(&mut ws,&maya,false,|w| link(w,bad)).is_err());
    }
    let correction = json!({"shift_s":900,"geo":{"lat":30,"lon":70},"date":"2026-12-25"});
    run(&mut ws, &maya, false, |w| link(w,correction.clone())).unwrap();
    run(&mut ws, &editor("editor"), false, |w| json!([remove(w,"m.jpg"),set(w,"other/m.jpg",json!({"kind":"file","object_id":a}))])).unwrap();
    assert_eq!(member(&ws,"other/m.jpg")["added_at"],at);
    assert_eq!(ws.store.entities["d"].payload["links"],json!({"other/m.jpg":correction}));
    let seq = run(&mut ws, &maya, false, |w| json!([set(w,"other/m.jpg",json!({"kind":"file","object_id":b}))])).unwrap();
    assert_eq!(ws.store.entities["d"].payload["links"],json!({}));
    let inverse = ws.history[(seq-1) as usize][0].inverse.clone().unwrap();
    run(&mut ws,&maya,true,|_| json!(inverse)).unwrap();
    assert_eq!(ws.store.entities["d"].payload["links"],json!({"other/m.jpg":correction}));
}
