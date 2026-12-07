mod common;
use common::*;
use homestation::audience::{AudienceSpec, Reader};
use homestation::protocol::{EntryNamespace, OBJ_TYPE_FEED};
use homestation::publish::{EntryKind, NewVersion};
use serde_json::{json, Value};

async fn legacy_post(node: &Node, key: &str, audience: AudienceSpec) -> homestation::publish::Published {
    let entry = node.station.own_entry(EntryNamespace::Feed, key).replacen("https://", "cyfs://", 1);
    node.station.publish_version(NewVersion {
        entry: entry.clone(), kind: EntryKind::Post, audience: Some(audience), target: None,
        category: None, obj_type: OBJ_TYPE_FEED,
        claims: json!({"kind":"post","publisher":node.did,"iat":homestation::now_s(),"entry":entry,
            "content":{"type":"text","text":"historical post"}}),
    }).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn pre_release_cyfs_entries_are_not_found_at_their_https_path() {
    let net = Net::new(&["alice", "bob"], &[]).await;
    let alice = net.n("alice");
    let post = legacy_post(alice, "legacy", AudienceSpec::Public).await;
    assert!(alice.station.read_entry_head(&Reader::Owner, &post.entry).await.unwrap().is_some());
    let https = post.entry.replacen("cyfs://", "https://", 1);
    assert!(alice.station.read_entry_head(&Reader::Anonymous, &https).await.unwrap().is_none());
    assert_eq!(net.get(&format!("{}/feed/@/legacy", alice.home), None).await.0, 404);
    assert!(alice.station.resolve_remote_entry(&https).await.unwrap().is_none());
    assert!(net.n("bob").station.resolve_remote_entry(&https).await.unwrap().is_none());
}

#[test]
fn production_legacy_claims_remain_structurally_valid_without_rewriting() {
    let Ok(path) = std::env::var("HS_LEGACY_DB") else { return };
    let db = rusqlite::Connection::open_with_flags(path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut stmt = db.prepare("SELECT obj_id,obj_type,body FROM objects").unwrap();
    let rows = stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).unwrap();
    let mut checked=0;
    for row in rows {
        let (id,kind,body)=row.unwrap();
        let v:Value=serde_json::from_str(&body).unwrap();
        if !v.get("entry").and_then(Value::as_str).is_some_and(|e|e.starts_with("cyfs://")){continue}
        match kind.as_str() {
            "cyfeed"=>homestation::protocol::validate_feed_object(&serde_json::from_value(v.clone()).unwrap()).unwrap(),
            "cyfhead"=>homestation::protocol::validate_head(&serde_json::from_value(v.clone()).unwrap()).unwrap(),
            "cyfollow"=>homestation::protocol::validate_follow(&serde_json::from_value(v.clone()).unwrap()).unwrap(),
            _=>continue,
        }
        assert_eq!(homestation::protocol::obj_id_of(&kind,&v).unwrap().0,id);
        checked+=1;
    }
    assert!(checked>2000,"expected the captured legacy dataset, got {checked}");
    eprintln!("validated {checked} unchanged legacy object IDs");
}
