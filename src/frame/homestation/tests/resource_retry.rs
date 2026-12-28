//! Candidates whose resources cannot be fetched (#948): what is already bound stays as it is,
//! the next try waits longer each time and leaves the admission batch to the others, and the
//! candidate is admitted once its source answers again.

mod common;

use buckyos_api::bucket_client::{Binding, ListRequest};
use buckyos_api::{HOMESTATION_BUCKET_FOLLOWING, HOMESTATION_BUCKET_FOLLOWING_ENTRIES};
use common::*;
use homestation::contacts::{CachedContacts, StaticContacts};
use homestation::{Station, StationConfig};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;

async fn friends(net: &Net, a: &str, b: &str) {
    net.n(a).add_contact(net.n(b), true, &[]);
    net.n(b).add_contact(net.n(a), true, &[]);
    net.rpc(a, "admin.run", json!({ "task": "friends" })).await;
    net.rpc(b, "admin.run", json!({ "task": "friends" })).await;
    net.deliver_all().await;
}

async fn run(net: &Net, name: &str, task: &str) {
    net.rpc(name, "admin.run", json!({ "task": task })).await;
}

/// A public post with a picture; its ObjId, the picture's and the entry.
async fn photo_post(net: &Net, name: &str, n: u8) -> (String, String, String) {
    let file = format!("p{n}.png");
    let (photo, _) = net.n(name).station.store_file(&format!("uploads/{n}/{file}"), &file, "image/png", vec![n; 2048], json!({ "width": 4, "height": 3 })).await.unwrap();
    let post = publish(net, name, &format!("img{n}"), json!({
        "text": format!("photo {n}"), "link": null, "audience": public(),
        "attachments": [{ "id": "a", "kind": "image", "name": file, "status": "uploaded", "object": photo }]
    }))
    .await;
    (post["objId"].as_str().unwrap().to_string(), photo, post["entry"].as_str().unwrap().to_string())
}

/// The bindings of what `station` prepared, by key, in both buckets.
async fn prepared(station: &Station, prefix: &str) -> Vec<Binding> {
    let client = station.store.buckets().await.unwrap();
    let mut out = Vec::new();
    for bucket in [HOMESTATION_BUCKET_FOLLOWING_ENTRIES, HOMESTATION_BUCKET_FOLLOWING] {
        let req = ListRequest { prefix: prefix.into(), ..Default::default() };
        out.extend(client.list_objects(&station.bucket(bucket).unwrap(), &req).await.unwrap().items);
    }
    out
}

fn keys(bindings: &[Binding]) -> Vec<&str> {
    bindings.iter().map(|b| b.key.as_str()).collect()
}

/// What another `put` would have changed.
fn written(bindings: &[Binding]) -> Vec<(String, u64, i64, i64)> {
    bindings.iter().map(|b| (b.key.clone(), b.version, b.created_at, b.origin.as_ref().unwrap().collected_at)).collect()
}

/// (`selection`, `reason`) of a candidate; an admitted one's reason is its recommendation.
async fn candidate(station: &Station, obj_id: &str) -> (String, String) {
    let id = obj_id.to_string();
    station
        .db
        .call(move |c| Ok(c.query_row("SELECT selection, COALESCE(reason, '') FROM candidates WHERE obj_id=?1 AND owner=?2", [&id, c.owner], |r| Ok((r.get(0)?, r.get(1)?)))?))
        .await
        .unwrap()
}

