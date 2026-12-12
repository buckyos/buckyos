//! Publishing and reading improvements (notepads/homestation-ui-improve-todo.md): editing a post
//! with its full input and the history choice (E3, E4), drafts and scheduled publishing (P4,
//! P5), @-mentions (P10), the owner's posts in the reading list (F1), deletion on withdrawal
//! (L7), long reads as a `cydir` (P1), link preview pictures (F4), tags by dimension and the
//! post's status (F5, F7), the publishing agreement (L3).

mod common;

use axum::response::IntoResponse;
use buckyos_api::bucket_client::{Binding, ListRequest};
use buckyos_api::{HOMESTATION_BUCKET_ENTRIES, HOMESTATION_BUCKET_FOLLOWING, HOMESTATION_BUCKET_FOLLOWING_ENTRIES, HOMESTATION_BUCKET_PUBLISHED};
use common::*;
use homestation::notify::RecordingNotifier;
use homestation::Station;
use serde_json::{json, Value};
use std::sync::Arc;

async fn bound(station: &Station, bucket: &str, prefix: &str) -> Vec<Binding> {
    let req = ListRequest { prefix: prefix.into(), ..Default::default() };
    station.store.buckets().await.unwrap().list_objects(&station.bucket(bucket).unwrap(), &req).await.unwrap().items
}

async fn image(net: &Net, name: &str, file: &str, seed: u8) -> String {
    let (id, _) = net.n(name).station.store_file(&format!("uploads/{file}"), file, "image/png", vec![seed; 2048], json!({ "width": 4, "height": 3 })).await.unwrap();
    id
}

fn attachment(id: &str, kind: &str, object: &str) -> Value {
    json!({ "id": id, "kind": kind, "name": format!("{id}.png"), "status": "uploaded", "object": object })
}

fn ids(page: &Value) -> Vec<String> {
    page["objIds"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

fn card<'a>(page: &'a Value, obj_id: &str) -> &'a Value {
    page["cards"].as_array().unwrap().iter().find(|c| c["item"]["objId"] == obj_id).unwrap_or_else(|| panic!("no card {obj_id} in {page}"))
}

async fn friends(net: &Net, a: &str, b: &str) {
    net.n(a).add_contact(net.n(b), true, &[]);
    net.n(b).add_contact(net.n(a), true, &[]);
    net.rpc(a, "admin.run", json!({ "task": "friends" })).await;
    net.rpc(b, "admin.run", json!({ "task": "friends" })).await;
    net.deliver_all().await;
}

async fn read(net: &Net, name: &str) {
    net.deliver_all().await;
    net.rpc(name, "admin.run", json!({ "task": "pull" })).await;
    net.rpc(name, "admin.run", json!({ "task": "selection" })).await;
}

async fn reading(net: &Net, name: &str, filter: &str, search: &str) -> Value {
    net.rpc(name, "reading.list", json!({ "query": { "filter": filter, "topicId": null, "search": search, "showFiltered": false }, "limit": 50 })).await
}

