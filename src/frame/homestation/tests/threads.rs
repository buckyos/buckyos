//! The Spider's captures in the Inbox, reading rules, AI Threads and the Inbox scan
//! (spider-garden TODO §3.6–§3.8, contracts K3–K9): Agents acting for their owner, Thread rules
//! that leave the default Feed alone, corrections in place, verdicts per rule revision.

mod common;

use common::*;
use homestation::protocol::{obj_id_of, OBJ_TYPE_FILE};
use serde_json::{json, Value};

fn shell(publisher: &str, title: &str, nonce: &str, base_on: Option<&str>) -> Value {
    let url = format!("https://news.example/{nonce}");
    let mut object = json!({
        "kind": "post",
        "publisher": publisher,
        "iat": homestation::now_s(),
        "nonce": nonce,
        "content": { "type": "article", "title": title, "summary": format!("{title}: the details") },
        "link": url,
        "source": { "kind": "web", "original_url": url, "captured_at_ms": homestation::now_ms() },
    });
    if let Some(base) = base_on {
        object["base_on"] = json!(base);
    }
    object
}

fn spider(source: &str, article: &str) -> Value {
    json!({ "source": source, "source_title": format!("{source} news"), "needs": "http", "article": article, "url": format!("https://news.example/{article}") })
}

async fn capture(net: &Net, caller: &str, home: &str, title: &str, nonce: &str, base_on: Option<&str>) -> Value {
    let owner = net.n(home).did.clone();
    let article = format!("{:0>16}", nonce.bytes().map(|b| format!("{:x}", b % 16)).collect::<String>());
    net.rpc(caller, "capture.put", json!({ "home": home, "object": shell(&owner, title, nonce, base_on), "spider": spider("news-x", &article[..16]) })).await
}

