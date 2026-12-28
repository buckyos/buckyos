//! The directory control through the Workspace (目录控件 TODO §3.1–§3.5): a friend with `append` uploads through the
//! Workspace's own route (NDM behind it, as the service), only with chunks it sent; who added a file is recorded and
//! kept; files are read back by Range; ratings are the content's and count the current members; a directory mounted on
//! a folder of the owner's is that folder.

#[path = "common/wishkit.rs"]
mod wishkit;
use base64::Engine;
use ndn_lib::NamedObject;
use serde_json::{json, Value};
use wishkit::*;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn tokens() -> Value {
    json!({ "tok-alice": { "principal": "alice" }, "tok-bob": { "principal": "bob" }, "tok-carol": { "principal": "carol" } })
}

/// A FileObject of `data` as a browser import builds it: (chunk id, object id, canonical text).
fn file_object(name: &str, data: &[u8], meta: Value) -> (String, String, String) {
    let chunk = ndn_lib::ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(data).unwrap().to_string();
    let mut f = ndn_lib::FileObject::new(name.to_string(), data.len() as u64, chunk.clone());
    for (k, v) in meta.as_object().into_iter().flatten() {
        f.meta.insert(k.clone(), v.clone());
    }
    let (id, text) = f.gen_obj_id();
    (chunk, id.to_string(), text)
}

fn origin(srv: &Srv) -> String {
    srv.base.trim_end_matches("/kapi/aiworkspace").to_string()
}

async fn ok_as(srv: &Srv, token: &str, method: &str, params: Value) -> Value {
    let v = srv.call_as(token, method, params).await;
    assert!(v.get("error").is_none(), "{method}: {v}");
    v["result"].clone()
}

async fn commit_as(srv: &Srv, token: &str, ops: Value) -> Value {
    let info = ok_as(srv, token, "ws.get_info", json!({})).await;
    let key = format!("k-{}", aiworkspace_store::workspace::random_id(""));
    ok_as(srv, token, "doc.commit", json!({ "protocol_version": "1.0", "epoch": info["epoch"], "idempotency_key": key, "session_id": "s1", "operations": ops })).await
}

/// The tus create of one chunk under `endpoint`: (status, Location).
async fn tus_create(srv: &Srv, endpoint: &str, chunk: &str, len: usize) -> (u16, String) {
    let meta = format!("logical_path {},chunk_hash {},chunk_index {}", B64.encode(chunk), B64.encode(chunk), B64.encode("0"));
    let r = srv.http.post(format!("{endpoint}/ndm/v1/uploads")).header("tus-resumable", "1.0.0").header("upload-length", len.to_string()).header("upload-metadata", meta).send().await.unwrap();
    let location = r.headers().get("location").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
    (r.status().as_u16(), location)
}

/// Everything a browser does for one file: begin, the chunk by tus, finalize, finish. → `asset.finish_upload`'s answer.
async fn upload(srv: &Srv, token: &str, entity: &str, name: &str, data: &[u8], meta: Value) -> Value {
    let (ticket, fid) = send(srv, token, entity, name, data, meta).await;
    let staged = ok_as(srv, token, "asset.finish_upload", json!({ "ticket": ticket })).await;
    assert_eq!(staged["object_id"], fid, "{staged}");
    staged
}

/// One file sent, not finished yet: its ticket and object id.
async fn send(srv: &Srv, token: &str, entity: &str, name: &str, data: &[u8], meta: Value) -> (Value, String) {
    let begun = ok_as(srv, token, "asset.begin_upload", json!({ "entity_id": entity, "name": name, "size": data.len(), "media_type": "image/jpeg" })).await;
    assert_eq!(begun["ok"], true, "{begun}");
    assert_eq!(begun["mode"], "ndm");
    let endpoint = format!("{}{}", origin(srv), begun["endpoint"].as_str().unwrap());
    let (chunk, fid, text) = file_object(name, data, meta);
    let (status, location) = tus_create(srv, &endpoint, &chunk, data.len()).await;
    assert_eq!(status, 201, "tus create");
    assert!(location.starts_with("/kapi/aiworkspace/upload/"), "{location}");
    let r = srv.http.patch(format!("{}{location}", origin(srv))).header("tus-resumable", "1.0.0").header("upload-offset", "0").header("content-type", "application/offset+octet-stream").body(data.to_vec()).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 204, "tus patch");
    assert_eq!(r.headers()["ndm-chunk-status"], "completed");
    let r = srv.http.post(format!("{endpoint}/ndm/v1/import/finalize")).json(&json!({ "objects": [{ "obj_id": fid, "obj_data": text }], "roots": [fid] })).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200, "finalize: {}", r.text().await.unwrap());
    (begun["ticket"].clone(), fid)
}