/// E2–E5: an edit takes the full input (the content type may change), keeps the entry; with a
/// private history the replaced version is no longer provided to others, who keep what they hold.
#[tokio::test(flavor = "multi_thread")]
async fn edit_with_full_input_and_history_choice() {
    let net = Net::new(&["alice", "bob", "carol"], &[]).await;
    let (alice, bob, carol) = (net.n("alice"), net.n("bob"), net.n("carol"));
    friends(&net, "alice", "bob").await;
    let first = publish(&net, "alice", "e1", text_input("just words", public())).await;
    let (entry, v1) = (first["entry"].as_str().unwrap().to_string(), first["objId"].as_str().unwrap().to_string());
    read(&net, "bob").await;
    assert!(ids(&reading(&net, "bob", "all", "").await).contains(&v1));

    // Public history: a new image version `base_on` the first; anyone in the audience reads both.
    let photo = image(&net, "alice", "e2.png", 3).await;
    let long_text = "x".repeat(1500);
    let v2 = net
        .rpc("alice", "entry.edit", json!({ "entry": entry, "history": "public", "input": { "text": long_text, "attachments": [attachment("p", "image", &photo)], "tags": ["garden", "place:Kyoto"] } }))
        .await;
    let v2 = v2.as_str().unwrap().to_string();
    net.deliver_all().await;
    let card2 = net.rpc("alice", "item.get", json!({ "objId": v2 })).await;
    assert_eq!(card2["item"]["object"]["content"]["type"], "image");
    assert_eq!(card2["item"]["object"]["base_on"], v1);
    assert_eq!(card2["item"]["object"]["entry"], entry);
    assert_eq!(card2["item"]["entry"]["versionCount"], 2);
    let prefix = format!("feed/{}/", entry.rsplit('/').next().unwrap());
    assert_eq!(bound(&alice.station, HOMESTATION_BUCKET_PUBLISHED, &prefix).await.len(), 1, "the new attachment is bound");
    assert_eq!(bound(&alice.station, HOMESTATION_BUCKET_ENTRIES, &prefix).await.len(), 2);
    let too_long = net.try_rpc("alice", "entry.edit", json!({ "entry": entry, "input": { "text": "y".repeat(2001) } })).await.unwrap_err();
    assert!(too_long.contains("textTooLong"), "{too_long}");

    // Private history: no `base_on`, the replaced version stops being provided.
    let v3 = net.rpc("alice", "entry.edit", json!({ "entry": entry, "history": "private", "input": { "text": "rewritten" } })).await;
    let v3 = v3.as_str().unwrap().to_string();
    let card3 = net.rpc("alice", "item.get", json!({ "objId": v3 })).await;
    assert!(card3["item"]["object"]["base_on"].is_null(), "{card3}");
    assert_eq!(card3["item"]["object"]["content"]["type"], "text");
    let url = |id: &str| format!("{}/objects/{id}", alice.home);
    assert_eq!(net.get(&url(&v2), Some(net.proof("carol", "alice").await)).await.0, 404, "hidden from readers who do not hold it");
    assert_eq!(net.get(&url(&photo), Some(net.proof("carol", "alice").await)).await.0, 404, "with the files only it used");
    assert_eq!(net.get(&url(&v1), Some(net.proof("carol", "alice").await)).await.0, 200, "the earlier public history stays");
    assert_eq!(net.get(&url(&v3), Some(net.proof("carol", "alice").await)).await.0, 200);
    let entries: Vec<String> = bound(&alice.station, HOMESTATION_BUCKET_ENTRIES, &prefix).await.into_iter().map(|b| b.key).collect();
    assert!(!entries.iter().any(|k| k.ends_with(&v2)) && entries.len() == 2, "{entries:?}");
    assert!(bound(&alice.station, HOMESTATION_BUCKET_PUBLISHED, &prefix).await.is_empty());

    // The owner sees every version, the hidden one marked; the edit never deleted Bob's copies.
    let versions = net.rpc("alice", "item.versions", json!({ "objId": v3 })).await;
    let summary: Vec<(Value, Value, Value, Value)> = versions.as_array().unwrap().iter().map(|v| (v["objId"].clone(), v["version"].clone(), v["current"].clone(), v["hidden"].clone())).collect();
    assert_eq!(summary, vec![(json!(v1), json!(1), json!(false), Value::Null), (json!(v2), json!(2), json!(false), json!(true)), (json!(v3), json!(3), json!(true), Value::Null)]);
    read(&net, "bob").await;
    let bob_versions = net.rpc("bob", "item.versions", json!({ "objId": v3 })).await;
    let held: Vec<(Value, Value)> = bob_versions.as_array().unwrap().iter().map(|v| (v["objId"].clone(), v["held"].clone())).collect();
    assert_eq!(held, vec![(json!(v1), json!(true)), (json!(v2), json!(true)), (json!(v3), json!(true))], "a reader keeps the versions it holds");
    assert!(bob_versions[0]["iat"].as_u64().unwrap() > 1_000_000_000_000, "milliseconds");
    assert_eq!(net.rpc("bob", "item.get", json!({ "objId": v1 })).await["item"]["object"]["content"]["text"], "just words");

    // Carol never held v1 or v2: she sees the current one only, the chain is broken at v3.
    carol.add_contact(alice, true, &[]);
    alice.add_contact(carol, true, &[]);
    carol.station.fetch_object_from(&alice.did, &v3, homestation::ingress::Arrival::Fetch).await.unwrap();
    let carol_versions = net.rpc("carol", "item.versions", json!({ "objId": v3 })).await;
    assert_eq!(carol_versions.as_array().unwrap().len(), 1, "{carol_versions}");
    // Public history is offered to a reader that does not hold it, without keeping it.
    let v4 = net.rpc("alice", "entry.edit", json!({ "entry": entry, "history": "public", "input": { "text": "again" } })).await;
    let v4 = v4.as_str().unwrap().to_string();
    carol.station.fetch_object_from(&alice.did, &v4, homestation::ingress::Arrival::Fetch).await.unwrap();
    let carol_versions = net.rpc("carol", "item.versions", json!({ "objId": v4 })).await;
    let listed: Vec<(Value, Value)> = carol_versions.as_array().unwrap().iter().map(|v| (v["objId"].clone(), v["held"].clone())).collect();
    assert_eq!(listed, vec![(json!(v3), json!(true)), (json!(v4), json!(true))]);
    carol.station.db.call({ let v3 = v3.clone(); move |c| Ok(c.execute("DELETE FROM objects WHERE obj_id=?1 AND owner=?2", rusqlite::params![v3, c.owner])?) }).await.unwrap();
    let carol_versions = net.rpc("carol", "item.versions", json!({ "objId": v4 })).await;
    let listed: Vec<(Value, Value)> = carol_versions.as_array().unwrap().iter().map(|v| (v["objId"].clone(), v["held"].clone())).collect();
    assert_eq!(listed, vec![(json!(v3), json!(false)), (json!(v4), json!(true))], "provided by the author, not kept");
    net.deliver_all().await;

    // Comments and quotes keep the text form; a post refuses edits of other kinds.
    let comment = net.rpc("bob", "interact.comment", json!({ "objId": v4, "text": "nice" })).await;
    let edited = net.rpc("bob", "entry.edit", json!({ "entry": comment["task"]["entry"], "text": "nicer" })).await;
    assert!(edited.as_str().unwrap().starts_with("cyfeed:"));
    let refused = net.try_rpc("bob", "entry.edit", json!({ "entry": comment["task"]["entry"], "input": { "text": "x" } })).await.unwrap_err();
    assert!(refused.contains("only posts"), "{refused}");
    let _ = bob;
}