fn ids(page: &Value) -> Vec<String> {
    page["objIds"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

async fn list(net: &Net, name: &str, list: &str) -> Value {
    net.rpc(name, "reading.list", json!({ "list": list, "limit": 50 })).await
}

/// K3: an Agent writes its owner's HomeStation with `home`, only as a `read_write` Agent of that
/// owner and only for the whitelisted methods; the owner's own calls are unchanged.
#[tokio::test(flavor = "multi_thread")]
async fn agents_act_for_their_owner_only() {
    let net = Net::new_zones_with_agents(&["lin"], &[], &[], &[("lin", "kai")], &[], &[("lin", "jarvis"), ("lin", "helper")]).await;
    let lin = net.n("lin");
    let same = json!({ "home": "lin", "object": shell(&lin.did, "Spider article", "a1", None), "spider": spider("news-x", "0123456789abcdef") });
    let put = net.rpc("jarvis", "capture.put", same.clone()).await;
    assert_eq!(put["state"], "new");
    let obj_id = put["obj_id"].as_str().unwrap().to_string();
    let candidates: Vec<String> = lin.station.db.call(|c| {
        let mut stmt = c.prepare("SELECT obj_id FROM candidates WHERE owner=?1 AND private_capture=1")?;
        let rows = stmt.query_map([c.owner], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
        Ok(rows)
    }).await.unwrap();
    assert_eq!(candidates, vec![obj_id.clone()], "the capture is in the owner's Inbox");
    assert_eq!(net.rpc("jarvis", "capture.held", json!({ "home": "lin", "obj_ids": [obj_id] })).await["held"], json!([]));

    let denied = |e: Result<Value, String>| e.unwrap_err();
    // Another user's home, a method outside the whitelist, a person as caller.
    let e = denied(net.try_rpc("jarvis", "rules.list", json!({ "home": "kai" })).await);
    assert!(e.contains("homestation.agentNotAllowed"), "{e}");
    let e = denied(net.try_rpc("jarvis", "publish.create", json!({ "home": "lin", "key": "x", "input": text_input("hi", public()) })).await);
    assert!(e.contains("homestation.agentNotAllowed") && e.contains("publish.create"), "{e}");
    let e = denied(net.try_rpc("kai", "rules.list", json!({ "home": "lin" })).await);
    assert!(e.contains("homestation.agentNotAllowed"), "{e}");
    // A read-only Agent.
    for u in lin.users.0.lock().unwrap().iter_mut().filter(|u| u.user == "helper") {
        u.agent.as_mut().unwrap().permission_mode = buckyos_api::AgentPermissionMode::ReadOnly;
    }
    let e = denied(net.try_rpc("helper", "capture.put", json!({ "home": "lin", "object": shell(&lin.did, "x", "a2", None), "spider": spider("news-x", "0123456789abcdef") })).await);
    assert!(e.contains("read-only"), "{e}");
    // Without `home` an Agent is on its own station; the owner is unaffected either way.
    assert_eq!(net.rpc("jarvis", "rules.list", json!({})).await["rules"], json!([]));
    assert_eq!(net.rpc("lin", "rules.list", json!({ "home": "lin" })).await["rules"], json!([]));
    assert!(net.try_rpc("lin", "rules.list", json!({ "home": "kai" })).await.is_err());
    // The capture must be the owner's.
    let e = denied(net.try_rpc("jarvis", "capture.put", json!({ "home": "lin", "object": shell(&net.n("kai").did, "x", "a3", None), "spider": spider("news-x", "0123456789abcdef") })).await);
    assert!(e.contains("homestation.capture.publisher"), "{e}");
    // The Spider maintenance job reads the owner's sources: failing since the first error after the last success.
    lin.station.db.call(|c| Ok(c.execute("INSERT INTO sources(owner, id, kind, url, name, basis, notify, created_at, updated_at) VALUES (?1, 'src-rss', 'rss', 'https://feed.example/rss', 'Feed', '[\"active\"]', 'unsupported', 5, 5)", [c.owner])?)).await.unwrap();
    lin.station.record_source_error("src-rss", "HTTP 503").await.unwrap();
    let first = net.rpc("jarvis", "sources.list", json!({ "home": "lin" })).await["sources"][0].clone();
    lin.station.record_source_error("src-rss", "timeout").await.unwrap();
    let again = net.rpc("jarvis", "sources.list", json!({ "home": "lin" })).await["sources"][0].clone();
    assert_eq!((again["createdAt"].as_i64(), again["lastError"]["reason"].as_str()), (Some(5), Some("timeout")), "{again}");
    assert!(first["failingSince"].as_i64().is_some() && again["failingSince"] == first["failingSince"], "{first} {again}");
    // The same object again changes nothing.
    assert_eq!(net.rpc("jarvis", "capture.put", same).await["state"], "exists");
}

/// SR8: Thread rules put objects in their own list only; the default Feed admits what it did
/// before, deleting the Thread leaves `feed` as it was; a rule for `feed` is the way in.
#[tokio::test(flavor = "multi_thread")]
async fn thread_rules_leave_the_default_feed_alone() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    let (alice, bob) = (net.n("alice"), net.n("bob"));
    alice.add_contact(bob, true, &[]);
    bob.add_contact(alice, true, &[]);
    for n in ["alice", "bob"] {
        net.rpc(n, "admin.run", json!({ "task": "friends" })).await;
    }
    net.deliver_all().await;
    let friend = publish(&net, "bob", "b1", text_input("Ohtani hits his 50th home run", public())).await;
    net.deliver_all().await;
    let ohtani = capture(&net, "alice", "alice", "Ohtani signs again", "c1", None).await["obj_id"].as_str().unwrap().to_string();
    let other = capture(&net, "alice", "alice", "Rain in Tokyo", "c2", None).await["obj_id"].as_str().unwrap().to_string();
    net.rpc("alice", "admin.run", json!({ "task": "pull" })).await;
    net.rpc("alice", "admin.run", json!({ "task": "selection" })).await;
    let feed_before = ids(&list(&net, "alice", "feed").await);
    assert!(feed_before.contains(&friend["objId"].as_str().unwrap().to_string()), "{feed_before:?}");
    assert!(!feed_before.contains(&ohtani) && !feed_before.contains(&other), "Spider objects stay in the Inbox without a rule");

    let created = net.rpc("alice", "threads.create", json!({ "query": "Ohtani news", "rule": { "when": { "keywords_any": ["ohtani", "大谷"] } } })).await;
    assert_eq!(created["backfilled"], 2, "{created}");
    assert_eq!((created["rule"]["by"].as_str(), created["rule"]["rev"].as_u64()), (Some("wizard"), Some(1)));
    let thread = created["thread"]["id"].as_str().unwrap().to_string();
    let page = list(&net, "alice", &thread).await;
    let mut got = ids(&page);
    got.sort();
    let mut want = vec![ohtani.clone(), friend["objId"].as_str().unwrap().to_string()];
    want.sort();
    assert_eq!(got, want);
    assert_eq!(page["meta"][&ohtani]["why"], "ohtani");
    assert_eq!(page["meta"][&ohtani]["rule"], created["rule"]["id"]);
    net.rpc("alice", "admin.run", json!({ "task": "selection" })).await;
    assert_eq!(ids(&list(&net, "alice", "feed").await), feed_before, "the Thread does not change the default Feed");

    // A new matching capture lands in the Thread on the next pass.
    let later = capture(&net, "alice", "alice", "大谷 interview", "c3", None).await["obj_id"].as_str().unwrap().to_string();
    net.rpc("alice", "admin.run", json!({ "task": "selection" })).await;
    assert!(ids(&list(&net, "alice", &thread).await).contains(&later));
    let threads = net.rpc("alice", "threads.list", json!({})).await;
    assert_eq!(threads["threads"][0]["counts"]["items"], 3, "{threads}");
    assert_eq!(threads["threads"][0]["keyword_only"], true);
    // Taking an item out keeps it out.
    net.rpc("alice", "threads.remove_item", json!({ "id": thread, "obj_id": later })).await;
    net.rpc("alice", "rules.put", json!({ "rule": created["rule"] })).await;
    assert!(!ids(&list(&net, "alice", &thread).await).contains(&later));
    assert_eq!(net.rpc("alice", "capture.held", json!({ "obj_ids": [ohtani, later] })).await["held"], json!([ohtani]));

    net.rpc("alice", "threads.delete", json!({ "id": thread })).await;
    assert_eq!(ids(&list(&net, "alice", "feed").await), feed_before, "deleting the Thread leaves feed intact");
    assert!(net.try_rpc("alice", "reading.list", json!({ "list": thread })).await.unwrap_err().contains("notFound"));
    assert_eq!(net.rpc("alice", "rules.list", json!({})).await["rules"], json!([]));

    // A rule for `feed`: backfilled and new objects of that source go to the default Feed.
    let rule = net.rpc("alice", "rules.put", json!({ "rule": { "list": "feed", "when": { "sources": ["news-x"] } } })).await;
    assert_eq!(rule["backfilled"], 3, "{rule}");
    let feed = list(&net, "alice", "feed").await;
    assert!(ids(&feed).contains(&other));
    assert_eq!(feed["meta"][&other]["why"], "news-x news");
    assert!(net.try_rpc("alice", "rules.put", json!({ "rule": { "list": "th-nope", "when": { "sources": ["x"] } } })).await.unwrap_err().contains("noSuchList"));
    assert!(net.try_rpc("alice", "rules.put", json!({ "rule": { "list": "feed", "when": {} } })).await.unwrap_err().contains("emptyWhen"));
}

/// A picture another app of the zone keeps in the zone store: HomeStation has no record of it.
async fn zone_picture(node: &Node, name: &str) -> String {
    let data = format!("picture {name}").into_bytes();
    let chunk = homestation::objects::chunk_id_of(&data).unwrap();
    let mut body = serde_json::to_value(ndn_lib::FileObject::new(format!("{name}.jpg"), data.len() as u64, chunk.clone())).unwrap();
    body["mime"] = json!("image/jpeg");
    let (id, jcs) = obj_id_of(OBJ_TYPE_FILE, &body).unwrap();
    let bucket = node.station.bucket(buckyos_api::HOMESTATION_BUCKET_SCRATCH).unwrap();
    node.station.store.put_bound_file(&bucket, name, &chunk, &data, &id, &jcs, Some("image/jpeg".into())).await.unwrap();
    id
}

async fn picture_capture(net: &Net, nonce: &str, picture: &str) -> String {
    let mut object = shell(&net.n("alice").did, &format!("Wallpaper {nonce}"), nonce, None);
    object["content"] = json!({ "type": "image", "title": format!("Wallpaper {nonce}"), "media": [{ "object": picture }] });
    let article = format!("{:0>16}", nonce.bytes().map(|b| format!("{:x}", b % 16)).collect::<String>());
    net.rpc("alice", "capture.put", json!({ "object": object, "spider": spider("wall", &article) })).await["obj_id"].as_str().unwrap().to_string()
}

fn card<'a>(page: &'a Value, id: &str) -> &'a Value {
    page["cards"].as_array().unwrap().iter().find(|c| c["item"]["objId"] == id).unwrap()
}