/// alice's Workspace with the directory `photos`; bob a companion with `read / append / comment / export` on it.
async fn trip(srv: &mut Srv, extra: Value) {
    srv.ws = srv.rpc("ws.create", json!({ "title": "Trip" })).await["workspace_id"].as_str().unwrap().to_string();
    let mut payload = json!({ "members": {} });
    for (k, v) in extra.as_object().into_iter().flatten() {
        payload[k] = v.clone();
    }
    srv.commit(json!([{ "op": "entity.create", "entity_id": "photos", "type_id": "buckyos.dir", "parent_id": "data", "order_key": "a", "payload": payload }])).await;
    srv.rpc("acl.set_group", json!({ "group_id": "companions", "title": "Companions" })).await;
    assert_eq!(srv.rpc("acl.members", json!({ "group_id": "companions", "add": ["bob"] })).await["ok"], true);
    let r = srv.rpc("acl.set", json!({ "changes": [{ "subject": "@companions", "allow": ["read"] }, { "subject": "@companions", "resource": "photos", "allow": ["read", "append", "comment", "export"] }] })).await;
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn a_companion_uploads_through_the_workspace_and_is_recorded() {
    run_test(|| async move {
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens()).await;
        trip(&mut srv, json!({})).await;
        let photo: Vec<u8> = (0..200_000u32).map(|i| (i % 253) as u8).collect();
        let geo = json!({ "geo": { "lat": 35.0116, "lon": 135.7681 }, "captured_at": "2026-11-02T10:15:00+09:00" });
        let staged = upload(&srv, "tok-bob", "photos", "kinkaku.jpg", &photo, geo).await;
        let object_id = staged["object_id"].as_str().unwrap().to_string();

        // who added it is the service's to say, and what the file tells comes with the listing
        let listed = ok_as(&srv, "tok-bob", "dir.list", json!({ "entity_id": "photos" })).await;
        let m = &listed["members"]["kinkaku.jpg"];
        assert_eq!(m["added_by"], "bob", "{listed}");
        assert!(m["added_at"].is_string());
        assert_eq!(m["captured_date"],"2026-11-02");
        let again = ok_as(&srv,"tok-alice","asset.begin_upload",json!({"entity_id":"photos","name":"copy.jpg","size":photo.len(),"object_id":object_id})).await;
        assert_eq!(again["already"],"kinkaku.jpg");
        assert_eq!(m["geo"]["lat"], 35.0116, "{listed}");
        assert_eq!(m["captured_at"], "2026-11-02T10:15:00+09:00");
        assert_eq!(listed["can"], json!({ "update": false, "append": true }));

        // bob reads it back by Range through the asset route
        let url = format!("{}/asset/{}/{object_id}", srv.base, srv.ws);
        let part = srv.http.get(&url).bearer_auth("tok-bob").header("range", "bytes=1000-1999").send().await.unwrap();
        assert_eq!(part.status().as_u16(), 206);
        assert_eq!(part.bytes().await.unwrap().to_vec(), photo[1000..2000].to_vec());

        // replacing or removing what bob added is alice's (the owner) — and bob's own; not carol's, who only reads
        let begun = srv.call_as("tok-bob", "asset.begin_upload", json!({ "entity_id": "photos", "name": "kinkaku.jpg", "size": 10 })).await;
        assert_eq!(begun["result"]["ok"], true, "the uploader replaces its own: {begun}");
        assert!(srv.call_as("tok-carol", "asset.begin_upload", json!({ "entity_id": "photos", "name": "x.jpg", "size": 10 })).await["result"]["ok"] == false);
        let _theirs = upload(&srv, "tok-alice", "photos", "ginkaku.jpg", b"silver pavilion", json!({})).await;
        let r = srv.call_as("tok-bob", "asset.begin_upload", json!({ "entity_id": "photos", "name": "ginkaku.jpg", "size": 10, "replace":true })).await;
        assert_eq!(r["result"]["error"]["code"], "PERMISSION_DENIED", "{r}");
    })
}