/// P4, P5: drafts live on the server with their attachments bound; a scheduled draft is
/// published by the station's own loop with its key, late ones are marked, failures stay.
#[tokio::test(flavor = "multi_thread")]
async fn drafts_and_scheduled_publishing() {
    let net = Net::new(&["alice"], &[]).await;
    let alice = net.n("alice");
    let notices = Arc::new(RecordingNotifier::default());
    alice.station.set_notifier(notices.clone());
    let photo = image(&net, "alice", "d1.png", 5).await;
    let cover = image(&net, "alice", "d1-cover.png", 6).await;

    // Incomplete drafts are fine; what they reference is bound under the draft.
    let draft = net.rpc("alice", "drafts.save", json!({ "draft": { "mode": "post", "input": { "text": "", "attachments": [attachment("a", "image", &photo)], "cover": cover, "audience": public() } } })).await;
    let id = draft["id"].as_str().unwrap().to_string();
    assert_eq!((draft["state"].as_str(), draft["mode"].as_str()), (Some("draft"), Some("post")));
    assert_eq!(draft["publishKey"], format!("draft-{id}"));
    let keys = |b: Vec<Binding>| b.into_iter().map(|b| (b.key, b.obj_id.unwrap_or_default())).collect::<Vec<_>>();
    assert_eq!(keys(bound(&alice.station, HOMESTATION_BUCKET_PUBLISHED, "drafts/").await), vec![(format!("drafts/{id}/0"), photo.clone()), (format!("drafts/{id}/1"), cover.clone())]);
    let unregistered = net.try_rpc("alice", "drafts.save", json!({ "draft": { "mode": "post", "input": { "attachments": [attachment("b", "image", "cyfile:0000000000000000000000000000000000000000000000000000000000000000")] } } })).await;
    assert!(unregistered.unwrap_err().contains("attachment_not_registered"));
    let too_long = net.try_rpc("alice", "drafts.save", json!({ "draft": { "mode": "post", "input": { "text": "x".repeat(2001) } } })).await;
    assert!(too_long.unwrap_err().contains("textTooLong"));

    // Saving again replaces the input and its bindings; scheduling needs a complete input.
    let saved = net.rpc("alice", "drafts.save", json!({ "id": id, "draft": { "mode": "post", "input": { "text": "later", "attachments": [], "audience": public() } } })).await;
    assert_eq!(saved["createdAt"], draft["createdAt"]);
    assert!(bound(&alice.station, HOMESTATION_BUCKET_PUBLISHED, "drafts/").await.is_empty());
    let incomplete = net.try_rpc("alice", "drafts.save", json!({ "id": id, "draft": { "mode": "post", "input": { "text": "" }, "scheduleAt": 1 } })).await;
    assert!(incomplete.unwrap_err().contains("draft input"), "a schedule needs an audience and content");
    assert_eq!(net.rpc("alice", "drafts.list", json!({})).await.as_array().unwrap().len(), 1);
    assert_eq!(net.rpc("alice", "drafts.get", json!({ "id": id })).await["input"]["text"], "later");
    assert!(net.rpc("alice", "drafts.get", json!({ "id": "d-missing" })).await.is_null());

    // Missed while offline: published on the next pass with the draft's key, marked late.
    let late_at = homestation::now_ms() - 120_000;
    let scheduled = net.rpc("alice", "drafts.save", json!({ "id": id, "draft": { "mode": "post", "input": { "text": "later", "attachments": [attachment("a", "image", &photo)], "audience": public() }, "scheduleAt": late_at } })).await;
    assert_eq!((scheduled["state"].as_str(), scheduled["scheduleAt"].as_i64()), (Some("scheduled"), Some(late_at)));
    assert_eq!(net.rpc("alice", "admin.run", json!({ "task": "drafts" })).await["published"], 1);
    let task = net.rpc("alice", "publish.task", json!({ "key": format!("draft-{id}") })).await;
    assert_eq!((task["stage"].as_str(), task["scheduledAt"].as_i64(), task["delayed"].as_bool()), (Some("published"), Some(late_at), Some(true)), "{task}");
    let card = net.rpc("alice", "item.get", json!({ "objId": task["objId"] })).await;
    assert!(card["item"]["createdAt"].as_i64().unwrap() >= late_at + 110_000, "iat is the actual time");
    assert!(net.rpc("alice", "drafts.list", json!({})).await.as_array().unwrap().is_empty());
    assert!(bound(&alice.station, HOMESTATION_BUCKET_PUBLISHED, "drafts/").await.is_empty());
    assert_eq!(bound(&alice.station, HOMESTATION_BUCKET_PUBLISHED, "feed/").await.len(), 1, "the post binds the attachment itself");

    // Publish now, then a failing scheduled one: the draft stays failed and the user is told.
    let now_draft = net.rpc("alice", "drafts.save", json!({ "draft": { "mode": "article", "input": { "text": "", "attachments": [], "audience": public(), "article": { "title": "Notes", "summary": "", "markdown": "# Notes", "images": [] } } } })).await;
    let published = net.rpc("alice", "drafts.publish", json!({ "id": now_draft["id"] })).await;
    assert_eq!(published["stage"], "published");
    assert!(published["scheduledAt"].is_null());
    let failing = net.rpc("alice", "drafts.save", json!({ "draft": { "mode": "post", "input": { "text": "soon", "attachments": [], "audience": public() }, "scheduleAt": homestation::now_ms() - 1 } })).await;
    let failing_id = failing["id"].as_str().unwrap().to_string();
    let key = format!("draft:{failing_id}");
    alice
        .station
        .db
        .call(move |c| {
            let mut draft: Value = serde_json::from_str(&homestation::db::get_setting(c, &key)?.unwrap())?;
            draft["input"]["text"] = json!("");
            homestation::db::set_setting(c, &key, &draft.to_string())
        })
        .await
        .unwrap();
    assert_eq!(net.rpc("alice", "admin.run", json!({ "task": "drafts" })).await["published"], 0);
    let kept = net.rpc("alice", "drafts.get", json!({ "id": failing_id })).await;
    assert_eq!(kept["state"], "failed");
    assert!(kept["error"].as_str().unwrap().contains("empty"), "{kept}");
    let sent = notices.0.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "alice");
    assert!(sent[0].3.starts_with(&format!("draft-failed:{failing_id}:")));
    let req = notices.1.lock().unwrap()[0].clone();
    let source = req.source.unwrap();
    assert_eq!(source.event_type.as_deref(), Some("home.draft.failed"));
    assert_eq!(source.link.unwrap(), format!("/homestation?draft={failing_id}"));
    net.rpc("alice", "drafts.delete", json!({ "id": failing_id })).await;
    assert!(net.rpc("alice", "drafts.list", json!({})).await.as_array().unwrap().is_empty());
}