/// #928: what only a Thread took shows its media without entering the default Feed: descriptors
/// the zone store has come with the card, a friend's picture when it is read, the rest is
/// prepared when the item is opened. Only the owner, and only files their objects refer to.
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_shows_media_the_feed_never_prepared() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    let (alice, bob) = (net.n("alice"), net.n("bob"));
    alice.add_contact(bob, true, &[]);
    bob.add_contact(alice, true, &[]);
    for n in ["alice", "bob"] {
        net.rpc(n, "admin.run", json!({ "task": "friends" })).await;
    }
    net.deliver_all().await;

    let picture = zone_picture(alice, "kept").await;
    let kept = picture_capture(&net, "w1", &picture).await;
    let gone = obj_id_of(OBJ_TYPE_FILE, &json!({ "name": "gone.jpg", "size": 4, "content": homestation::objects::chunk_id_of(b"gone").unwrap() })).unwrap().0;
    let lost = picture_capture(&net, "w2", &gone).await;
    let unreferenced = zone_picture(alice, "unreferenced").await;
    let mut from_bob = Vec::new();
    for name in ["read", "opened"] {
        let (file, _) = bob.station.store_file(&format!("uploads/{name}"), &format!("{name}.png"), "image/png", vec![name.len() as u8; 4096], json!({ "width": 4, "height": 3 })).await.unwrap();
        let input = json!({ "text": format!("Wallpaper {name}"), "link": null, "audience": public(),
            "attachments": [{ "id": "a1", "kind": "image", "name": format!("{name}.png"), "status": "uploaded", "object": file }] });
        let post = publish(&net, "bob", name, input).await["objId"].as_str().unwrap().to_string();
        from_bob.push((post, file));
    }
    net.deliver_all().await;

    // The backfill puts them in the Thread before the default Feed looks at them.
    let created = net.rpc("alice", "threads.create", json!({ "query": "Wallpapers", "rule": { "when": { "keywords_any": ["wallpaper"] } } })).await;
    assert_eq!(created["backfilled"], 4, "{created}");
    let thread = created["thread"]["id"].as_str().unwrap().to_string();
    let content = |file: &str| {
        let url = format!("{}/objects/{file}/content?access={}", alice.home, alice.token);
        let net = &net;
        async move { net.get(&url, None).await.0 }
    };

    let page = list(&net, "alice", &thread).await;
    let listed = ids(&page);
    assert_eq!(card(&page, &kept)["item"]["media"][0]["file"]["mime"], "image/jpeg", "{page}");
    assert_eq!(content(&picture).await, 200);
    let (read, opened) = (&from_bob[0], &from_bob[1]);
    assert!(card(&page, &read.0)["item"]["media"][0]["file"].is_null());
    assert_eq!(content(&read.1).await, 200);
    assert_eq!(content(&gone).await, 404);
    assert_eq!(content(&unreferenced).await, 404, "nothing the owner holds refers to it");
    let proof = net.proof("bob", "alice").await;
    for auth in [None, Some(proof)] {
        for file in [&picture, &read.1] {
            assert_eq!(net.get(&format!("{}/objects/{file}/content", alice.home), auth.clone()).await.0, 404, "the owner's only");
        }
    }

    for id in [&kept, &lost, &opened.0] {
        assert!(net.rpc("alice", "reading.opened", json!({ "obj_id": id })).await["opened_at"].is_i64());
    }
    let page = list(&net, "alice", &thread).await;
    assert_eq!(ids(&page), listed);
    for (id, state, has_file) in [(&kept, "local", true), (&lost, "unavailable", false), (&read.0, "reachable", true), (&opened.0, "local", true)] {
        let card = card(&page, id);
        assert_eq!((card["resources"].as_str(), card["item"]["media"][0]["file"].is_object()), (Some(state), has_file), "{card}");
    }
    assert_eq!(content(&opened.1).await, 200);
    assert!(ids(&list(&net, "alice", "feed").await).is_empty(), "the default Feed is left alone");
}

/// #928: a picture whose publisher no longer lets the owner have it is told apart from one whose
/// bytes are gone or whose publisher is away: those may come back, trying again is worth it.
#[tokio::test(flavor = "multi_thread")]
async fn a_picture_not_shared_is_told_from_one_that_is_gone() {
    let net = Net::new(&["alice", "bob", "carol"], &[]).await;
    let (alice, bob) = (net.n("alice"), net.n("bob"));
    alice.add_contact(bob, true, &[]);
    bob.add_contact(alice, true, &[]);
    for n in ["alice", "bob"] {
        net.rpc(n, "admin.run", json!({ "task": "friends" })).await;
    }
    net.deliver_all().await;
    let mut posts = Vec::new();
    for (n, name) in ["closed", "gone", "away"].into_iter().enumerate() {
        let (file, _) = bob.station.store_file(&format!("uploads/{name}"), &format!("{name}.png"), "image/png", vec![n as u8; 2048], json!({ "width": 4, "height": 3 })).await.unwrap();
        let input = json!({ "text": format!("Wallpaper {name}"), "link": null, "audience": public(),
            "attachments": [{ "id": "a1", "kind": "image", "name": format!("{name}.png"), "status": "uploaded", "object": file }] });
        let post = publish(&net, "bob", name, input).await;
        posts.push((post["objId"].as_str().unwrap().to_string(), post["entry"].as_str().unwrap().to_string(), file, homestation::objects::chunk_id_of(&vec![n as u8; 2048]).unwrap()));
    }
    net.deliver_all().await;
    let created = net.rpc("alice", "threads.create", json!({ "query": "Wallpapers", "rule": { "when": { "keywords_any": ["wallpaper"] } } })).await;
    assert_eq!(created["backfilled"], 3, "{created}");
    let [closed, gone, away] = &posts[..] else { unreachable!() };
    net.rpc("bob", "entry.set_audience", json!({ "entry": closed.1, "audience": { "kind": "dids", "dids": [net.n("carol").did] } })).await;
    let bytes = named_store::NamedLocalStore::get_named_store_by_path(bob.dir().join("nfs/store")).await.unwrap();
    bytes.remove_chunk(&ndn_lib::ChunkId::new(&gone.3).unwrap()).await.unwrap();

    // The source gives an id it keeps from the reader and one it has never seen the same answer.
    let proof = net.proof("alice", "bob").await;
    let unknown = homestation::objects::chunk_id_of(b"never seen").unwrap();
    let mut answers = Vec::new();
    for path in [format!("objects/{}", closed.2), format!("chunks/{}", closed.3), format!("objects/{}/content", closed.2), format!("chunks/{unknown}"), format!("chunks/{}", gone.3)] {
        let (status, body, headers) = net.get(&format!("{}/{path}", bob.home), Some(proof.clone())).await;
        answers.push((status, body, headers.get("hs-reason").map(|v| v.to_str().unwrap().to_string())));
    }
    let refused = (404, "not found".to_string(), Some("not-readable".to_string()));
    assert_eq!(answers, vec![refused.clone(), refused.clone(), refused.clone(), refused, (404, "not found".to_string(), None)]);

    let content = |file: &str| {
        let (net, url) = (&net, format!("{}/objects/{file}/content?access={}", alice.home, alice.token));
        async move { net.get(&url, None).await.0 }
    };
    assert_eq!((content(&closed.2).await, content(&gone.2).await), (403, 404));
    for (post, state) in [(closed, "denied"), (gone, "unavailable")] {
        assert_eq!(net.rpc("alice", "item.retry_resources", json!({ "objId": post.0 })).await, json!(state));
    }
    bob.stop();
    // An answer that did not come refuses nothing.
    for post in [closed, away] {
        assert_eq!(net.rpc("alice", "item.retry_resources", json!({ "objId": post.0 })).await, json!("unavailable"));
    }
    bob.start().await;
    net.rpc("bob", "entry.set_audience", json!({ "entry": closed.1, "audience": public() })).await;
    for post in [closed, away] {
        assert_eq!(net.rpc("alice", "item.retry_resources", json!({ "objId": post.0 })).await, json!("local"));
        assert_eq!(content(&post.2).await, 200);
    }
}