/// 内核性能 H3: files that arrive while the directory is being written go together in the next Commit; each request has
/// its own answer, and a file that cannot be added keeps none of the others out.
#[test]
fn files_that_arrive_together_share_commits_and_not_their_failures() {
    run_test(|| async move {
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens()).await;
        trip(&mut srv, json!({})).await;
        let head = |v: Value| v["head_seq"].as_u64().unwrap();
        let mut sent = Vec::new();
        for i in 0..24 {
            sent.push(send(&srv, "tok-bob", "photos", &format!("IMG_{i:02}.jpg"), format!("photo {i}").as_bytes(), json!({})).await);
        }
        let before = head(ok_as(&srv, "tok-alice", "ws.get_info", json!({})).await);
        let answers = futures_util::future::join_all(sent.iter().map(|(ticket, _)| ok_as(&srv, "tok-bob", "asset.finish_upload", json!({ "ticket": ticket })))).await;
        for (i, (a, (_, fid))) in answers.iter().zip(&sent).enumerate() {
            assert_eq!((a["ok"].as_bool(), a["name"].as_str(), a["object_id"].as_str()), (Some(true), Some(format!("IMG_{i:02}.jpg").as_str()), Some(fid.as_str())), "{a}");
        }
        let after = head(ok_as(&srv, "tok-alice", "ws.get_info", json!({})).await);
        assert!(after - before < 24, "{} Commits for 24 files", after - before);
        let listed = ok_as(&srv, "tok-bob", "dir.list", json!({ "entity_id": "photos" })).await;
        assert_eq!(listed["members"].as_object().unwrap().len(), 24);
        assert!(listed["members"].as_object().unwrap().values().all(|m| m["added_by"] == "bob"), "{listed}");

        // together: a link to a record that is not there, the same picture twice, one name twice, somebody else's file
        let bad = send(&srv, "tok-bob", "photos", "bad.jpg", b"bad link", json!({})).await.0;
        let mut finish = Vec::new();
        for (token, name, data) in [("tok-bob", "twin-a.jpg", "twin"), ("tok-bob", "twin-b.jpg", "twin"), ("tok-bob", "same.jpg", "one"), ("tok-bob", "same.jpg", "two"), ("tok-alice", "hers.jpg", "hers")] {
            finish.push((token, json!({ "ticket": send(&srv, token, "photos", name, data.as_bytes(), json!({ "of": name })).await.0 })));
        }
        finish.insert(2, ("tok-bob", json!({ "ticket": bad, "link": { "place": { "entity_id": "nowhere", "selector": { "kind": "table_record", "record_id": "r1" } } } })));
        let answers = futures_util::future::join_all(finish.iter().map(|(token, params)| srv.call_as(token, "asset.finish_upload", params.clone()))).await;
        let answers: Vec<&Value> = answers.iter().map(|a| &a["result"]).collect();
        assert_eq!(answers.iter().map(|a| a["ok"] == true).collect::<Vec<_>>(), [true, true, false, true, true, true], "{answers:?}");
        assert_eq!(answers[..2].iter().filter(|a| a.get("already").is_some()).count(), 1, "{answers:?}");
        let mut names = vec![answers[3]["name"].as_str().unwrap(), answers[4]["name"].as_str().unwrap()];
        names.sort();
        assert_eq!(names, ["same (2).jpg", "same.jpg"]);
        let listed = ok_as(&srv, "tok-bob", "dir.list", json!({ "entity_id": "photos" })).await;
        let members = listed["members"].as_object().unwrap();
        assert_eq!(members.len(), 28, "{listed}");
        assert_eq!((members["hers.jpg"]["added_by"].as_str(), members["same.jpg"]["added_by"].as_str()), (Some("alice"), Some("bob")));
    })
}