/// P5: the delivery loop publishes a scheduled draft when its time comes.
#[tokio::test(flavor = "multi_thread")]
async fn the_station_loop_publishes_scheduled_drafts() {
    let net = Net::new_zones(&["alice"], &[], &[], &[], &[("alice", json!({ "workers": true, "intervals_s": { "delivery": 30, "pull": 3600, "select": 3600, "comments": 3600 } }))]).await;
    let at = homestation::now_ms() + 1500;
    let draft = net.rpc("alice", "drafts.save", json!({ "draft": { "mode": "post", "input": { "text": "on time", "attachments": [], "audience": public() }, "scheduleAt": at } })).await;
    let key = draft["publishKey"].as_str().unwrap().to_string();
    let mut task = Value::Null;
    for _ in 0..80 {
        task = net.rpc("alice", "publish.task", json!({ "key": key })).await;
        if task["stage"] == "published" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(task["stage"], "published", "{task}");
    assert!(task["delayed"].is_null(), "on time: {task}");
    assert!(homestation::now_ms() >= at);
    assert!(net.rpc("alice", "drafts.list", json!({})).await.as_array().unwrap().is_empty());
}

/// P10: mentions reach the mentioned person when the audience allows it, never wider; they
/// are listed and notified once per entry, and do not enter the reading list by themselves.
#[tokio::test(flavor = "multi_thread")]
async fn mentions_are_delivered_within_the_audience_and_listed() {
    let net = Net::new(&["alice", "bob", "carol", "dave"], &[]).await;
    let (alice, carol) = (net.n("alice"), net.n("carol"));
    friends(&net, "alice", "bob").await;
    let notices = Arc::new(RecordingNotifier::default());
    carol.station.set_notifier(notices.clone());

    let mut input = text_input("hello @carol", public());
    input["mentions"] = json!([carol.did, carol.did]);
    let post = publish(&net, "alice", "m1", input).await;
    let post_id = post["objId"].as_str().unwrap().to_string();
    let card = net.rpc("alice", "item.get", json!({ "objId": post_id })).await;
    assert_eq!(card["item"]["object"]["mentions"], json!({ "dids": [carol.did] }), "distinct DIDs");
    let mut friends_only = text_input("just friends @carol", json!({ "kind": "friends" }));
    friends_only["mentions"] = json!([carol.did]);
    let hidden = publish(&net, "alice", "m2", friends_only).await;
    read(&net, "carol").await;

    let page = net.rpc("carol", "mentions.list", json!({ "limit": 10 })).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1, "a mention never widens the audience: {page}");
    assert_eq!((page["items"][0]["objId"].as_str(), page["items"][0]["from"].as_str()), (Some(post_id.as_str()), Some(alice.did.as_str())));
    assert!(page["items"][0]["at"].as_i64().unwrap() > 0);
    assert_eq!(page["cards"][0]["item"]["objId"], post_id);
    assert!(page["nextCursor"].is_null());
    assert!(!ids(&reading(&net, "carol", "all", "").await).contains(&post_id), "mentions are not the feed");
    let carol_holds_hidden = carol.station.db.call({ let id = hidden["objId"].as_str().unwrap().to_string(); move |c| homestation::objects::has_object(c, &id) }).await.unwrap();
    assert!(!carol_holds_hidden);
    assert_eq!(notices.0.lock().unwrap().len(), 1);
    assert!(notices.0.lock().unwrap()[0].1.contains("alice"));

    // An edit that keeps Carol and adds Dave notifies only Dave's side.
    let dave_notices = Arc::new(RecordingNotifier::default());
    net.n("dave").station.set_notifier(dave_notices.clone());
    let edited = net.rpc("alice", "entry.edit", json!({ "entry": post["entry"], "input": { "text": "hello @carol @dave", "mentions": [carol.did, did_of("dave")] } })).await;
    read(&net, "carol").await;
    let page = net.rpc("carol", "mentions.list", json!({})).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["objId"], edited, "the record follows the entry");
    assert_eq!(notices.0.lock().unwrap().len(), 1, "no second notice for the same entry");
    assert_eq!(net.rpc("dave", "mentions.list", json!({})).await["items"].as_array().unwrap().len(), 1);
    assert_eq!(dave_notices.0.lock().unwrap().len(), 1);

    // Comments and quotes mention too; the people around show up for the composer.
    net.rpc("bob", "interact.comment", json!({ "objId": edited, "text": "@carol look", "mentions": [carol.did] })).await;
    net.deliver_all().await;
    assert_eq!(net.rpc("carol", "mentions.list", json!({})).await["items"].as_array().unwrap().len(), 2);
    let bad = net.try_rpc("bob", "interact.quote", json!({ "objId": edited, "text": "x", "mentions": ["carol"] })).await.unwrap_err();
    assert!(bad.contains("mentions"), "{bad}");
    let boot = net.rpc("alice", "ui.bootstrap", json!({})).await;
    let people: Vec<String> = boot["recentPeople"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_string()).collect();
    assert!(people.contains(&carol.did) && people.contains(&did_of("dave")), "{people:?}");
    let carol_boot = net.rpc("carol", "ui.bootstrap", json!({})).await;
    assert!(carol_boot["recentPeople"].as_array().unwrap().contains(&json!(alice.did)));
}