async fn only_candidate_of(station: &Station, publisher: &Node) -> String {
    let did = publisher.did.clone();
    let mut found = station
        .db
        .call(move |c| {
            let mut stmt = c.prepare("SELECT obj_id FROM candidates WHERE publisher=?1 AND owner=?2")?;
            let ids = stmt.query_map([&did, c.owner], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(ids)
        })
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    found.remove(0)
}

async fn assert_unavailable(station: &Station, obj_id: &str) {
    assert_eq!(candidate(station, obj_id).await, ("not_selected".to_string(), "resources_unavailable".to_string()));
}

/// The same user's station over the same data as after a service restart, with its own first wait.
fn restarted(node: &Node, resource_retry: Duration) -> Arc<Station> {
    let old = &node.station;
    let contacts = StaticContacts(Mutex::new(node.contacts.0.lock().unwrap().clone()));
    Station::new(
        StationConfig { resource_retry, ..old.cfg.clone() },
        old.db.clone(),
        old.signer.clone(),
        old.directory.clone(),
        old.cross_zone.clone(),
        CachedContacts::new(Box::new(contacts), Duration::ZERO),
        old.store.clone(),
        None,
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn failing_again_rebinds_nothing() {
    let net = Net::new(&["alice", "bob", "carol"], &[]).await;
    let (alice, bob, carol) = (net.n("alice"), net.n("bob"), net.n("carol"));
    friends(&net, "alice", "carol").await;
    friends(&net, "carol", "bob").await;
    let (post, photo, _) = photo_post(&net, "alice", 1).await;
    net.deliver_all().await;
    run(&net, "carol", "pull").await;
    run(&net, "carol", "selection").await;
    net.rpc("carol", "interact.repost", json!({ "objId": post, "on": true })).await;
    net.deliver_all().await;
    run(&net, "bob", "pull").await;
    // Bob holds the repost and the post in it; the picture has to come from Alice or Carol.
    let repost = only_candidate_of(&bob.station, carol).await;
    alice.stop();
    carol.stop();

    // No wait: every pass tries again.
    let station = restarted(bob, Duration::ZERO);
    station.run_selection().await.unwrap();
    assert_unavailable(&station, &repost).await;
    let first = prepared(&station, &repost).await;
    assert_eq!(keys(&first), [repost.clone(), format!("{repost}/{post}"), format!("{repost}/{photo}")]);
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(5)).await;
        station.run_selection().await.unwrap();
        assert_unavailable(&station, &repost).await;
        assert_eq!(written(&prepared(&station, &repost).await), written(&first));
    }
    // A restart tries again and rebinds nothing either.
    let station = restarted(bob, Duration::ZERO);
    station.run_selection().await.unwrap();
    assert_eq!(written(&prepared(&station, &repost).await), written(&first));

    // Released meanwhile by something else: bound again, not taken for still bound.
    let client = station.store.buckets().await.unwrap();
    client.delete(&station.bucket(HOMESTATION_BUCKET_FOLLOWING_ENTRIES).unwrap(), &repost, None).await.unwrap();
    station.run_selection().await.unwrap();
    let again = prepared(&station, &repost).await;
    assert_eq!(keys(&again), keys(&first));
    assert!(again[0].version > first[0].version);
    assert_eq!(written(&again)[1..], written(&first)[1..]);

    // The source is back: the pass goes on from there, and the first collection time stays.
    alice.start().await;
    station.run_selection().await.unwrap();
    assert_eq!(candidate(&station, &repost).await.0, "admitted");
    assert_eq!(written(&prepared(&station, &repost).await), written(&again));
    let (status, body, _) = net.get(&format!("{}/objects/{photo}/content?access={}", bob.home, bob.token), None).await;
    assert_eq!((status, body.len()), (200, 2048));
}

/// Reachable again without anything telling so: a waiting candidate is not tried before its
/// time. A restart forgets the wait: one more try at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_candidate_waits_and_a_restart_tries_once_more() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    let (alice, bob) = (net.n("alice"), net.n("bob"));
    friends(&net, "alice", "bob").await;
    let (post, ..) = photo_post(&net, "alice", 1).await;
    net.deliver_all().await;
    run(&net, "bob", "pull").await;
    alice.stop();
    let station = restarted(bob, Duration::from_secs(600));
    station.run_selection().await.unwrap();
    assert_unavailable(&station, &post).await;
    let versions = station.versions();
    alice.start().await;
    assert_eq!(station.run_selection().await.unwrap(), 0);
    assert_unavailable(&station, &post).await;
    assert_eq!(station.versions(), versions, "a waiting candidate is no change for the page");

    assert_eq!(restarted(bob, Duration::from_secs(600)).run_selection().await.unwrap(), 1);
    assert_eq!(candidate(&station, &post).await.0, "admitted");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_candidate_is_tried_again_after_the_wait() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    let (alice, bob) = (net.n("alice"), net.n("bob"));
    friends(&net, "alice", "bob").await;
    let (post, ..) = photo_post(&net, "alice", 1).await;
    net.deliver_all().await;
    run(&net, "bob", "pull").await;
    alice.stop();
    let station = restarted(bob, Duration::from_millis(300));
    station.run_selection().await.unwrap();
    assert_unavailable(&station, &post).await;
    alice.start().await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(station.run_selection().await.unwrap(), 1);
    assert_eq!(candidate(&station, &post).await.0, "admitted");
}