#[test]
fn a_ticket_uploads_only_what_it_sent_and_only_for_its_holder() {
    run_test(|| async move {
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens()).await;
        trip(&mut srv, json!({})).await;
        // alice's private file is in the store; bob knows its content id
        let secret = b"alice's private photo".to_vec();
        upload(&srv, "tok-alice", "photos", "private.jpg", &secret, json!({})).await;

        let begun = ok_as(&srv, "tok-bob", "asset.begin_upload", json!({ "entity_id": "photos", "name": "mine.jpg", "size": secret.len() })).await;
        let endpoint = format!("{}{}", origin(&srv), begun["endpoint"].as_str().unwrap());
        // no dedupe through the service
        let r = srv.http.get(format!("{endpoint}/ndm/v1/objects/lookup?scope=app&quick_hash=x")).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 404);
        // NDM takes bytes, not a claim of a chunk it already has
        let (chunk, fid, text) = file_object("mine.jpg", &secret, json!({}));
        let (status, _) = tus_create(&srv, &endpoint, &chunk, secret.len()).await;
        assert_eq!(status, 201, "a session to fill, not a skipped one");
        // a FileObject of a chunk not sent with the ticket is refused
        let r = srv.http.post(format!("{endpoint}/ndm/v1/import/finalize")).json(&json!({ "objects": [{ "obj_id": fid, "obj_data": text }], "roots": [fid] })).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 409, "{}", r.text().await.unwrap());
        let r = srv.call_as("tok-bob", "asset.finish_upload", json!({ "ticket": begun["ticket"] })).await;
        assert_eq!(r["result"]["ok"], false, "{r}");

        // the ticket is bob's, and only as signed
        let r = srv.call_as("tok-alice", "asset.finish_upload", json!({ "ticket": begun["ticket"] })).await;
        assert_eq!(r["result"]["error"]["code"], "PERMISSION_DENIED", "{r}");
        let ticket = begun["ticket"].as_str().unwrap();
        let forged = format!("{}.{}", ticket.split('.').next().unwrap(), "0".repeat(64));
        let r = srv.http.post(format!("{}/kapi/aiworkspace/upload/{forged}/ndm/v1/uploads", origin(&srv))).header("tus-resumable", "1.0.0").header("upload-length", "5").send().await.unwrap();
        assert_eq!(r.status().as_u16(), 403);
        // and another ticket's sessions are not its
        let (_, location) = tus_create(&srv, &endpoint, &chunk, secret.len()).await;
        let other = ok_as(&srv, "tok-bob", "asset.begin_upload", json!({ "entity_id": "photos", "name": "other.jpg", "size": 5 })).await;
        let id = location.rsplit('/').next().unwrap();
        let r = srv.http.head(format!("{}{}/ndm/v1/uploads/{id}", origin(&srv), other["endpoint"].as_str().unwrap())).header("tus-resumable", "1.0.0").send().await.unwrap();
        assert_eq!(r.status().as_u16(), 404);
    })
}

#[test]
fn ratings_follow_the_content_and_count_the_current_members() {
    run_test(|| async move {
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens()).await;
        trip(&mut srv, json!({})).await;
        let staged = upload(&srv, "tok-bob", "photos", "a.jpg", b"temple at dawn", json!({})).await;
        let object_id = staged["object_id"].as_str().unwrap().to_string();
        let r = ok_as(&srv, "tok-bob", "asset.rate", json!({ "object_id": object_id, "value": 5 })).await;
        assert_eq!(r["mine"], 5, "{r}");
        let wait = ok_as(&srv, "tok-alice", "doc.wait_changes", json!({"after_seq":999,"after_rating":0,"timeout_ms":40})).await;
        assert_eq!(wait["events"], json!([{"type":"dir.rated","entity_id":"photos","names":["a.jpg"]}]), "{wait}");
        assert_eq!(wait["rating_seq"], 1);
        assert_eq!(ok_as(&srv, "tok-bob", "asset.rate", json!({ "object_id": object_id, "value": 9 })).await["ok"], false);
        // carol does not read the Workspace: she cannot rate in it
        assert_eq!(srv.call_as("tok-carol", "asset.rate", json!({ "object_id": object_id, "value": 1 })).await["result"]["ok"], false);
        // alice has not rated: she counts 3
        let listed = ok_as(&srv, "tok-alice", "dir.list", json!({ "entity_id": "photos" })).await;
        let rating = &listed["members"]["a.jpg"]["rating"];
        assert_eq!(rating["total"], 8, "{listed}");
        assert_eq!(rating["count"], 1);
        assert_eq!(rating["avg"],5.0);
        assert_eq!(rating["by"], json!({ "bob": 5 }));
        assert_eq!(rating["mine"], Value::Null);
        assert_eq!(listed["raters"], 2);
        ok_as(&srv, "tok-alice", "asset.rate", json!({ "object_id": object_id, "value": 1 })).await;
        let listed = ok_as(&srv, "tok-bob", "dir.list", json!({ "entity_id": "photos" })).await;
        assert_eq!(listed["members"]["a.jpg"]["rating"]["total"], 6, "{listed}");
        assert_eq!(listed["members"]["a.jpg"]["rating"]["mine"], 5);
        // bob leaves the group: his rating stays with the content but no longer counts here
        srv.rpc("acl.members", json!({ "group_id": "companions", "remove": ["bob"] })).await;
        let listed = ok_as(&srv, "tok-alice", "dir.list", json!({ "entity_id": "photos" })).await;
        assert_eq!(listed["members"]["a.jpg"]["rating"]["total"], 1, "{listed}");
    })
}