/// F1: the owner's own posts, reposts and quotes are in their reading list at once, never
/// hidden by rules and not unread; comments and likes stay out.
#[tokio::test(flavor = "multi_thread")]
async fn own_posts_join_the_reading_list() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    friends(&net, "alice", "bob").await;
    let theirs = publish(&net, "bob", "b1", text_input("from bob", public())).await;
    read(&net, "alice").await;
    let mine = publish(&net, "alice", "a1", text_input("my garden", public())).await;
    let ai = publish(&net, "alice", "a2", json!({ "text": "a poem", "attachments": [], "audience": public(), "tags": ["AI生成"] })).await;
    let mine_id = mine["objId"].as_str().unwrap().to_string();
    net.rpc("alice", "interact.repost", json!({ "objId": theirs["objId"], "on": true })).await;
    net.rpc("alice", "interact.like", json!({ "objId": theirs["objId"], "on": true })).await;
    net.rpc("alice", "interact.comment", json!({ "objId": theirs["objId"], "text": "hi" })).await;

    let page = reading(&net, "alice", "all", "").await;
    let list = ids(&page);
    let ai_id = ai["objId"].as_str().unwrap().to_string();
    assert_eq!(list[1..], [ai_id, mine_id.clone(), theirs["objId"].as_str().unwrap().to_string()], "newest first, never filtered: {list:?}");
    assert_eq!(card(&page, &list[0])["item"]["object"]["comment_type"], "repost", "the repost joins, the like and the comment do not");
    assert_eq!(card(&page, &mine_id)["reading"]["reason"]["code"], "own");
    assert_eq!(card(&page, &mine_id)["reading"]["filteredBy"], json!([]));
    assert_eq!(page["hiddenByRules"], 0);
    let summary = net.rpc("alice", "reading.summary", json!({ "query": { "filter": "all" } })).await;
    assert_eq!(summary["visible"], 1, "own posts are not unread");
    assert!(!ids(&reading(&net, "alice", "following", "").await).contains(&mine_id));
    assert_eq!(ids(&reading(&net, "alice", "all", "garden").await), vec![mine_id.clone()]);
    // Paging across the merge.
    let first = net.rpc("alice", "reading.list", json!({ "query": { "filter": "all" }, "limit": 2 })).await;
    let second = net.rpc("alice", "reading.list", json!({ "query": { "filter": "all" }, "cursor": first["nextCursor"], "limit": 2 })).await;
    assert_eq!([ids(&first), ids(&second)].concat(), list);
    // A withdrawn post leaves it.
    net.rpc("alice", "entry.withdraw", json!({ "entry": mine["entry"] })).await;
    assert!(!ids(&reading(&net, "alice", "all", "").await).contains(&mine_id));
}

