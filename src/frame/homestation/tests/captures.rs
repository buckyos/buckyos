//! Spider captures as the owner meets them: the quote-forward (spider-garden TODO §4.7, K11),
//! the source name in `reading.list` meta and the Spider count of `ui.bootstrap`.

mod common;

use buckyos_api::bucket_client::ListRequest;
use buckyos_api::HOMESTATION_BUCKET_PUBLISHED;
use common::*;
use serde_json::{json, Value};

struct Files {
    text: String,
    text_bytes: u64,
    cover: String,
    picture: String,
    picture_bytes: u64,
}

async fn files(node: &Node) -> Files {
    let body = "# Export rules\n\nThe whole article, which only the owner holds.".repeat(20);
    let text = node.station.store_text_file("articles/t1/index.md", "index.md", "text/markdown", body.as_bytes()).await.unwrap();
    let cover = node.station.store_text_file("covers/c1/cover.png", "cover.png", "image/png", b"\x89PNG cover").await.unwrap();
    let picture = node.station.store_text_file("covers/c2/chart.png", "chart.png", "image/png", b"\x89PNG chart of exports").await.unwrap();
    Files { text, text_bytes: body.len() as u64, cover, picture, picture_bytes: 21 }
}

fn shell(publisher: &str, nonce: &str, files: Option<&Files>) -> Value {
    let url = format!("https://news.yahoo.co.jp/articles/{nonce}");
    let mut object = json!({
        "kind": "post", "publisher": publisher, "iat": homestation::now_s(), "nonce": nonce,
        "content": { "type": "article", "title": "Export rules take effect next month", "summary": "政府公布了先进制程设备的出口许可细则。".repeat(20) },
        "tags": ["科技"],
        "link": url,
        "source": { "kind": "web", "original_url": url, "original_author": "Kyodo", "captured_at_ms": homestation::now_ms() },
    });
    if let Some(f) = files {
        object["wraps"] = json!(f.text);
        object["content"]["cover"] = json!(f.cover);
        object["content"]["media"] = json!([{ "object": f.cover, "alt": "cover" }, { "object": f.picture, "alt": "chart" }]);
    }
    object
}

async fn capture(net: &Net, name: &str, nonce: &str, files: Option<&Files>, base_on: Option<&str>) -> String {
    let mut object = shell(&net.n(name).did, nonce, files);
    if let Some(base) = base_on {
        object["base_on"] = json!(base);
    }
    let article = format!("{:0>16}", nonce.bytes().map(|b| format!("{:x}", b % 16)).collect::<String>());
    let spider = json!({ "source": "news-yahoo-co-jp", "source_title": "Yahoo Japan", "needs": "login", "article": &article[..16], "url": format!("https://news.yahoo.co.jp/articles/{nonce}") });
    net.rpc(name, "capture.put", json!({ "object": object, "spider": spider })).await["obj_id"].as_str().unwrap().to_string()
}

async fn published_objects(node: &Node) -> Vec<String> {
    let bucket = node.station.bucket(HOMESTATION_BUCKET_PUBLISHED).unwrap();
    let req = ListRequest { prefix: "feed/".into(), ..Default::default() };
    node.station.store.buckets().await.unwrap().list_objects(&bucket, &req).await.unwrap().items.into_iter().filter_map(|b| b.obj_id).collect()
}

