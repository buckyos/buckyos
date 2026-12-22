//! A film on a page for others (`media.moments`; notepads/smart-video-editing-todo.md G1–G3): who reads the page gets the
//! film and the moments whose target they may read; nothing says there are others. Taking a right away counts at the next
//! request, for the times as for the bytes.

#[path = "common/wishkit.rs"]
mod wishkit;
use serde_json::{json, Value};
use wishkit::*;

#[test]
fn a_page_shows_each_reader_their_own_moments_of_the_film_it_shows_now() {
    run_test(|| async move {
        let who = json!({ "tok-alice": { "principal": "alice" }, "tok-bob": { "principal": "bob" }, "tok-carol": { "principal": "carol" }, "tok-dave": { "principal": "dave" } });
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), who).await;
        srv.ws = srv.rpc("ws.create", json!({ "title": "Films" })).await["workspace_id"].as_str().unwrap().to_string();
        let mut films = Vec::new();
        for n in 1..=2u8 {
            let put = srv.nfs.put("alice", "assets", &format!("upload/{n}.mp4"), vec![n; 5000]).await;
            films.push(srv.rpc("asset.import_object", json!({ "bucket_id": put["bucket_id"], "key": put["key"] })).await["object_id"].as_str().unwrap().to_string());
        }
        let field = |id: &str, ty: &str| json!({ "field_id": id, "name": id, "type": ty });
        let table = |id: &str, key: &str, fields: Value| json!({ "op": "entity.create", "entity_id": id, "type_id": "buckyos.table-source", "parent_id": "data", "order_key": key, "name": id, "payload": { "fields": fields } });
        let moment = |id: &str, object: &str, from: u64, target: Value| json!({ "record_id": id, "values": { "title": id, "page": "watch-film", "object": object, "start_ms": from, "end_ms": from + 2000, "target": target } });
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "watch-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "x", "payload": { "kind": "folder" } },
            { "op": "entity.create", "entity_id": "watch", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "m", "name": "watch", "payload": { "kind": "surface", "layout": { "mode": "flow" }, "content_folder_id": "watch-content" } },
            { "op": "entity.create", "entity_id": "watch-video", "type_id": "buckyos.asset-ref", "parent_id": "watch-content", "order_key": "a", "name": "film.mp4", "payload": { "object_id": films[0], "duration_ms": 30000 } },
            { "op": "entity.create", "entity_id": "watch-film", "type_id": "buckyos.cell", "parent_id": "watch", "order_key": "a", "payload": { "view": { "type": "video_film" }, "source_ref": { "entity_id": "watch-video" }, "config": { "moments": "moments" } } },
            table("diary", "p", json!([field("title", "text")])), table("private", "q", json!([field("title", "text")])),
            table("moments", "r", json!([field("title", "text"), field("page", "text"), field("object", "text"), field("start_ms", "number"), field("end_ms", "number"), field("target", "json")])),
            { "op": "table.insert_records", "source_id": "diary", "records": [{ "record_id": "arrive", "values": { "title": "We arrive" } }, { "record_id": "leave", "values": { "title": "We leave" } }] },
            { "op": "table.insert_records", "source_id": "private", "records": [{ "record_id": "letter", "values": { "title": "The letter" } }] },
            { "op": "table.insert_records", "source_id": "moments", "records": [
                moment("e1", &films[0], 9000, json!({ "entity_id": "diary", "record_id": "arrive" })), moment("e2", &films[0], 4000, json!({ "entity_id": "private", "record_id": "letter" })),
                moment("e3", &films[0], 20_000, json!({ "entity_id": "diary", "record_id": "nobody" })), moment("e4", &films[1], 11_000, json!({ "entity_id": "diary", "record_id": "arrive" })),
            ] },
        ])).await;
        let grant = |subject: &str, resource: &str, allow: &[&str]| json!({ "subject": subject, "resource": resource, "allow": allow });
        let r = srv.rpc("acl.set", json!({ "changes": [
            grant("bob", "watch", &["read"]), grant("bob", "watch-content", &["read"]), grant("bob", "diary", &["read"]),
            grant("carol", "watch", &["read"]), grant("carol", "watch-content", &["read"]), grant("dave", "diary", &["read"]) ] })).await;
        assert_eq!(r["ok"], true, "{r}");

        let ids = |r: &Value| r["result"]["moments"].as_array().map(|l| l.iter().map(|m| m["id"].as_str().unwrap().to_string()).collect::<Vec<_>>());
        let see = |who: &'static str| srv.call_as(who, "media.moments", json!({ "entity_id": "watch-film" }));
        // in the order of the film; the one whose record does not exist is nobody's
        assert_eq!(ids(&see("tok-alice").await), Some(vec!["e2".into(), "e1".into()]));
        let bob = see("tok-bob").await;
        assert_eq!(ids(&bob), Some(vec!["e1".into()]));
        assert_eq!(bob["result"]["moments"][0], json!({ "id": "e1", "start_ms": 9000, "end_ms": 11000, "target": { "entity_id": "diary", "record_id": "arrive" } }));
        assert_eq!(bob["result"]["media"]["object_id"], json!(films[0]));
        // what bob may not read is not mentioned in any way, and carol sees the film alone
        assert!(!bob.to_string().contains("private") && !bob.to_string().contains("letter") && !bob.to_string().contains("e2"), "{bob}");
        let carol = see("tok-carol").await;
        assert_eq!((ids(&carol), carol["result"]["media"]["size"].as_u64()), (Some(vec![]), Some(5000)));
        assert!(!carol.to_string().contains("diary"), "{carol}");
        assert_eq!(see("tok-dave").await["result"]["ok"], json!(false));
        // the rows themselves are nobody's but the makers'
        for reader in ["tok-bob", "tok-carol"] {
            let r = srv.call_as(reader, "doc.query", json!({ "sql": "SELECT _id FROM \"~moments\"" })).await;
            assert_ne!(r["result"]["ok"], json!(true), "{r}");
        }

        // the page is put to the second film: film and times change together
        let url = |r: &Value| format!("{}{}", srv.base.trim_end_matches("/kapi/aiworkspace"), r["result"]["url"].as_str().unwrap());
        let old = url(&srv.call_as("tok-carol", "asset.stream_url", json!({ "object_id": films[0] })).await);
        assert_eq!(srv.http.get(&old).send().await.unwrap().status().as_u16(), 200);
        srv.commit(json!([{ "op": "entity.set_keys", "entity_id": "watch-video", "keys": [{ "key": "object_id", "value": films[1], "expect": { "rev": 1 } }] }])).await;
        let bob = see("tok-bob").await;
        assert_eq!((ids(&bob), bob["result"]["moments"][0]["start_ms"].as_u64(), &bob["result"]["media"]["object_id"]), (Some(vec!["e4".into()]), Some(11_000), &json!(films[1])));
        // the first film is on no page any more: its address gives nothing
        assert_eq!(srv.http.get(&old).send().await.unwrap().status().as_u16(), 404);

        // the right to the event goes, then the right to the page
        srv.rpc("acl.set", json!({ "changes": [grant("bob", "diary", &[])] })).await;
        assert_eq!(ids(&see("tok-bob").await), Some(vec![]));
        let playing = url(&srv.call_as("tok-bob", "asset.stream_url", json!({ "object_id": films[1] })).await);
        srv.rpc("acl.set", json!({ "changes": [grant("bob", "watch", &[]), grant("bob", "watch-content", &[])] })).await;
        assert_eq!(see("tok-bob").await["result"]["ok"], json!(false));
        assert_eq!(srv.http.get(&playing).header("range", "bytes=0-9").send().await.unwrap().status().as_u16(), 404);
    });
}