/// #933: the pictures and the article a listed card shows count as held as long as it is listed,
/// also when the article they came from is in no list.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_listed_card_shows_is_held() {
    let net = Net::new(&["alice"], &[]).await;
    let alice = net.n("alice");
    let (picture, unused) = (zone_picture(alice, "shared").await, zone_picture(alice, "unused").await);
    let mut article = shell(&alice.did, "A long report", "article", None);
    article["content"]["media"] = json!([{ "object": picture }, { "object": unused }]);
    let article = net.rpc("alice", "capture.put", json!({ "object": article, "spider": spider("news-x", "00000000000000a1") })).await["obj_id"].as_str().unwrap().to_string();
    let held = |ids: Vec<String>| {
        let net = &net;
        async move { net.rpc("alice", "capture.held", json!({ "obj_ids": ids })).await["held"].clone() }
    };
    let all = vec![article.clone(), picture.clone(), unused.clone()];
    assert_eq!(held(all.clone()).await, json!([]), "an article in no list holds nothing");

    // A picture card made from it, and one that wraps the whole article, each in a Thread.
    let card = picture_capture(&net, "w1", &picture).await;
    let mut quote = shell(&alice.did, "Worth reading", "quote", None);
    quote["content"] = json!({ "type": "text", "text": "Worth reading" });
    quote["wraps"] = json!(article);
    let quote = net.rpc("alice", "capture.put", json!({ "object": quote, "spider": spider("news-x", "00000000000000a2") })).await["obj_id"].as_str().unwrap().to_string();
    let thread = |words: &str| {
        let (net, words) = (&net, words.to_string());
        async move { net.rpc("alice", "threads.create", json!({ "query": words, "rule": { "when": { "keywords_any": [words] } } })).await["thread"]["id"].as_str().unwrap().to_string() }
    };
    let wallpapers = thread("wallpaper").await;
    assert_eq!(ids(&list(&net, "alice", &wallpapers).await), vec![card.clone()]);
    assert_eq!(held(all.clone()).await, json!([picture]));
    let worth = thread("worth").await;
    assert_eq!(ids(&list(&net, "alice", &worth).await), vec![quote.clone()]);
    assert_eq!(held(all.clone()).await, json!([article, picture, unused]));

    // Gone from the lists, nothing is held; a saved card holds its picture again.
    net.rpc("alice", "threads.remove_item", json!({ "id": worth, "obj_id": quote })).await;
    assert_eq!(held(all.clone()).await, json!([picture]));
    net.rpc("alice", "threads.delete", json!({ "id": wallpapers })).await;
    assert_eq!(held(all.clone()).await, json!([]));
    net.rpc("alice", "interact.bookmark", json!({ "objId": card, "on": true })).await;
    assert_eq!(held(all).await, json!([picture]));
}

/// SR8, K4: a correction takes the place of the earlier version in every list (no duplicate,
/// marked corrected), and relations and event memberships move to the new version.
#[tokio::test(flavor = "multi_thread")]
async fn a_correction_replaces_in_place() {
    let net = Net::new_zones_with_agents(&["lin"], &[], &[], &[], &[], &[("lin", "jarvis")]).await;
    let lin = net.n("lin");
    let created = net.rpc("lin", "threads.create", json!({ "query": "chips", "rule": { "when": { "keywords_any": ["chip"] } } })).await;
    let thread = created["thread"]["id"].as_str().unwrap().to_string();
    let v1 = capture(&net, "jarvis", "lin", "New chip export rules", "v1", None).await["obj_id"].as_str().unwrap().to_string();
    let other = capture(&net, "jarvis", "lin", "Chip makers react", "o1", None).await["obj_id"].as_str().unwrap().to_string();
    net.rpc("lin", "admin.run", json!({ "task": "selection" })).await;
    assert_eq!(ids(&list(&net, "lin", &thread).await).len(), 2);
    net.rpc("jarvis", "relations.put", json!({ "home": "lin", "relations": [{ "a": other, "b": v1, "kind": "follow_up", "why": "reactions" }] })).await;
    let event = net.rpc("jarvis", "events.put", json!({ "home": "lin", "events": [{ "title": "Chip export rules", "summary": "s", "members": [{ "obj_id": v1, "adds": "the rules" }, { "obj_id": other, "adds": "reactions" }] }] })).await;
    let event_id = event["events"][0]["id"].as_str().unwrap().to_string();
    assert!(event_id.starts_with("e-"));

    let put = capture(&net, "jarvis", "lin", "New chip export rules (updated)", "v2", Some(&v1)).await;
    assert_eq!((put["state"].as_str(), put["replaced"].as_str()), (Some("replaced"), Some(v1.as_str())));
    let v2 = put["obj_id"].as_str().unwrap().to_string();
    net.rpc("lin", "admin.run", json!({ "task": "selection" })).await;
    let page = list(&net, "lin", &thread).await;
    let got = ids(&page);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got.contains(&v2) && !got.contains(&v1));
    assert_eq!(page["meta"][&v2]["corrected_from"], v1);
    let relations = lin.station.relations(&v2).await.unwrap();
    assert!(relations.iter().any(|r| r.a == other && r.b == v2 && r.kind == "follow_up"), "{relations:?}");
    assert!(relations.iter().any(|r| r.a == v2 && r.b == event_id && r.kind == "in_event"), "{relations:?}");
    assert!(lin.station.relations(&v1).await.unwrap().is_empty());
    let events = lin.station.events(0, 10).await.unwrap();
    let members: Vec<&str> = events[0].members.iter().map(|m| m.obj_id.as_str()).collect();
    assert!(members.contains(&v2.as_str()) && !members.contains(&v1.as_str()), "{members:?}");
    let selection: String = lin.station.db.call(move |c| Ok(c.query_row("SELECT selection || '/' || reason FROM candidates WHERE obj_id=?1 AND owner=?2", [v1.as_str(), c.owner], |r| r.get(0))?)).await.unwrap();
    assert_eq!(selection, "dropped/replaced");
}