/// K11: the words are required; the forward is the words and a card of the capture, its full
/// text only with `full`, which `publish.share_target` says is allowed; another user sees the
/// card and reads the full text only when it went along.
#[tokio::test(flavor = "multi_thread")]
async fn quote_forwards_carry_a_card() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    let (alice, bob) = (net.n("alice"), net.n("bob"));
    alice.add_contact(bob, true, &[]);
    bob.add_contact(alice, true, &[]);
    for n in ["alice", "bob"] {
        net.rpc(n, "admin.run", json!({ "task": "friends" })).await;
    }
    net.deliver_all().await;
    let f = files(alice).await;
    let card_only = capture(&net, "alice", "c1", Some(&f), None).await;
    let with_text = capture(&net, "alice", "c2", Some(&f), None).await;
    let bare = capture(&net, "alice", "c3", None, None).await;

    for text in ["", "   "] {
        let e = net.try_rpc("alice", "publish.share_capture", json!({ "capture_id": card_only, "text": text })).await.unwrap_err();
        assert!(e.starts_with("bad_request") && e.contains("homestation.validation.commentEmpty"), "{e}");
    }
    assert!(net.try_rpc("alice", "publish.share_capture", json!({ "capture_id": card_only })).await.is_err(), "text is required");

    let full_bytes = f.text_bytes + f.picture_bytes;
    assert_eq!(net.rpc("alice", "publish.share_target", json!({ "capture_id": card_only })).await, json!({ "full_allowed": true, "full_bytes": full_bytes }));
    assert_eq!(net.rpc("alice", "publish.share_target", json!({ "capture_id": bare })).await, json!({ "full_allowed": false, "full_bytes": 0, "reason": "no_full_text" }));
    net.rpc("alice", "prefs.set_forward_full_text", json!({ "on": false })).await;
    assert_eq!(net.rpc("alice", "publish.share_target", json!({ "capture_id": card_only })).await, json!({ "full_allowed": false, "full_bytes": full_bytes, "reason": "disabled" }));
    let e = net.try_rpc("alice", "publish.share_capture", json!({ "capture_id": with_text, "text": "worth reading", "full": true })).await.unwrap_err();
    assert!(e.starts_with("bad_request") && e.contains("homestation.share.fullNotAllowed: disabled"), "{e}");
    let e = net.try_rpc("alice", "publish.share_capture", json!({ "capture_id": bare, "text": "worth reading", "full": true })).await.unwrap_err();
    assert!(e.contains("homestation.share.fullNotAllowed: no_full_text"), "{e}");
    net.rpc("alice", "prefs.set_forward_full_text", json!({ "on": true })).await;
    assert!(net.try_rpc("bob", "publish.share_target", json!({ "capture_id": card_only })).await.is_err(), "only the owner's captures");

    // The default: the words and the card, no full text.
    let task = net.rpc("alice", "publish.share_capture", json!({ "capture_id": card_only, "text": "Makers are worried", "audience": { "kind": "friends" } })).await;
    assert_eq!(task["stage"], "published", "{task}");
    let forward = task["objId"].as_str().unwrap().to_string();
    net.deliver_all().await;
    let seen = net.rpc("bob", "item.get", json!({ "objId": forward })).await["item"].clone();
    let object = &seen["object"];
    assert_eq!(object["kind"], "post");
    assert_eq!(object["content"]["type"], "link");
    assert_eq!(object["content"]["text"], "Makers are worried");
    assert_eq!(object["content"]["title"], "Export rules take effect next month");
    let summary = object["content"]["summary"].as_str().unwrap();
    assert_eq!(summary.chars().count(), 200);
    assert!(summary.ends_with('…'));
    assert_eq!(object["content"]["cover"], f.cover);
    assert!(object["content"].get("media").is_none() && object.get("wraps").is_none(), "{object}");
    assert_eq!(object["link"], "https://news.yahoo.co.jp/articles/c1");
    assert_eq!((object["source"]["name"].as_str(), object["source"]["original_author"].as_str()), (Some("Yahoo Japan"), Some("Kyodo")));
    assert_eq!(object["tags"], json!(["科技"]));
    assert_eq!((seen["sourceName"].as_str(), seen["capturedFrom"].as_str()), (Some("Yahoo Japan"), Some("news.yahoo.co.jp")));
    assert_eq!(seen["verification"], "wrapper_only");
    let proof = Some(net.proof("bob", "alice").await);
    assert_eq!(net.get(&format!("{}/objects/{}", alice.home, f.cover), proof.clone()).await.0, 200, "the card's cover");
    assert_eq!(net.get(&format!("{}/objects/{}", alice.home, f.text), proof.clone()).await.0, 404, "not the full text");
    assert_eq!(net.get(&format!("{}/objects/{card_only}", alice.home), proof.clone()).await.0, 404, "the capture stays private");
    assert_eq!(net.rpc("alice", "item.get", json!({ "objId": card_only })).await["sharedAs"], forward);
    let held = published_objects(alice).await;
    assert!(held.contains(&f.cover) && !held.contains(&f.text), "{held:?}");
    // One forward per capture.
    let again = net.rpc("alice", "publish.share_capture", json!({ "capture_id": card_only, "text": "other words" })).await;
    assert_eq!(again["objId"], forward);

    // With the full text: the wrapped text and the pictures go along and take published space.
    let task = net.rpc("alice", "publish.share_capture", json!({ "capture_id": with_text, "text": "The whole piece", "full": true })).await;
    assert_eq!(task["stage"], "published", "{task}");
    net.deliver_all().await;
    let seen = net.rpc("bob", "item.get", json!({ "objId": task["objId"] })).await["item"].clone();
    assert_eq!(seen["object"]["content"]["type"], "article");
    assert_eq!(seen["object"]["wraps"], f.text);
    assert_eq!(seen["object"]["content"]["media"].as_array().unwrap().len(), 2);
    assert_eq!(net.get(&format!("{}/objects/{}", alice.home, f.text), proof.clone()).await.0, 200);
    assert!(published_objects(alice).await.contains(&f.text));
}

async fn spider_count(net: &Net) -> Option<i64> {
    net.rpc("alice", "ui.bootstrap", json!({})).await["syncStatus"]["spider"].as_i64()
}