#[test]
fn a_mounted_directory_is_the_owners_folder() {
    run_test(|| async move {
        let dir = tempfile::tempdir().unwrap();
        let zone = dir.path().join("nfs");
        let folder = zone.join("home/alice/Trip");
        std::fs::create_dir_all(folder.join("day1")).unwrap();
        std::fs::write(folder.join("day1/from-files.jpg"), b"put there in Files").unwrap();
        std::fs::create_dir_all(zone.join("home/bob/Private")).unwrap();
        std::fs::write(zone.join("home/bob/Private/secret.jpg"), b"bob's").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(zone.join("home/bob/Private"), folder.join("away")).unwrap();
        let limits = aiworkspace_server::Limits { zone_root: Some(zone.clone()), ..Default::default() };
        let mut srv = Srv::start_with_limits(dir, model(), tokens(), limits).await;
        trip(&mut srv, json!({ "mount": "cyfs:///home/alice/Trip" })).await;

        // the folder's files are the directory's members; nobody is recorded for what came through Files
        let listed = ok_as(&srv, "tok-bob", "dir.list", json!({ "entity_id": "photos" })).await;
        assert_eq!(listed["mount"], "/home/alice/Trip", "{listed}");
        assert_eq!(listed["photo_comments"], false);
        assert_eq!(listed["members"]["day1"]["kind"], "folder", "{listed}");
        let theirs = &listed["members"]["day1/from-files.jpg"];
        assert_eq!(theirs["kind"], "file");
        assert!(theirs["node_id"].is_string() && theirs.get("added_by").is_none(), "{theirs}");
        assert!(listed["members"].get("away").is_none(), "a link is not followed: {listed}");

        // bob uploads into it: the file is written in alice's folder, and he is recorded
        let data = b"bob's photo of the garden".to_vec();
        let (chunk, _, _) = file_object("retry.jpg", &data, json!({}));
        let begin_copy = json!({ "entity_id": "photos", "name": "retry.jpg", "size": data.len(), "content": chunk });
        let other = ok_as(&srv, "tok-bob", "asset.begin_upload", begin_copy.clone()).await;
        let endpoint = format!("{}{}/nfs", origin(&srv), other["endpoint"].as_str().unwrap());
        let sent = srv.http.patch(endpoint).header("tus-resumable", "1.0.0").header("upload-offset", "0").header("content-type", "application/offset+octet-stream").body(data.clone()).send().await.unwrap();
        assert_eq!(sent.status().as_u16(), 204);
        let begun = ok_as(&srv, "tok-bob", "asset.begin_upload", json!({ "entity_id": "photos", "name": "day1/garden.jpg", "size": data.len() })).await;
        assert_eq!(begun["mode"], "nfs", "{begun}");
        let url = format!("{}{}/nfs", origin(&srv), begun["endpoint"].as_str().unwrap());
        let r = srv.http.patch(&url).header("tus-resumable", "1.0.0").header("upload-offset", "0").header("content-type", "application/offset+octet-stream").body(data.clone()).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 204);
        let done = ok_as(&srv, "tok-bob", "asset.finish_upload", json!({ "ticket": begun["ticket"] })).await;
        assert_eq!(done["name"], "day1/garden.jpg", "{done}");
        assert_eq!(std::fs::read(folder.join("day1/garden.jpg")).unwrap(), data);
        let repeated = ok_as(&srv, "tok-bob", "asset.finish_upload", json!({ "ticket": other["ticket"] })).await;
        assert_eq!(repeated["already"], "day1/garden.jpg", "{repeated}");
        let skip = ok_as(&srv, "tok-bob", "asset.begin_upload", begin_copy).await;
        assert_eq!(skip["already"], "day1/garden.jpg", "{skip}");
        assert!(!folder.join("retry.jpg").exists());
        let listed = ok_as(&srv, "tok-alice", "dir.list", json!({ "entity_id": "photos" })).await;
        assert_eq!(listed["members"]["day1/garden.jpg"]["added_by"], "bob", "{listed}");

        // read back by Range, and rated by its path
        let file = format!("{}/mount/{}/photos/day1/garden.jpg", srv.base, srv.ws);
        let part = srv.http.get(&file).bearer_auth("tok-bob").header("range", "bytes=0-4").send().await.unwrap();
        assert_eq!(part.status().as_u16(), 206);
        assert_eq!(part.bytes().await.unwrap().to_vec(), data[0..5].to_vec());
        assert_eq!(ok_as(&srv, "tok-bob", "asset.rate", json!({ "entity_id": "photos", "name": "day1/from-files.jpg", "value": 4 })).await["mine"], 4);

        let restricted = srv.rpc("acl.set", json!({ "changes": [{ "subject": "carol", "resource": "photos", "allow": ["read"] }] })).await;
        assert_eq!(restricted["ok"], true);
        let denied = srv.call_as("tok-carol", "asset.stream_url", json!({ "entity_id": "photos", "name": "day1/garden.jpg" })).await;
        assert_eq!(denied["result"]["error"]["code"], "PERMISSION_DENIED", "{denied}");
        let grant = ok_as(&srv, "tok-bob", "asset.stream_url", json!({ "entity_id": "photos", "name": "day1/garden.jpg" })).await;
        assert_eq!(grant["size"], data.len(), "{grant}");
        let url = format!("{}{}", origin(&srv), grant["url"].as_str().unwrap());
        let range = srv.http.get(&url).header("range", "bytes=3-6").send().await.unwrap();
        assert_eq!(range.status().as_u16(), 206);
        assert_eq!(range.bytes().await.unwrap().to_vec(), data[3..7]);

        // bob moves and removes what he added, not what alice put there; nothing leaves her home
        let r = srv.call_as("tok-bob", "dir.mount_remove", json!({ "entity_id": "photos", "name": "day1/from-files.jpg" })).await;
        assert_eq!(r["result"]["error"]["code"], "PERMISSION_DENIED", "{r}");
        ok_as(&srv, "tok-bob", "dir.mount_move", json!({ "entity_id": "photos", "from": "day1/garden.jpg", "to": "garden.jpg" })).await;
        let listed = ok_as(&srv, "tok-alice", "dir.list", json!({ "entity_id": "photos" })).await;
        assert!(!srv.http.get(&url).send().await.unwrap().status().is_success());
        assert_eq!(listed["members"]["garden.jpg"]["added_by"], "bob", "{listed}");
        let r = srv.http.get(format!("{}/mount/{}/photos/away/secret.jpg", srv.base, srv.ws)).bearer_auth("tok-bob").send().await.unwrap();
        assert_eq!(r.status().as_u16(), 403, "a link out of the folder");
        ok_as(&srv, "tok-bob", "dir.mount_remove", json!({ "entity_id": "photos", "name": "garden.jpg" })).await;
        assert!(!folder.join("garden.jpg").exists());
        ok_as(&srv, "tok-alice", "dir.mount_remove", json!({ "entity_id": "photos", "name": "day1/from-files.jpg" })).await;
        assert!(!folder.join("day1/from-files.jpg").exists());

        // only alice's own folders can be mounted, and the plain member operations do not touch a mounted directory
        let r = srv.commit_raw(json!([{ "op": "entity.create", "entity_id": "theirs", "type_id": "buckyos.dir", "parent_id": "data", "order_key": "b", "payload": { "members": {}, "mount": "cyfs:///home/bob/Private" } }])).await;
        assert_eq!(r["status"], "accepted", "the path's owner is checked on use: {r}");
        let r = srv.rpc_raw("dir.list", json!({ "entity_id": "theirs" })).await;
        assert_eq!(r["result"]["error"]["code"], "PERMISSION_DENIED", "{r}");
        let r = srv.commit_raw(json!([{ "op": "dir.set_member", "entity_id": "photos", "name": "x.jpg", "member": { "kind": "folder" }, "expect": { "rev": 0 } }])).await;
        assert_ne!(r["status"], "accepted", "{r}");
    })
}