/// SR8, K9: verdicts count for one rule revision; changing the rule's conditions raises `rev`
/// and the object is scanned again.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_revision_voids_old_verdicts() {
    let net = Net::new_zones_with_agents(&["lin"], &[], &[], &[], &[], &[("lin", "jarvis")]).await;
    let created = net.rpc("lin", "threads.create", json!({ "query": "chips", "rule": { "when": { "keywords_any": ["chip"] }, "scan": { "criterion": "export rules for chips" } } })).await;
    assert_eq!(created["backfilled"], 0);
    let (thread, rule) = (created["thread"]["id"].as_str().unwrap().to_string(), created["rule"].clone());
    let hit = capture(&net, "jarvis", "lin", "New chip export rules", "s1", None).await["obj_id"].as_str().unwrap().to_string();
    let miss = capture(&net, "jarvis", "lin", "A chip shop opens", "s2", None).await["obj_id"].as_str().unwrap().to_string();
    net.rpc("lin", "admin.run", json!({ "task": "selection" })).await;
    assert!(ids(&list(&net, "lin", &thread).await).is_empty(), "a scan rule waits for the verdict");
    let test = net.rpc("lin", "rules.test", json!({ "rule": rule })).await;
    assert_eq!((test["total"].as_u64(), test["need_scan"].as_u64()), (Some(2), Some(2)), "{test}");
    let thread_view = net.rpc("jarvis", "threads.get", json!({ "home": "lin", "id": thread })).await;
    assert_eq!((thread_view["counts"]["pending_scan"].as_u64(), thread_view["keyword_only"].as_bool()), (Some(2), Some(false)), "{thread_view}");

    let pending = net.rpc("jarvis", "scan.pending", json!({ "home": "lin", "limit": 30 })).await;
    assert_eq!(pending["pending"], 2, "{pending}");
    assert_eq!(pending["rules"][0]["rev"], 1);
    assert!(pending["items"].as_array().unwrap().iter().all(|i| i["rules"] == json!([rule["id"]]) && i["relate"] == true));
    let verdicts = json!([
        { "rule_id": rule["id"], "rev": 1, "obj_id": hit, "hit": true, "why": "about the export rules" },
        { "rule_id": rule["id"], "rev": 1, "obj_id": miss, "hit": false, "why": "a shop" },
        { "rule_id": rule["id"], "rev": 7, "obj_id": miss, "hit": true },
    ]);
    let put = net.rpc("jarvis", "scan.put", json!({ "home": "lin", "verdicts": verdicts, "seen": [hit, miss] })).await;
    assert_eq!((put["written"].as_u64(), put["admitted"].as_u64()), (Some(2), Some(1)), "{put}");
    let page = list(&net, "lin", &thread).await;
    assert_eq!(ids(&page), vec![hit.clone()]);
    assert_eq!(page["meta"][&hit]["why"], "about the export rules");
    assert_eq!(net.rpc("jarvis", "scan.pending", json!({ "home": "lin" })).await["pending"], 0);

    // A new criterion: rev 2, the old verdicts are void, both wait again (the admitted one stays).
    let mut changed = rule.clone();
    changed["scan"]["criterion"] = json!("chip export rules and sanctions");
    let stored = net.rpc("jarvis", "rules.put", json!({ "home": "lin", "rule": changed })).await;
    assert_eq!((stored["rule"]["rev"].as_u64(), stored["rule"]["by"].as_str()), (Some(2), Some("agent")));
    let pending = net.rpc("jarvis", "scan.pending", json!({ "home": "lin" })).await;
    assert_eq!(pending["pending"], 1, "the listed one is not asked again: {pending}");
    assert_eq!(pending["rules"][0]["rev"], 2);
    assert_eq!(pending["items"][0]["obj_id"], miss);
    let old = net.rpc("jarvis", "scan.put", json!({ "home": "lin", "verdicts": [{ "rule_id": rule["id"], "rev": 1, "obj_id": miss, "hit": true }] })).await;
    assert_eq!(old["written"], 0, "a verdict for the old revision is ignored");
    assert_eq!(ids(&list(&net, "lin", &thread).await), vec![hit]);
    // Same conditions again: the revision stays.
    assert_eq!(net.rpc("lin", "rules.put", json!({ "rule": stored["rule"] })).await["rule"]["rev"], 2);
}