/// L7: when a followed entry is withdrawn its cached copies go everywhere, bookmarks keep only
/// their record and a placeholder; an edit deletes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_withdrawal_deletes_the_cached_copies() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    let (alice, bob) = (net.n("alice"), net.n("bob"));
    friends(&net, "alice", "bob").await;
    let photo = image(&net, "alice", "w1.png", 7).await;
    let post = publish(&net, "alice", "w1", json!({ "text": "soon gone", "attachments": [attachment("a", "image", &photo)], "audience": public() })).await;
    let kept = publish(&net, "alice", "w2", json!({ "text": "stays", "attachments": [attachment("b", "image", &image(&net, "alice", "w2.png", 8).await)], "audience": public() })).await;
    let (feed_id, kept_id) = (post["objId"].as_str().unwrap().to_string(), kept["objId"].as_str().unwrap().to_string());
    read(&net, "bob").await;
    net.rpc("bob", "interact.bookmark", json!({ "objId": feed_id, "on": true })).await;
    net.rpc("bob", "interact.read_later", json!({ "objId": feed_id, "on": true })).await;
    assert_eq!(bound(&bob.station, HOMESTATION_BUCKET_FOLLOWING, &format!("{feed_id}/")).await.len(), 1);

    net.rpc("alice", "entry.edit", json!({ "entry": kept["entry"], "input": { "text": "stays, edited" } })).await;
    net.rpc("alice", "entry.withdraw", json!({ "entry": post["entry"] })).await;
    net.deliver_all().await;
    assert!(bound(&bob.station, HOMESTATION_BUCKET_FOLLOWING_ENTRIES, &feed_id).await.is_empty());
    assert!(bound(&bob.station, HOMESTATION_BUCKET_FOLLOWING, &feed_id).await.is_empty());
    assert_eq!(bound(&bob.station, HOMESTATION_BUCKET_FOLLOWING_ENTRIES, &kept_id).await.len(), 1, "an edit keeps what the reader holds");
    let card = net.rpc("bob", "item.get", json!({ "objId": feed_id })).await;
    assert_eq!(card["item"]["entry"]["state"], "withdrawn");
    assert!(card["item"]["object"]["content"].is_null(), "only a placeholder stays: {card}");
    assert_eq!(card["item"]["publisher"]["did"], alice.did);
    assert!(card["item"]["media"].as_array().unwrap().is_empty());
    assert!(!bob.station.db.call({ let p = photo.clone(); move |c| homestation::objects::has_object(c, &p) }).await.unwrap());
    let saved = net.rpc("bob", "saved.list", json!({ "kind": "bookmark" })).await;
    assert_eq!((saved[0]["objId"].as_str(), saved[0]["targetState"].as_str()), (Some(feed_id.as_str()), Some("withdrawn")));
    // Preparing again brings nothing back.
    net.rpc("bob", "item.retry_resources", json!({ "objId": feed_id })).await;
    assert!(bound(&bob.station, HOMESTATION_BUCKET_FOLLOWING_ENTRIES, &feed_id).await.is_empty());
}