/// The wait ends early when the source is heard of again or the owner asks for the resources.
#[tokio::test(flavor = "multi_thread")]
async fn a_returning_source_ends_the_wait() {
    for how in ["pull", "push", "owner"] {
        let net = Net::new(&["alice", "bob"], &[]).await;
        let (alice, bob) = (net.n("alice"), net.n("bob"));
        friends(&net, "alice", "bob").await;
        let (post, ..) = photo_post(&net, "alice", 1).await;
        net.deliver_all().await;
        run(&net, "bob", "pull").await;
        alice.stop();
        run(&net, "bob", "selection").await;
        run(&net, "bob", "pull").await;
        run(&net, "bob", "selection").await;
        assert_unavailable(&bob.station, &post).await;

        alice.start().await;
        match how {
            "pull" => run(&net, "bob", "pull").await,
            "push" => {
                publish(&net, "alice", "back", text_input("back again", public())).await;
                net.deliver_all().await;
            }
            _ => assert_eq!(net.rpc("bob", "item.retry_resources", json!({ "objId": post })).await, "local"),
        }
        run(&net, "bob", "selection").await;
        assert_eq!(candidate(&bob.station, &post).await.0, "admitted", "{how}");
    }
}

/// A repost waits for the picture of the post in it, which that post's publisher has.
#[tokio::test(flavor = "multi_thread")]
async fn a_returning_publisher_ends_the_wait_of_reposts() {
    let net = Net::new(&["alice", "bob", "carol"], &[]).await;
    let (alice, bob, carol) = (net.n("alice"), net.n("bob"), net.n("carol"));
    friends(&net, "alice", "carol").await;
    friends(&net, "carol", "bob").await;
    let (post, ..) = photo_post(&net, "alice", 1).await;
    net.deliver_all().await;
    run(&net, "carol", "pull").await;
    run(&net, "carol", "selection").await;
    net.rpc("carol", "interact.repost", json!({ "objId": post, "on": true })).await;
    net.deliver_all().await;
    run(&net, "bob", "pull").await;
    alice.stop();
    carol.stop();
    run(&net, "bob", "selection").await;
    let repost = only_candidate_of(&bob.station, carol).await;
    assert_unavailable(&bob.station, &repost).await;

    alice.start().await;
    alice.add_contact(bob, true, &[]);
    bob.add_contact(alice, true, &[]);
    publish(&net, "alice", "back", text_input("back again", public())).await;
    run(&net, "bob", "friends").await;
    run(&net, "bob", "pull").await;
    run(&net, "bob", "selection").await;
    assert_eq!(candidate(&bob.station, &repost).await.0, "admitted");
}