/// `reading.list` meta names the source (the Spider's `source_title`, a HomeStation source's
/// name); `ui.bootstrap.syncStatus.spider` counts the Spider's objects in the Inbox.
#[tokio::test(flavor = "multi_thread")]
async fn source_names_and_spider_counts() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    let (alice, bob) = (net.n("alice"), net.n("bob"));
    alice.add_contact(bob, true, &[]);
    bob.add_contact(alice, true, &[]);
    for n in ["alice", "bob"] {
        net.rpc(n, "admin.run", json!({ "task": "friends" })).await;
    }
    net.deliver_all().await;
    assert_eq!(spider_count(&net).await, Some(0));
    let v1 = capture(&net, "alice", "c1", None, None).await;
    assert_eq!(spider_count(&net).await, Some(1));
    let v2 = capture(&net, "alice", "c2", None, Some(&v1)).await;
    assert_eq!(spider_count(&net).await, Some(1), "the corrected version left the Inbox");

    let friend = publish(&net, "bob", "b1", text_input("Export rules, a friend's view", public())).await;
    net.deliver_all().await;
    net.rpc("alice", "admin.run", json!({ "task": "selection" })).await;
    net.rpc("alice", "rules.put", json!({ "rule": { "list": "feed", "when": { "keywords_any": ["export"] } } })).await;
    let page = net.rpc("alice", "reading.list", json!({ "limit": 50 })).await;
    let ids: Vec<&str> = page["objIds"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(ids.contains(&v2.as_str()) && ids.contains(&friend["objId"].as_str().unwrap()), "{page}");
    assert_eq!(page["meta"][&v2]["source"], "Yahoo Japan");
    assert_eq!(page["meta"][friend["objId"].as_str().unwrap()]["source"], "bob", "{}", page["meta"]);
}

fn product(site_id: &str, brand: &str) -> Value {
    json!({
        "site": "shop.example.com", "site_id": site_id, "url": format!("https://shop.example.com/p/{site_id}"),
        "name": "Mini 4 Pro", "brand": brand, "offer": { "price": { "amount": 75900, "currency": "USD" } },
    })
}

fn product_capture(publisher: &str, wraps: &str, content_type: &str) -> Value {
    let url = "https://shop.example.com/p/A1";
    json!({
        "kind": "post", "publisher": publisher, "iat": homestation::now_s(),
        "content": { "type": content_type, "title": "Mini 4 Pro" },
        "wraps": wraps, "link": url, "act": "added",
        "source": { "kind": "web", "original_url": url, "name": "Example Shop", "captured_at_ms": homestation::now_ms(), "section": "page" },
    })
}

/// A record comes along with the capture that wraps it (`wrapped`): checked, stored with it,
/// and searched by what only the record says.
#[tokio::test(flavor = "multi_thread")]
async fn captures_carry_their_records() {
    let net = Net::new(&["alice"], &[]).await;
    let alice = net.n("alice");
    let spider = json!({ "source": "shop-example-com", "source_title": "Example Shop", "needs": "http", "article": "0123456789abcdef", "url": "https://shop.example.com/p/A1" });
    let record = product("A1", "DJI");
    let record_id = homestation::objects::check_record("cyprod", record.clone()).unwrap().0;

    let lone = net.try_rpc("alice", "capture.put", json!({ "object": product_capture(&alice.did, &record_id, "product"), "spider": spider })).await.unwrap_err();
    assert!(lone.contains("homestation.capture.wrapped: the record it wraps comes along"), "{lone}");
    let other = homestation::objects::check_record("cyprod", product("A2", "DJI")).unwrap().0;
    let e = net
        .try_rpc("alice", "capture.put", json!({ "object": product_capture(&alice.did, &other, "product"), "spider": spider, "wrapped": { "obj_type": "cyprod", "object": record } }))
        .await
        .unwrap_err();
    assert!(e.contains("not the object it wraps"), "{e}");
    let e = net
        .try_rpc("alice", "capture.put", json!({ "object": product_capture(&alice.did, &record_id, "event"), "spider": spider, "wrapped": { "obj_type": "cyprod", "object": record } }))
        .await
        .unwrap_err();
    assert!(e.contains("content.type event does not match wraps cyprod"), "{e}");
    let e = net
        .try_rpc("alice", "capture.put", json!({ "object": product_capture(&alice.did, &record_id, "product"), "spider": spider, "wrapped": { "obj_type": "cyprod", "object": product("A1", " DJI ") } }))
        .await
        .unwrap_err();
    assert!(e.contains("homestation.capture.wrapped"), "{e}");

    let put = net.rpc("alice", "capture.put", json!({ "object": product_capture(&alice.did, &record_id, "product"), "spider": spider, "wrapped": { "obj_type": "cyprod", "object": record } })).await;
    assert_eq!(put["state"], "new", "{put}");
    let capture = put["obj_id"].as_str().unwrap().to_string();
    let seen = net.rpc("alice", "item.get", json!({ "objId": capture })).await["item"].clone();
    assert_eq!((seen["object"]["content"]["type"].as_str(), seen["object"]["act"].as_str()), (Some("product"), Some("added")), "{seen}");
    assert_eq!(seen["object"]["source"]["section"], "page");

    let found = net.rpc("alice", "inbox.search", json!({ "query": "dji" })).await;
    let ids: Vec<&str> = found["items"].as_array().unwrap().iter().filter_map(|i| i["obj_id"].as_str()).collect();
    assert_eq!(ids, vec![capture.as_str()], "{found}");
    // Stored, the record no longer has to come along.
    let again = net.rpc("alice", "capture.put", json!({ "object": product_capture(&alice.did, &record_id, "product"), "spider": spider })).await;
    assert!(again["obj_id"].is_string(), "{again}");
}