/// P1: a long read is one `cydir` (`index.md` + `images/<name>`) wrapped by the post; the
/// Reader gets the Markdown and the pictures, also on another node.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_read_is_a_directory_with_its_pictures() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    friends(&net, "alice", "bob").await;
    let figure = image(&net, "alice", "fig.png", 9).await;
    let cover = image(&net, "alice", "cover.png", 10).await;
    let markdown = "# Balcony\n\n![first box](images/box.png)\n\nText.";
    let post = publish(&net, "alice", "art", json!({
        "text": "", "attachments": [], "audience": public(), "cover": cover,
        "article": { "title": "Balcony garden", "summary": "Boxes", "markdown": markdown, "images": [{ "name": "box.png", "object": figure }] }
    }))
    .await;
    let id = post["objId"].as_str().unwrap().to_string();
    let card = net.rpc("alice", "item.get", json!({ "objId": id })).await;
    let object = &card["item"]["object"];
    assert!(object["wraps"].as_str().unwrap().starts_with("cydir:"), "{object}");
    assert_eq!((object["content"]["type"].as_str(), object["content"]["cover"].as_str()), (Some("article"), Some(cover.as_str())));
    for who in ["alice", "bob"] {
        if who == "bob" {
            read(&net, "bob").await;
        }
        let body = net.rpc(who, "item.wrapped_body", json!({ "objId": id })).await;
        assert_eq!(body["state"], "ready", "{who}: {body}");
        assert_eq!(body["markdown"], markdown);
        assert_eq!(body["file"]["name"], "index.md");
        assert_eq!(body["images"]["images/box.png"]["object"], figure);
        assert_eq!(body["images"]["images/box.png"]["file"]["mime"], "image/png");
    }
    let portal = net.rpc("bob", "portal.wrapped_body", json!({ "feed": "bob", "objId": id })).await;
    assert_eq!(portal["state"], "ready");
    let bad = net.try_rpc("alice", "publish.create", json!({ "key": "art2", "input": { "audience": public(), "article": { "title": "x", "markdown": "y", "images": [{ "name": "a/b.png", "object": figure }] } } })).await;
    assert!(bad.unwrap_err().contains("articleImage"));
}