/// The wizard without a model: keywords from the sentence, a preset topic from the
/// recommendation list, and the preview is `rules.test` of the draft. Writes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn the_wizard_drafts_without_a_model() {
    let net = Net::new(&["alice"], &[]).await;
    capture(&net, "alice", "alice", "Palo Alto bikes sale", "w1", None).await;
    let draft = net.rpc("alice", "threads.draft", json!({ "query": "second-hand bikes near Palo Alto" })).await;
    assert_eq!(draft["model"], false);
    assert_eq!(draft["keywords"], json!(["second", "hand", "bikes", "palo", "alto"]));
    assert_eq!(draft["criterion"], Value::Null, "no Agent: keywords only");
    assert_eq!(draft["preview"]["total"], 1, "{draft}");
    let preset = net.rpc("alice", "threads.draft", json!({ "topic": "japan", "lang": "zh-CN" })).await;
    assert_eq!(preset["name"], "日本新闻");
    assert!(preset["keywords"].as_array().unwrap().contains(&json!("東京")));
    assert_eq!(preset["sources"], json!([]), "a recommended source the owner does not have is no condition");
    let did = net.n("alice").did.clone();
    net.rpc("alice", "capture.put", json!({ "object": shell(&did, "Tokyo rail", "w2", None), "spider": spider("news-yahoo-co-jp", "00000000000000a2") })).await;
    let preset = net.rpc("alice", "threads.draft", json!({ "topic": "japan", "lang": "zh-CN" })).await;
    assert_eq!(preset["sources"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect::<Vec<_>>(), vec![json!("news-yahoo-co-jp")]);
    assert!(net.rpc("alice", "threads.recommended", json!({})).await["topics"].as_array().unwrap().len() >= 2);
    assert_eq!(net.rpc("alice", "threads.list", json!({})).await["threads"], json!([]));
}

fn morning(cron: &str) -> Value {
    json!({ "mode": "issue", "template": "morning", "kind": "reading", "schedule": { "cron": cron, "timezone": "America/Los_Angeles" }, "prefs": "  Mostly the games, less gossip  " })
}

/// C3: an Agent drafts and creates a Thread for its owner and hands it to the Goal; the owner
/// replaces or stops the setting; the Goal's write-backs merge in and cannot revive a stopped one.
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_is_followed_up_by_the_agent() {
    let net = Net::new_zones_with_agents(&["lin"], &[], &[], &[], &[], &[("lin", "jarvis")]).await;
    let draft = net.rpc("jarvis", "threads.draft", json!({ "home": "lin", "query": "Dodgers games and Ohtani" })).await;
    assert_eq!(draft["model"], false);
    let created = net.rpc("jarvis", "threads.create", json!({ "home": "lin", "query": draft["query"], "rule": { "when": { "keywords_any": draft["keywords"] } } })).await;
    assert_eq!((created["rule"]["by"].as_str(), created["thread"]["follow"].clone()), (Some("agent"), Value::Null));
    let id = created["thread"]["id"].as_str().unwrap().to_string();

    let set = net.rpc("jarvis", "threads.set_follow", json!({ "home": "lin", "id": id, "follow": morning("0 7 * * *") })).await;
    let follow = set["thread"]["follow"].clone();
    let since = follow["since"].as_i64().unwrap();
    assert!(since > 0, "{follow}");
    assert_eq!(follow["prefs"], "Mostly the games, less gossip");
    assert!(follow.get("paper").is_none() && follow.get("last").is_none(), "{follow}");
    assert_eq!(net.rpc("lin", "threads.get", json!({ "id": id })).await["thread"]["follow"], follow);
    assert_eq!(net.rpc("jarvis", "threads.list", json!({ "home": "lin" })).await["threads"][0]["follow"], follow);

    // The Goal writes back where the pictorial is, then the latest issue; each merges in.
    let paper = json!({ "workspace_id": "ws-paper-reading", "folder": "/surfaces/dodgers/" });
    let patched = net.rpc("jarvis", "threads.set_follow", json!({ "home": "lin", "id": id, "patch": { "paper": paper } })).await;
    assert_eq!(patched["thread"]["follow"]["paper"], paper);
    let last = json!({ "at": 1764000000000_i64, "key": "2026-11-30-0700", "canvas_id": "c-0a1b", "url": "https://lin.example.zone/aiws/paper-reading/dodgers-2026-11-30?id=c-0a1b", "title": "Dodgers, Nov 30" });
    let patched = net.rpc("jarvis", "threads.set_follow", json!({ "home": "lin", "id": id, "patch": { "last": last } })).await;
    let follow = patched["thread"]["follow"].clone();
    assert_eq!((follow["paper"].clone(), follow["last"].clone(), follow["template"].as_str(), follow["since"].as_i64()), (paper.clone(), last.clone(), Some("morning"), Some(since)));

    // The owner changes the time: the whole setting is replaced, `since` stays (a given one is ignored).
    let mut changed = follow.clone();
    changed["schedule"]["cron"] = json!("30 6 * * 1-5");
    changed["since"] = json!(1);
    let replaced = net.rpc("lin", "threads.set_follow", json!({ "id": id, "follow": changed })).await["thread"]["follow"].clone();
    assert_eq!((replaced["schedule"]["cron"].as_str(), replaced["since"].as_i64(), replaced["last"].clone()), (Some("30 6 * * 1-5"), Some(since), last.clone()));

    // Shapes that are refused.
    let refused = |e: Result<Value, String>| e.unwrap_err();
    let living_with_schedule = json!({ "mode": "living", "template": "season", "kind": "reading", "schedule": { "cron": "0 7 * * *", "timezone": "UTC" } });
    for (follow, why) in [
        (json!({ "mode": "issue", "template": "morning", "kind": "reading" }), "issue needs a schedule"),
        (living_with_schedule, "living has no schedule"),
        (morning("0 7 * * MON"), "schedule.cron"),
        (json!({ "mode": "issue", "template": "morning", "kind": "reading", "schedule": { "cron": "0 7 * * *", "timezone": "Pacific Time" } }), "schedule.timezone"),
        (json!({ "mode": "living", "template": "season", "kind": "reading", "prefs": "x".repeat(501) }), "prefs"),
        (json!({ "mode": "living", "template": "my season", "kind": "reading" }), "template"),
        (json!({ "mode": "living", "template": "season", "kind": "news" }), "parameter follow"),
        (json!({ "mode": "living", "template": "season", "kind": "reading", "every": "day" }), "parameter follow"),
        (json!({ "mode": "living", "template": "season", "kind": "reading", "last": { "at": 1, "key": "k", "canvas_id": "c", "url": "ftp://x" } }), "last.url"),
    ] {
        let e = refused(net.try_rpc("jarvis", "threads.set_follow", json!({ "home": "lin", "id": id, "follow": follow })).await);
        assert!(e.starts_with("bad_request") && e.contains(why), "{why}: {e}");
    }
    let e = refused(net.try_rpc("jarvis", "threads.set_follow", json!({ "home": "lin", "id": id, "patch": {} })).await);
    assert!(e.contains("give paper or last"), "{e}");
    let e = refused(net.try_rpc("jarvis", "threads.set_follow", json!({ "home": "lin", "id": id, "patch": { "paper": { "workspace_id": "", "folder": "/x" } } })).await);
    assert!(e.contains("follow.paper"), "{e}");
    let e = refused(net.try_rpc("jarvis", "threads.set_follow", json!({ "home": "lin", "id": id })).await);
    assert!(e.contains("give follow"), "{e}");
    let e = refused(net.try_rpc("jarvis", "threads.set_follow", json!({ "home": "lin", "id": "th-nope", "follow": null })).await);
    assert!(e.starts_with("not_found") && e.contains("homestation.threads.notFound"), "{e}");
    assert_eq!(net.rpc("lin", "threads.get", json!({ "id": id })).await["thread"]["follow"]["schedule"]["cron"], "30 6 * * 1-5", "a refused call changes nothing");

    // The owner stops: the Goal's late write-back is refused and does not revive it.
    assert_eq!(net.rpc("lin", "threads.set_follow", json!({ "id": id, "follow": null })).await["thread"]["follow"], Value::Null);
    let e = refused(net.try_rpc("jarvis", "threads.set_follow", json!({ "home": "lin", "id": id, "patch": { "last": last } })).await);
    assert!(e.starts_with("conflict") && e.contains("homestation.threads.notFollowed"), "{e}");
    assert_eq!(net.rpc("lin", "threads.get", json!({ "id": id })).await["thread"]["follow"], Value::Null);
    // Following again starts afresh.
    let again = net.rpc("lin", "threads.set_follow", json!({ "id": id, "follow": { "mode": "living", "template": "season", "kind": "reading" } })).await["thread"]["follow"].clone();
    assert!(again["since"].as_i64().unwrap() >= since && again.get("paper").is_none() && again.get("schedule").is_none(), "{again}");

    // Still closed to Agents: the Thread's own settings and deleting it.
    for (method, params) in [("threads.update", json!({ "home": "lin", "id": id, "name": "x" })), ("threads.delete", json!({ "home": "lin", "id": id })), ("threads.remove_item", json!({ "home": "lin", "id": id, "obj_id": "x" }))] {
        let e = refused(net.try_rpc("jarvis", method, params).await);
        assert!(e.contains("homestation.agentNotAllowed") && e.contains(method), "{e}");
    }
}