#[test]
fn photos_retry_links_and_query() {
    run_test(|| async move {
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens()).await;
        trip(&mut srv,json!({})).await;
        let a = upload(&srv,"tok-bob","photos","a.jpg",b"abc",json!({"captured_at":"2026-12-24T23:30:00","camera":{"model":"X"}})).await;
        let b = upload(&srv,"tok-alice","photos","a.jpg",b"def",json!({})).await;
        assert_eq!(b["name"],"a (2).jpg");
        let retry = upload(&srv,"tok-bob","photos","a.jpg",b"abc",json!({"captured_at":"2026-12-24T23:30:00","camera":{"model":"X"}})).await;
        assert_eq!(retry["already"],"a.jpg");
        let d = ok_as(&srv,"tok-bob","dir.list",json!({"entity_id":"photos"})).await;
        assert_eq!(d["photo_comments"], true);
        let m = &d["members"];
        assert_eq!(m.as_object().unwrap().len(),2);
        assert_eq!(m["a.jpg"]["timezone_inferred"],true);
        let link = |name:&str| json!([{"op":"dir.link","entity_id":"photos","name":name,"link":{"shift_s":3600},"expect":{"rev":m[name]["rev"]}}]);
        assert_ne!(commit_as(&srv,"tok-bob",link("a (2).jpg")).await["status"],"accepted");
        assert_eq!(commit_as(&srv,"tok-bob",link("a.jpg")).await["status"],"accepted");
        let one = ok_as(&srv,"tok-bob","dir.list",json!({"entity_id":"photos","names":["a.jpg"]})).await;
        assert_eq!(one["photo_comments"], true);
        assert_eq!(one["members"].as_object().unwrap().len(),1);
        assert_eq!(one["members"]["a.jpg"]["captured_date"],"2026-12-25");
        let c = upload(&srv, "tok-bob", "photos", "late.jpg", b"late", json!({"captured_at":"2026-12-25T00:10:00+09:00","duration_ms":12500})).await;
        let by_user = ok_as(&srv,"tok-bob","dir.query",json!({"entity_ids":["photos"],"group_by":"added_by","top_per_group":1,
            "sort":"captured_local","base_date":"2026-12-24","filter":{"op":"cmp","field_id":"added_by","operator":"eq","value":{"$viewer":true}}})).await;
        assert_eq!(by_user["items"].as_array().unwrap().len(), 1, "{by_user}");
        assert_eq!(by_user["items"][0]["object_id"], c["object_id"]);
        assert_eq!(by_user["items"][0]["day"], 1);
        assert_eq!(by_user["items"][0]["duration_ms"], 12500);
        assert_eq!(by_user["truncated"], false);
        for (limit, truncated) in [(0, true), (2, true), (3, false)] {
            let page = ok_as(&srv,"tok-bob","dir.query",json!({"entity_ids":["photos"],"limit":limit})).await;
            assert_eq!(page["items"].as_array().unwrap().len(), limit);
            assert_eq!(page["truncated"], truncated);
        }
        assert_eq!(by_user["items"][0]["rating"]["avg"], Value::Null);
        let query = |threshold| json!({"entity_ids":["missing","photos"],"filter":{"op":"cmp","field_id":"rating.avg","operator":"gt","value":threshold},
            "sort":{"field_id":"rating.avg","desc":true},"group_by":"added_by","top_per_group":1});
        for (obj,value) in [(&a,4),(&b,5)] {
            ok_as(&srv,"tok-bob","asset.rate",json!({"object_id":obj["object_id"],"value":value})).await;
        }
        let r = ok_as(&srv,"tok-bob","dir.query",query(4)).await;
        assert_eq!(r["items"].as_array().unwrap().len(),1,"{r}");
        assert_eq!(r["items"][0]["object_id"],b["object_id"]);
        assert_eq!(ok_as(&srv,"tok-bob","dir.query",query(5)).await["items"],json!([]));
        srv.commit(json!([{"op":"entity.create","entity_id":"private","type_id":"buckyos.dir","parent_id":"data","order_key":"z","payload":{"members":{"private.jpg":{"kind":"file","object_id":b["object_id"]}}}}])).await;
        let acl = srv.rpc("acl.set",json!({"changes":[{"subject":"bob","resource":"private","deny":["read"]}]})).await;
        assert_eq!(acl["ok"], true, "{acl}");
        let q = ok_as(&srv,"tok-bob","dir.query",json!({"entity_ids":["private","photos"]})).await;
        assert_eq!(q["items"].as_array().unwrap().len(),3,"{q}");
        assert!(q["items"].as_array().unwrap().iter().all(|i| i["entity_id"] == "photos"));
    })
}