async fn preview_site() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let app = axum::Router::new()
        .route(
            "/page",
            axum::routing::get(|| async {
                ([("content-type", "text/html")], r#"<html><head><meta property="og:title" content="Raised beds"><meta property="og:image" content="/cover.png"></head></html>"#).into_response()
            }),
        )
        .route(
            "/html-cover",
            axum::routing::get(|| async { ([("content-type", "text/html")], r#"<html><head><title>T</title><meta property="og:image" content="/page"></head></html>"#).into_response() }),
        )
        .route("/cover.png", axum::routing::get(|| async { ([("content-type", "image/png")], vec![1u8; 512]).into_response() }));
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    base
}

/// F4, F5, F7, L3: the page's picture comes back as a `cyfile` cover; a chosen cover wins over
/// the video's first picture; tags are limited per dimension; the status travels with the post.
#[tokio::test(flavor = "multi_thread")]
async fn covers_tags_status_and_terms() {
    let net = Net::new(&["alice"], &[]).await;
    let site = preview_site().await;
    let preview = net.rpc("alice", "publish.link_preview", json!({ "url": format!("{site}/page") })).await;
    assert_eq!(preview["title"], "Raised beds");
    let cover = preview["cover"].as_str().unwrap().to_string();
    assert!(cover.starts_with("cyfile:"));
    let not_image = net.rpc("alice", "publish.link_preview", json!({ "url": format!("{site}/html-cover") })).await;
    assert!(not_image.get("cover").is_none(), "{not_image}");
    let link = publish(&net, "alice", "l1", json!({ "text": "", "attachments": [], "audience": public(), "link": { "url": format!("{site}/page"), "title": "Raised beds", "summary": "", "cover": cover } })).await;
    let card = net.rpc("alice", "item.get", json!({ "objId": link["objId"] })).await;
    assert_eq!(card["item"]["object"]["content"]["cover"], cover);
    assert_eq!(card["item"]["cover"]["file"]["mime"], "image/png");

    let video = net.n("alice").station.store_file("uploads/v.mp4", "v.mp4", "video/mp4", vec![2u8; 1024], json!({})).await.unwrap().0;
    let first = image(&net, "alice", "first.png", 11).await;
    let chosen = image(&net, "alice", "chosen.png", 12).await;
    let clip = publish(&net, "alice", "v1", json!({
        "text": "clip", "audience": public(), "cover": chosen,
        "attachments": [attachment("v", "video", &video), attachment("i", "image", &first)],
        "tags": ["garden", "person:Ann Lee", "place:Kyoto", "place:Osaka"],
        "userStatus": { "preset": "working", "text": "  at the desk " }
    }))
    .await;
    let object = net.rpc("alice", "item.get", json!({ "objId": clip["objId"] })).await["item"]["object"].clone();
    assert_eq!(object["content"]["cover"], chosen);
    assert_eq!(object["content"]["user_status"], json!({ "preset": "working", "text": "at the desk" }));
    assert_eq!(object["tags"], json!(["garden", "person:Ann Lee", "place:Kyoto", "place:Osaka"]));
    let places = net.try_rpc("alice", "publish.create", json!({ "key": "t1", "input": { "text": "x", "audience": public(), "tags": ["place:a", "place:b", "place:c", "place:d", "place:e"] } })).await;
    assert!(places.unwrap_err().contains("tooMany.place"));
    let empty = net.try_rpc("alice", "publish.create", json!({ "key": "t2", "input": { "text": "x", "audience": public(), "tags": ["person: "] } })).await;
    assert!(empty.unwrap_err().contains("validation.tag"));
    let status = net.try_rpc("alice", "publish.create", json!({ "key": "t3", "input": { "text": "x", "audience": public(), "userStatus": { "text": "s".repeat(41) } } })).await;
    assert!(status.unwrap_err().contains("statusTooLong"));
    let unregistered = net.rpc("alice", "publish.create", json!({ "key": "t4", "input": { "text": "x", "audience": public(), "cover": "cyfile:0000000000000000000000000000000000000000000000000000000000000000" } })).await;
    assert_eq!(unregistered["stage"], "failed");
    assert!(unregistered["error"].as_str().unwrap().contains("attachment_not_registered"));

    assert!(net.rpc("alice", "ui.bootstrap", json!({})).await["settings"]["terms"].is_null());
    let viewer = net.rpc("alice", "portal.home", json!({})).await["viewer"].clone();
    assert!(viewer.get("terms").is_some_and(Value::is_null), "{viewer}");
    let accepted = net.rpc("alice", "terms.accept", json!({ "version": 1 })).await;
    assert_eq!(accepted["version"], 1);
    assert!(accepted["acceptedAt"].as_i64().unwrap() > 0);
    assert_eq!(net.rpc("alice", "ui.bootstrap", json!({})).await["settings"]["terms"], accepted);
    assert_eq!(net.rpc("alice", "portal.home", json!({})).await["viewer"]["terms"], accepted, "the portal's agreement gate");
    assert!(net.try_rpc("alice", "terms.accept", json!({ "version": 0 })).await.is_err());
}
