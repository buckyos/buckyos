//! The Spider's captures in the Inbox, reading rules, AI Threads and the Inbox scan
//! (spider-garden TODO §3.6–§3.8, contracts K3–K9): Agents acting for their owner, Thread rules
//! that leave the default Feed alone, corrections in place, verdicts per rule revision.

mod common;

use common::*;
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