/// Carol keeps posting while the picture in her repost is out of reach: each post has it tried
/// again, and the tries that fail do not push back the next regular one.
#[tokio::test(flavor = "multi_thread")]
async fn a_posting_source_does_not_lengthen_the_wait() {
    let net = Net::new(&["alice", "bob", "carol"], &[]).await;
    let (alice, bob, carol) = (net.n("alice"), net.n("bob"), net.n("carol"));
    friends(&net, "alice", "carol").await;
    friends(&net, "carol", "bob").await;
    let (post, ..) = photo_post(&net, "alice", 1).await;
    net.deliver_all().await;
    alice.stop();
    // Carol has the post, not its picture.
    net.rpc("carol", "interact.repost", json!({ "objId": post, "on": true })).await;
    net.deliver_all().await;
    run(&net, "bob", "pull").await;
    let repost = only_candidate_of(&bob.station, carol).await;

    let station = restarted(bob, Duration::from_secs(1));
    station.run_selection().await.unwrap();
    assert_unavailable(&station, &repost).await;
    for n in 0..7 {
        publish(&net, "carol", &format!("more{n}"), text_input(&format!("more {n}"), public())).await;
        station.pull_all().await.unwrap();
        station.run_selection().await.unwrap();
        assert_unavailable(&station, &repost).await;
    }

    // Counted as failures, those tries would have made the wait two minutes.
    alice.start().await;
    let admitted = async {
        while candidate(&station, &repost).await.0 != "admitted" {
            tokio::time::sleep(Duration::from_millis(200)).await;
            station.run_selection().await.unwrap();
        }
    };
    tokio::time::timeout(Duration::from_secs(60), admitted).await.expect("tried again when it was due");
}

/// Candidates that cannot be prepared take the batch once, not in every pass.
#[tokio::test(flavor = "multi_thread")]
async fn failing_candidates_leave_the_batch_to_others() {
    let net = Net::new(&["alice", "bob", "carol"], &[]).await;
    let (alice, bob, carol) = (net.n("alice"), net.n("bob"), net.n("carol"));
    friends(&net, "alice", "bob").await;
    for n in 0..bob.station.cfg.admission_batch {
        photo_post(&net, "alice", n as u8).await;
    }
    // Followed, not a friend: it scores below Alice's posts.
    let text = publish(&net, "carol", "t", text_input("nothing to fetch", public())).await["objId"].as_str().unwrap().to_string();
    let found = net.rpc("bob", "sources.resolve", json!({ "kind": "follow", "text": carol.did })).await;
    net.rpc("bob", "sources.follow", json!({ "resolution": found })).await;
    net.deliver_all().await;
    run(&net, "bob", "pull").await;
    alice.stop();
    run(&net, "bob", "selection").await;
    assert_eq!(candidate(&bob.station, &text).await, ("not_selected".to_string(), "batch_full".to_string()));
    run(&net, "bob", "selection").await;
    assert_eq!(candidate(&bob.station, &text).await.0, "admitted");
}

/// While a candidate waits, its author edits one post and withdraws another: the new version is
/// prepared under its own key, the withdrawn one is released and stays released.
#[tokio::test(flavor = "multi_thread")]
async fn new_versions_and_withdrawals_while_waiting() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    let (alice, bob) = (net.n("alice"), net.n("bob"));
    friends(&net, "alice", "bob").await;
    let (edited, _, edited_entry) = photo_post(&net, "alice", 1).await;
    let (withdrawn, _, withdrawn_entry) = photo_post(&net, "alice", 2).await;
    net.deliver_all().await;
    run(&net, "bob", "pull").await;
    alice.stop();
    run(&net, "bob", "selection").await;
    assert_unavailable(&bob.station, &edited).await;
    assert_unavailable(&bob.station, &withdrawn).await;
    let first = prepared(&bob.station, &edited).await;
    assert_eq!((first.len(), prepared(&bob.station, &withdrawn).await.len()), (2, 2));

    alice.start().await;
    let version = net.rpc("alice", "entry.edit", json!({ "entry": edited_entry, "text": "photo 1, edited" })).await;
    let version = version.as_str().unwrap().to_string();
    net.rpc("alice", "entry.withdraw", json!({ "entry": withdrawn_entry })).await;
    net.deliver_all().await;
    run(&net, "bob", "pull").await;
    run(&net, "bob", "selection").await;
    run(&net, "bob", "selection").await;
    assert_eq!(candidate(&bob.station, &version).await.0, "admitted");
    assert_eq!(prepared(&bob.station, &version).await[0].key, version);
    assert_eq!(written(&prepared(&bob.station, &edited).await), written(&first), "the version already held is not written again");
    assert_eq!(candidate(&bob.station, &withdrawn).await, ("dropped".to_string(), "withdrawn".to_string()));
    assert!(prepared(&bob.station, &withdrawn).await.is_empty());
}
