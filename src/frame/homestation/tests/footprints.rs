mod common;

use buckyos_api::bucket_client::ListRequest;
use buckyos_api::{HOMESTATION_BUCKET_ENTRIES, HOMESTATION_BUCKET_SCRATCH};
use common::*;
use homestation::objects::{get_object, object_dependencies};
use homestation::publish::{entry_versions, get_head, list_entries};
use ndn_lib::FootprintObject;
use serde_json::{json, Value};

fn footprint() -> Value {
    json!({
        "v": 1, "actor": did_of("alice"), "visit_id": "e".repeat(32), "kind": "checkin",
        "occurred_at_ms": 1774658400000u64, "note": "first visit",
        "place": {"name":"Garden", "address":"Park Road", "geo":{"lat":35.123456,"lon":139.5}},
        "origin":{"app_id":"aiworkspace","workspace_id":"trip","source_id":"visits","record_id":"r1"}
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn one_private_post_per_object_even_on_race_retry_and_withdrawal() {
    let net = Net::new(&["alice"], &[]).await;
    let alice = net.n("alice");
    let station = &alice.station;
    let object = footprint();
    let (_, id) = FootprintObject::from_json_value_checked(object.clone()).unwrap();
    let id = id.to_string();
    let publish = || net.rpc("alice", "publish.footprint", json!({"object": object, "footprint_id":id}));
    let (a, b, c) = tokio::join!(publish(), publish(), publish());
    assert_eq!([&a, &b, &c].iter().filter(|p| p["created"] == true).count(), 1);
    for p in [&a, &b, &c] {
        assert_eq!(p["entry"], a["entry"]);
        assert_eq!(p["obj_id"], a["obj_id"]);
        assert_eq!(p["footprint_id"], id);
        assert_eq!(p["state"], "active");
    }
    let retry = net.rpc("alice", "publish.footprint", json!({"footprint_id":id, "audience":public()})).await;
    assert_eq!(retry["created"], false);
    assert_eq!(retry["obj_id"], a["obj_id"]);
    let entry = a["entry"].as_str().unwrap().to_string();
    let feed_id = a["obj_id"].as_str().unwrap().to_string();
    let lookup = feed_id.clone();
    let feed = station.db.call(move |db| {
        let entries = list_entries(db, "ORDER BY created_at")?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].audience, homestation::audience::AudienceSpec::only(&did_of("alice")));
        assert_eq!(entry_versions(db, &entries[0].entry)?, vec![lookup.clone()]);
        assert_eq!(get_head(db, &entries[0].entry)?.unwrap().seq, 1);
        let text: String = db.query_row("SELECT text FROM feed_index WHERE owner=?1 AND obj_id=?2", [db.owner, &lookup], |r| r.get(0))?;
        assert!(text.contains("first visit") && text.contains("Park Road"));
        Ok(get_object(db, &lookup)?.unwrap())
    }).await.unwrap();
    assert!(feed.jwt.is_some());
    assert_eq!(feed.body["publisher"], alice.did);
    assert_eq!(feed.body["wraps"], id);
    assert_eq!(feed.body["content"]["type"], "footprint");
    assert_eq!(feed.body["content"]["title"], "Garden");
    assert_eq!(net.get(&format!("{}/objects/{id}", alice.home), None).await.0, 404);
    let bucket = station.bucket(HOMESTATION_BUCKET_ENTRIES).unwrap();
    let client = station.store.buckets().await.unwrap();
    let bound = client.list_objects(&bucket, &ListRequest::default()).await.unwrap().items;
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0].obj_id.as_deref(), Some(feed_id.as_str()));
    let body = station.store.get_named_object(&id).await.unwrap().unwrap();
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), object);
    net.rpc("alice", "entry.withdraw", json!({"entry":entry})).await;
    let retry = publish().await;
    assert_eq!(retry["state"], "withdrawn");
    assert_eq!(retry["created"], false);
    assert_eq!(retry["obj_id"], feed_id);
    assert!(client.list_objects(&bucket, &ListRequest::default()).await.unwrap().items.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn validates_actor_object_and_registered_files_before_publication() {
    let net = Net::new(&["alice"], &[]).await;
    let alice = net.n("alice");
    let station = &alice.station;
    let invalid = |params| net.try_rpc("alice", "publish.footprint", params);
    let mut object = footprint();
    object["actor"] = json!(did_of("bob"));
    assert!(invalid(json!({"object":object})).await.is_err());
    object = footprint();
    object["origin"] = json!({"workspace_id":"x"});
    assert!(invalid(json!({"object":object})).await.is_err());
    object = footprint();
    assert!(invalid(json!({"object":object,"footprint_id":format!("cyfoot:{}", "f".repeat(64))})).await.is_err());
    assert!(invalid(json!({"object":object,"audience":{"kind":"dids","dids":[]}})).await.is_err());
    object["attachments"] = json!([format!("cyfile:{}", "a".repeat(64))]);
    assert!(invalid(json!({"object":object})).await.is_err());
    assert!(station.db.call(|c| list_entries(c, "ORDER BY created_at")).await.unwrap().is_empty());

    let (stamp, _) = station.store_file("uploads/stamp", "stamp.png", "image/png", vec![3; 1024], json!({})).await.unwrap();
    let (photo, _) = station.store_file("uploads/photo", "photo.png", "image/png", vec![5; 1024], json!({})).await.unwrap();
    object["stamp"] = json!(stamp);
    object["attachments"] = json!([stamp, photo]);
    let post = net.rpc("alice", "publish.footprint", json!({"object":object,"audience":public()})).await;
    assert_eq!(post["created"], true);
    let id = post["footprint_id"].as_str().unwrap();
    let feed_id = post["obj_id"].as_str().unwrap();
    let feed = station.store.get_named_object(feed_id).await.unwrap().unwrap();
    let feed: Value = serde_json::from_str(&feed).unwrap();
    assert_eq!(feed["content"]["cover"], stamp);
    assert_eq!(feed["content"]["media"], json!([{"object":photo}]));
    let body = station.store.get_named_object(id).await.unwrap().unwrap();
    assert_eq!(object_dependencies(id, &body).unwrap(), vec![stamp.clone(), photo.clone()]);
    let scratch = station.bucket(HOMESTATION_BUCKET_SCRATCH).unwrap();
    for key in ["uploads/stamp", "uploads/photo"] {
        station.store.buckets().await.unwrap().delete(&scratch, key, None).await.unwrap();
    }
    assert!(station.store.is_complete(feed_id).await.unwrap());
    for part in [id, &stamp, &photo] {
        assert_eq!(net.get(&format!("{}/objects/{part}", alice.home), None).await.0, 200);
    }
    assert_eq!(station.store.read_file(&photo).await.unwrap().unwrap(), vec![5; 1024]);
    object["note"] = json!("corrected");
    let revised = net.rpc("alice", "publish.footprint", json!({"object":object})).await;
    assert_eq!(revised["created"], true);
    assert_ne!(revised["obj_id"], feed_id);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_capture_can_be_published_by_id_once() {
    let net = Net::new(&["alice"], &[]).await;
    let alice = net.n("alice");
    let mut object = footprint();
    object["origin"] = json!({"url":"https://maps.example/visit?day=7#checkin"});
    let (_, id) = FootprintObject::from_json_value_checked(object.clone()).unwrap();
    let capture = net.rpc("alice", "capture.put", json!({
        "object":{"kind":"post","publisher":alice.did,"iat":1,"content":{"type":"footprint"},"wraps":id.to_string()},
        "wrapped":{"obj_type":"cyfoot","object":object},
        "spider":{"source":"maps","needs":"http","url":"https://maps.example/visit","article":"0123456789abcdef"}
    })).await;
    let post = net.rpc("alice", "publish.footprint", json!({"footprint_id":id.to_base32(),"audience":public()})).await;
    assert_eq!(post["created"], true);
    assert_ne!(post["obj_id"], capture["obj_id"]);
    assert_eq!(post["footprint_id"], id.to_string());
    let (status, body, _) = net.get(&format!("{}/objects/{}", alice.home, id.to_string()), None).await;
    assert_eq!(status, 200);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), object);
    let retry = net.rpc("alice", "publish.footprint", json!({"object":object})).await;
    assert_eq!(retry["created"], false);
    assert_eq!(retry["obj_id"], post["obj_id"]);
}
