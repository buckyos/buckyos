//! K3b: the offline list of HomeStation's public addresses, built from a copy of a running
//! zone's database, names what the protocol links to, and an anonymous visitor gets what the
//! list expects from the running service.

mod common;

use buckyos_api::backup_checklist::{ChecklistCategory, ChecklistItem, ChecklistSource};
use common::*;
use homestation::backup_checklist::{checklist, checklist_databases};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[tokio::test]
async fn public_homes_entries_and_objects() {
    let net = Net::new(&["alice"], &[]).await;
    let node = net.n("alice");
    let p1 = publish(&net, "alice", "p1", text_input("hello world", public())).await;
    let p2 = publish(&net, "alice", "p2", text_input("hello again", public())).await;
    let f1 = publish(
        &net,
        "alice",
        "f1",
        text_input("friends only", json!({ "kind": "friends" })),
    )
    .await;
    let w1 = publish(&net, "alice", "w1", text_input("taken back", public())).await;
    net.rpc("alice", "entry.withdraw", json!({ "entry": w1["entry"] }))
        .await;

    let tmp = tempfile::tempdir().unwrap();
    let (root, copies) = (tmp.path().join("root"), tmp.path().join("copies"));
    let now = homestation::now_s();
    assert!(
        checklist(&ChecklistSource {
            root: &root,
            copies: &copies,
            zone_host: &node.zone,
            now
        })
        .unwrap()
        .is_empty(),
        "a fresh zone"
    );
    let rel = checklist_databases(&root).unwrap().remove(0);
    for ext in ["", "-wal", "-journal"] {
        let from = node.dir().join(format!("hs/homestation-main.db{ext}"));
        if from.is_file() {
            let to = copies.join(format!("{}{ext}", rel.display()));
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(&from, &to).unwrap();
        }
    }
    let items = checklist(&ChecklistSource {
        root: &root,
        copies: &copies,
        zone_host: &node.zone,
        now,
    })
    .unwrap();
    assert!(items
        .iter()
        .all(|i| i.category == ChecklistCategory::Homestation && i.expect.available));
    let urls: BTreeMap<&str, &ChecklistItem> = items.iter().map(|i| (i.url.as_str(), i)).collect();

    // the home, its feed and the zone feed, at the addresses the protocol names
    let home = homestation::protocol::HomeRef::new(&node.zone, "alice");
    for url in [
        home.base(),
        home.stream(),
        homestation::protocol::HomeRef::new(&node.zone, "~zone").stream(),
    ] {
        assert!(urls.contains_key(url.as_str()), "{url} in {items:?}");
    }
    assert_eq!(urls[home.base().as_str()].expect.json["/posts"], json!(2));
    // public entries (withdrawn ones still answer their Head), not the friends-only one
    for task in [&p1, &p2, &w1] {
        let entry = task["entry"].as_str().unwrap();
        assert!(urls.contains_key(entry), "{entry} in {items:?}");
    }
    assert!(!urls.contains_key(f1["entry"].as_str().unwrap()));

    // an anonymous visitor gets every listed address from the running zone as expected
    let origin = format!("https://{}", node.zone);
    let mut objects = 0;
    for item in &items {
        let local = item.url.replacen(&origin, &node.base, 1);
        let (status, body, _) = net.get(&local, None).await;
        assert_eq!(status, 200, "{} answered {status}: {body}", item.url);
        if !item.expect.json.is_empty() {
            let v: Value = serde_json::from_str(&body).unwrap();
            for (pointer, expected) in &item.expect.json {
                assert_eq!(
                    v.pointer(pointer),
                    Some(expected),
                    "{} {pointer} in {v}",
                    item.url
                );
            }
        }
        objects += item.url.contains("/objects/") as usize;
    }
    assert!(
        objects >= 3,
        "Heads and posts of the public entries: {items:?}"
    );
    // the withdrawn post's content is gone for visitors, so it is not listed
    let withdrawn = w1["objId"].as_str().unwrap();
    assert!(
        !urls.contains_key(format!("{}/objects/{withdrawn}", home.base()).as_str()),
        "{items:?}"
    );
    assert!(urls.contains_key(
        format!("{}/objects/{}", home.base(), p1["objId"].as_str().unwrap()).as_str()
    ));
}