#[test]
fn photo_comments_follow_directory_members_and_both_grants() {
    run_test(|| async move {
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens()).await;
        trip(&mut srv, json!({})).await;
        let shot = upload(&srv, "tok-alice", "photos", "view.jpg", b"Kyoto", json!({})).await;
        let comment = |id: &str, object: &Value| json!([{
            "op":"entity.create","entity_id":id,"type_id":"buckyos.annotation","parent_id":"data","order_key":"n",
            "payload":{"kind":"note","body":"Arashiyama","target":{"entity_id":"photos"},"range":{"kind":"aiws/photo","object_id":object}}
        }]);
        let op = comment("first", &shot["object_id"]);
        assert_ne!(commit_as(&srv, "tok-bob", op.clone()).await["status"], "accepted");
        srv.rpc("acl.set", json!({"changes":[{"subject":"bob","resource":"data","allow":["comment"]}]})).await;
        let created = commit_as(&srv, "tok-bob", op).await;
        assert_eq!(created["status"], "accepted");
        let edit = |rev: Value| json!([{"op":"entity.set_keys","entity_id":"first","keys":[{"key":"body","value":"retouched","expect":{"rev":rev}}]}]);
        let info = ok_as(&srv, "tok-bob", "ws.get_info", json!({})).await;
        let changes = json!({"epoch":info["epoch"],"after_seq":created["seq"].as_u64().unwrap() - 1});
        assert!(ok_as(&srv, "tok-bob", "doc.get_changes", changes.clone()).await.to_string().contains("Arashiyama"));
        let listed = json!({"target_ids":["photos"]});
        let found = ok_as(&srv, "tok-bob", "doc.list_annotations", listed.clone()).await;
        assert_eq!(found["annotations"].as_array().unwrap().len(), 1);
        assert_eq!(found["annotations"][0]["content"]["anchor"]["range_status"], "exact");
        assert_eq!(found["annotations"][0]["content"]["payload"]["range"]["object_id"], shot["object_id"]);
        for resource in ["first", "photos"] {
            srv.rpc("acl.set", json!({"changes":[{"subject":"bob","resource":resource,"deny":["read"]}]})).await;
            assert_eq!(ok_as(&srv, "tok-bob", "doc.list_annotations", listed.clone()).await["annotations"], json!([]));
            let hidden = srv.call_as("tok-bob", "doc.read", json!({"entity_id":"first"})).await;
            assert!(!hidden.to_string().contains("Arashiyama"), "{hidden}");
            assert!(!ok_as(&srv, "tok-bob", "doc.get_changes", changes.clone()).await.to_string().contains("Arashiyama"));
            let conflict = commit_as(&srv, "tok-bob", edit(json!(0))).await;
            assert!(!conflict.to_string().contains("Arashiyama"), "{conflict}");
            assert_ne!(commit_as(&srv, "tok-bob", edit(created["seq"].clone())).await["status"], "accepted");
            assert_eq!(srv.rpc("doc.read", json!({"entity_id":"first"})).await["content"]["payload"]["body"], "Arashiyama");
            srv.rpc("acl.set", json!({"changes":[{"subject":"bob","resource":resource}]})).await;
        }
        assert_eq!(ok_as(&srv, "tok-bob", "doc.list_annotations", listed.clone()).await["annotations"], found["annotations"]);
        let rev = srv.rpc("dir.list", json!({"entity_id":"photos"})).await["members"]["view.jpg"]["rev"].clone();
        srv.commit(json!([{"op":"dir.remove_member","entity_id":"photos","name":"view.jpg","expect":{"rev":rev}}])).await;
        let replacement = upload(&srv, "tok-alice", "photos", "view.jpg", b"Tokyo", json!({})).await;
        assert_ne!(shot["object_id"], replacement["object_id"]);
        assert_ne!(commit_as(&srv, "tok-bob", edit(created["seq"].clone())).await["status"], "accepted");
        assert!(!ok_as(&srv, "tok-bob", "doc.get_changes", changes).await.to_string().contains("Arashiyama"));
        assert_ne!(commit_as(&srv, "tok-bob", comment("missing", &shot["object_id"])).await["status"], "accepted");
        assert_eq!(ok_as(&srv, "tok-bob", "doc.list_annotations", listed).await["annotations"], json!([]));
    })
}