/// C3: what no reading list holds, found by words; a `topic:<id>` tag from `capture.put` puts it in
/// the Thread whose rule asks for that tag; `reading.list` tells when each item joined and was opened.
#[tokio::test(flavor = "multi_thread")]
async fn the_inbox_is_searched_and_topic_tags_fill_the_thread() {
    let net = Net::new_zones_with_agents(&["lin"], &[], &[], &[], &[], &[("lin", "jarvis")]).await;
    let lin = net.n("lin");
    let pause = || tokio::time::sleep(std::time::Duration::from_millis(5));
    let signs = capture(&net, "jarvis", "lin", "Ohtani signs again", "i1", None).await["obj_id"].as_str().unwrap().to_string();
    pause().await;
    let rain = capture(&net, "jarvis", "lin", "Rain in Tokyo", "i2", None).await["obj_id"].as_str().unwrap().to_string();
    pause().await;
    let talk = capture(&net, "jarvis", "lin", "Ohtani interview in Tokyo", "i3", None).await["obj_id"].as_str().unwrap().to_string();

    let found = |v: &Value| v["items"].as_array().unwrap().iter().map(|i| i["obj_id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let ohtani = net.rpc("jarvis", "inbox.search", json!({ "home": "lin", "query": "OHTANI" })).await;
    assert_eq!(found(&ohtani), vec![talk.clone(), signs.clone()], "newest first: {ohtani}");
    let item = &ohtani["items"][0];
    assert_eq!((item["title"].as_str(), item["source"].as_str(), item["source_title"].as_str(), item["url"].as_str()), (Some("Ohtani interview in Tokyo"), Some("news-x"), Some("news-x news"), Some("https://news.example/i3")));
    assert!(item["summary"].as_str().unwrap().contains("the details") && item["at"].as_i64().is_some() && item["published_at"].as_i64().is_some() && item["tags"].is_array(), "{item}");
    assert_eq!(found(&net.rpc("jarvis", "inbox.search", json!({ "home": "lin", "query": "ohtani tokyo" })).await), vec![talk.clone()], "every word");
    assert_eq!(found(&net.rpc("lin", "inbox.search", json!({ "limit": 1 })).await), vec![talk.clone()]);
    let since = ohtani["items"][0]["at"].as_i64().unwrap();
    assert_eq!(found(&net.rpc("jarvis", "inbox.search", json!({ "home": "lin", "since": since })).await), vec![talk.clone()]);

    // The Goal's Topic rule: its own finds carry `topic:<thread id>`.
    let created = net.rpc("jarvis", "threads.create", json!({ "home": "lin", "query": "Rain", "rule": { "when": { "keywords_any": ["rain"] } } })).await;
    let thread = created["thread"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["backfilled"], 1);
    assert_eq!(found(&net.rpc("jarvis", "inbox.search", json!({ "home": "lin" })).await), vec![talk.clone(), signs.clone()], "what a list holds is no longer in the Inbox");
    let tag = format!("topic:{thread}");
    let rule = net.rpc("jarvis", "rules.put", json!({ "home": "lin", "rule": { "list": thread, "when": { "tags_any": [tag] } } })).await;
    assert_eq!(rule["backfilled"], 0);
    let mut object = shell(&lin.did, "A forecast page found by a search", "i4", None);
    object["tags"] = json!([tag]);
    let found_one = net.rpc("jarvis", "capture.put", json!({ "home": "lin", "object": object, "spider": spider("_found", "00000000000000f4") })).await["obj_id"].as_str().unwrap().to_string();
    net.rpc("lin", "admin.run", json!({ "task": "selection" })).await;
    let page = list(&net, "lin", &thread).await;
    let mut got = ids(&page);
    got.sort();
    let mut want = vec![rain.clone(), found_one.clone()];
    want.sort();
    assert_eq!(got, want);
    assert_eq!((page["meta"][&found_one]["why"].as_str(), page["meta"][&found_one]["rule"].clone()), (Some(tag.as_str()), rule["rule"]["id"].clone()));

    // When each item joined the list, and when the owner opened it.
    let joined = page["meta"][&rain]["admitted_at"].as_i64().unwrap();
    assert!(page["meta"][&rain].get("opened_at").is_none(), "{page}");
    let opened = net.rpc("lin", "reading.opened", json!({ "obj_id": rain })).await["opened_at"].as_i64().unwrap();
    assert_eq!(net.rpc("lin", "reading.opened", json!({ "obj_id": rain })).await["opened_at"].as_i64(), Some(opened), "the first time stays");
    assert_eq!(net.rpc("lin", "reading.opened", json!({ "obj_id": "cyfeed:unknown" })).await["opened_at"], Value::Null);
    let page = net.rpc("jarvis", "reading.list", json!({ "home": "lin", "list": thread, "limit": 50 })).await;
    assert_eq!((page["meta"][&rain]["admitted_at"].as_i64(), page["meta"][&rain]["opened_at"].as_i64()), (Some(joined), Some(opened)));
    let later = page["meta"][&found_one]["admitted_at"].as_i64().unwrap();
    let newer = net.rpc("jarvis", "reading.list", json!({ "home": "lin", "list": thread, "since": later, "limit": 50 })).await;
    assert!(ids(&newer).contains(&found_one) && (later > joined) == !ids(&newer).contains(&rain), "{newer}");
    assert_eq!(ids(&net.rpc("lin", "reading.list", json!({ "list": thread, "since": later + 60_000 })).await), Vec::<String>::new());
    assert!(net.try_rpc("jarvis", "reading.opened", json!({ "home": "lin", "obj_id": rain })).await.unwrap_err().contains("homestation.agentNotAllowed"));
}

/// BK3: everything one source brought in, wherever it is now (the Inbox, the default Feed, a
/// Thread), newest arrival first and paged; a corrected version replaces the earlier one; other
/// sources stay out; only the owner asks.
#[tokio::test(flavor = "multi_thread")]
async fn a_source_lists_everything_it_brought_in() {
    let net = Net::new_zones_with_agents(&["lin"], &[], &[], &[], &[], &[("lin", "jarvis")]).await;
    let lin = net.n("lin");
    let pause = || tokio::time::sleep(std::time::Duration::from_millis(5));
    let id = |v: Value| v["obj_id"].as_str().unwrap().to_string();
    let signs = id(capture(&net, "jarvis", "lin", "Ohtani signs again", "s1", None).await);
    pause().await;
    let rain = id(capture(&net, "jarvis", "lin", "Rain in Tokyo", "s2", None).await);
    pause().await;
    let talk = id(capture(&net, "jarvis", "lin", "Ohtani interview", "s3", None).await);
    pause().await;
    let elsewhere = id(net.rpc("jarvis", "capture.put", json!({ "home": "lin", "object": shell(&lin.did, "A blog post", "b1", None), "spider": spider("blog-y", "00000000000000b1") })).await);
    pause().await;
    let thread = net.rpc("lin", "threads.create", json!({ "query": "Rain", "name": "Weather", "rule": { "when": { "keywords_any": ["rain"] } } })).await["thread"]["id"].as_str().unwrap().to_string();
    net.rpc("lin", "rules.put", json!({ "rule": { "list": "feed", "when": { "keywords_any": ["interview"] } } })).await;
    let fixed = id(capture(&net, "jarvis", "lin", "Ohtani signs again (corrected)", "s4", Some(&signs)).await);

    let items = |page: &Value| page["items"].as_array().unwrap().iter().map(|i| i["obj_id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let news = json!({ "kind": "spider", "id": "news-x" });
    let first = net.rpc("lin", "sources.items", json!({ "source": news, "limit": 2 })).await;
    assert_eq!(items(&first), vec![fixed.clone(), talk.clone()], "newest first, the replaced version gone: {first}");
    assert_eq!((first["total"].as_i64(), first["source"].clone()), (Some(3), json!({ "kind": "spider", "id": "news-x", "title": "news-x news" })));
    assert_eq!(first["items"][0]["lists"], json!([]), "only in the Inbox");
    assert_eq!(first["items"][1]["lists"], json!([{ "id": "feed" }]));
    assert!(first["items"][0]["at"].as_i64().unwrap() > first["items"][1]["at"].as_i64().unwrap());
    let cards: Vec<&str> = first["cards"].as_array().unwrap().iter().map(|c| c["item"]["objId"].as_str().unwrap()).collect();
    assert_eq!(cards, vec![fixed.as_str(), talk.as_str()]);
    let cursor = first["nextCursor"].as_str().unwrap().to_string();
    let second = net.rpc("lin", "sources.items", json!({ "source": news, "cursor": cursor, "limit": 2 })).await;
    assert_eq!(items(&second), vec![rain.clone()]);
    assert_eq!(second["items"][0]["lists"], json!([{ "id": thread, "name": "Weather" }]));
    assert_eq!(second["nextCursor"], Value::Null);
    assert_eq!(items(&net.rpc("lin", "sources.items", json!({ "source": news })).await), vec![fixed, talk, rain]);

    let blog = net.rpc("lin", "sources.items", json!({ "source": { "kind": "spider", "id": "blog-y" } })).await;
    assert_eq!((items(&blog), blog["source"]["title"].as_str()), (vec![elsewhere], Some("blog-y news")));
    let none = net.rpc("lin", "sources.items", json!({ "source": { "kind": "spider", "id": "nothing-here" } })).await;
    assert_eq!((none["items"].clone(), none["total"].as_i64(), none["source"]["title"].clone()), (json!([]), Some(0), Value::Null));
    assert_eq!(net.rpc("lin", "sources.items", json!({ "source": { "kind": "homestation", "id": "news-x" } })).await["total"], 0, "a Spider id is not a HomeStation source");

    let refused = |e: Result<Value, String>| e.unwrap_err();
    let e = refused(net.try_rpc("lin", "sources.items", json!({ "source": { "kind": "rss", "id": "news-x" } })).await);
    assert!(e.starts_with("bad_request") && e.contains("homestation.sources.kind"), "{e}");
    let e = refused(net.try_rpc("lin", "sources.items", json!({ "source": news, "cursor": "later" })).await);
    assert!(e.contains("homestation.sources.cursor"), "{e}");
    let e = refused(net.try_rpc("jarvis", "sources.items", json!({ "home": "lin", "source": news })).await);
    assert!(e.contains("homestation.agentNotAllowed"), "{e}");
}
