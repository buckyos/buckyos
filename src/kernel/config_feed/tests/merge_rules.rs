mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::*;
use config_feed::*;
use serde_json::json;

fn remote(did: &str, trust: i32, items: &[FeedItem]) -> RemoteInput {
    RemoteInput {
        did: did.to_string(),
        snapshot_iat: 1,
        trust,
        entries: items
            .iter()
            .map(|i| RemoteEntry {
                entry: SnapshotEntry::for_item(i),
                item: Some(Arc::new(i.clone())),
            })
            .collect(),
    }
}

fn run(
    pre: &[FeedItem],
    remote: &[RemoteInput],
    local: &[LocalInput],
    previous: Option<&BTreeMap<ItemKey, ndn_lib::ObjId>>,
) -> Composition {
    let pre: Vec<Arc<FeedItem>> = pre.iter().cloned().map(Arc::new).collect();
    compose(
        &ComposeInput {
            preinstalled: &pre,
            remote,
            local,
            previous,
        },
        &TestConsumer::default(),
    )
}

fn pick<'a>(c: &'a Composition, id: &str) -> &'a SelectedItem {
    c.items.get(&ItemKey::new("model_driver", id)).unwrap()
}

#[test]
fn higher_trust_beats_newer() {
    let high = item("model_driver", "m", 100, json!({"v": "high"}));
    let low = item("model_driver", "m", 500, json!({"v": "low"}));
    let c = run(
        &[],
        &[
            remote("did:web:a", 100, &[high.clone()]),
            remote("did:web:b", 50, &[low]),
        ],
        &[],
        None,
    );
    let s = pick(&c, "m");
    assert_eq!(s.item.obj_id, high.obj_id);
    assert_eq!(s.trust, 100);
    assert_eq!(s.shadowed.len(), 1);
    assert_eq!(s.shadowed[0].reason, ShadowReason::LowerTrust);
}

#[test]
fn equal_trust_newer_wins() {
    let old = item("model_driver", "m", 100, json!({"v": 1}));
    let new = item("model_driver", "m", 200, json!({"v": 2}));
    let c = run(
        &[],
        &[
            remote("did:web:a", 100, &[old]),
            remote("did:web:b", 100, &[new.clone()]),
        ],
        &[],
        None,
    );
    let s = pick(&c, "m");
    assert_eq!(s.item.obj_id, new.obj_id);
    assert_eq!(s.shadowed[0].reason, ShadowReason::Older);
    assert!(c.conflicts.is_empty());
}

#[test]
fn preinstalled_compared_by_iat() {
    let pre_new = item("model_driver", "m", 300, json!({"v": "binary"}));
    let remote_old = item("model_driver", "m", 200, json!({"v": "cloud"}));
    let c = run(
        &[pre_new.clone()],
        &[remote("did:web:a", 100, &[remote_old.clone()])],
        &[],
        None,
    );
    let s = pick(&c, "m");
    assert_eq!(s.origin, ItemOrigin::Preinstalled);
    assert_eq!(s.shadowed[0].reason, ShadowReason::Older);

    let pre_old = item("model_driver", "m", 100, json!({"v": "binary"}));
    let c = run(
        &[pre_old],
        &[remote("did:web:a", 100, &[remote_old.clone()])],
        &[],
        None,
    );
    assert_eq!(pick(&c, "m").item.obj_id, remote_old.obj_id);

    let pre_tie = item("model_driver", "m", 200, json!({"v": "binary"}));
    let c = run(
        &[pre_tie],
        &[remote("did:web:a", 100, &[remote_old.clone()])],
        &[],
        None,
    );
    let s = pick(&c, "m");
    assert_eq!(s.item.obj_id, remote_old.obj_id);
    assert_eq!(s.shadowed[0].origin, ItemOrigin::Preinstalled);
    assert_eq!(s.shadowed[0].reason, ShadowReason::TieRemoteWins);
}

#[test]
fn negative_trust_never_hides_preinstalled() {
    let pre = item("model_driver", "m", 100, json!({"v": "binary"}));
    let newer = item("model_driver", "m", 900, json!({"v": "cloud"}));
    let c = run(
        &[pre.clone()],
        &[remote("did:web:buckyos.org", -1, &[newer])],
        &[],
        None,
    );
    let s = pick(&c, "m");
    assert_eq!(s.item.obj_id, pre.obj_id);
    assert_eq!(s.shadowed[0].reason, ShadowReason::NotTrusted);
}

#[test]
fn unsupported_schema_and_invalid_fall_back() {
    let pre = item("model_driver", "m", 100, json!({"v": "binary"}));
    let lower = item("model_driver", "m", 150, json!({"v": "lower publisher"}));
    let future = item_v("model_driver", "m", 500, 2, json!({"v": "schema 2"}));
    let c = run(
        &[pre.clone()],
        &[
            remote("did:web:a", 100, &[future]),
            remote("did:web:b", 50, &[lower.clone()]),
        ],
        &[],
        None,
    );
    let s = pick(&c, "m");
    assert_eq!(s.item.obj_id, lower.obj_id);
    assert!(s
        .shadowed
        .iter()
        .any(|x| x.reason == ShadowReason::UnsupportedSchema));

    let invalid = item("model_driver", "m", 500, json!({"invalid": true}));
    let c = run(
        &[pre.clone()],
        &[remote("did:web:a", 100, &[invalid])],
        &[],
        None,
    );
    let s = pick(&c, "m");
    assert_eq!(s.item.obj_id, pre.obj_id);
    assert!(matches!(s.shadowed[0].reason, ShadowReason::Invalid { .. }));

    let only_future = item_v("model_driver", "new", 500, 2, json!({}));
    let c = run(&[], &[remote("did:web:a", 100, &[only_future])], &[], None);
    assert!(c.items.is_empty());
    assert_eq!(
        c.unselected[&ItemKey::new("model_driver", "new")][0].reason,
        ShadowReason::UnsupportedSchema
    );
}

#[test]
fn missing_object_falls_back() {
    let pre = item("model_driver", "m", 100, json!({"v": "binary"}));
    let newer = item("model_driver", "m", 500, json!({"v": "cloud"}));
    let mut r = remote("did:web:a", 100, &[newer]);
    r.entries[0].item = None;
    let c = run(&[pre.clone()], &[r], &[], None);
    let s = pick(&c, "m");
    assert_eq!(s.item.obj_id, pre.obj_id);
    assert_eq!(s.shadowed[0].reason, ShadowReason::MissingObject);
}

#[test]
fn conflict_keeps_previous_else_first_did() {
    let a = item("model_driver", "m", 200, json!({"v": "a"}));
    let b = item("model_driver", "m", 200, json!({"v": "b"}));
    let remotes = [
        remote("did:web:zeta", 100, &[a.clone()]),
        remote("did:web:alpha", 100, &[b.clone()]),
    ];
    let c = run(&[], &remotes, &[], None);
    assert_eq!(
        pick(&c, "m").item.obj_id,
        b.obj_id,
        "first DID wins without history"
    );
    assert_eq!(c.conflicts.len(), 1);
    assert_eq!(c.conflicts[0].chosen, "did:web:alpha");
    assert!(!c.conflicts[0].kept_previous);

    let previous = BTreeMap::from([(ItemKey::new("model_driver", "m"), a.obj_id.clone())]);
    let c = run(&[], &remotes, &[], Some(&previous));
    let s = pick(&c, "m");
    assert_eq!(s.item.obj_id, a.obj_id, "previous selection is kept");
    assert!(c.conflicts[0].kept_previous);
    assert_eq!(s.shadowed[0].reason, ShadowReason::ConflictLost);
}

#[test]
fn identical_content_is_not_a_conflict() {
    let a = item("model_driver", "m", 200, json!({"v": "same"}));
    let c = run(
        &[],
        &[
            remote("did:web:b", 100, &[a.clone()]),
            remote("did:web:a", 100, &[a.clone()]),
        ],
        &[],
        None,
    );
    assert!(c.conflicts.is_empty());
    let s = pick(&c, "m");
    assert_eq!(
        s.origin,
        ItemOrigin::Publisher {
            did: "did:web:a".into(),
            snapshot_iat: 1
        }
    );
    assert_eq!(s.shadowed[0].reason, ShadowReason::SameContent);
}

#[test]
fn local_layers_on_top_highest_trust_level_wins() {
    let pre = item("model_driver", "m", 100, json!({"v": "binary"}));
    let cloud = item("model_driver", "m", 900, json!({"v": "cloud"}));
    let dir = item("model_driver", "m", 1, json!({"v": "local dir"}));
    let sys = item("model_driver", "m", 1, json!({"v": "system-config"}));
    let local = [
        LocalInput {
            layer_id: "local_dir".into(),
            trust_level: 900,
            items: vec![Arc::new(dir)],
        },
        LocalInput {
            layer_id: "system_config".into(),
            trust_level: 1000,
            items: vec![Arc::new(sys.clone())],
        },
    ];
    let c = run(&[pre], &[remote("did:web:a", 899, &[cloud])], &local, None);
    let s = pick(&c, "m");
    assert_eq!(s.item.obj_id, sys.obj_id);
    assert_eq!(s.trust, 1000);
    let reasons: Vec<_> = s.shadowed.iter().map(|x| x.reason.clone()).collect();
    assert!(
        reasons
            .iter()
            .filter(|r| **r == ShadowReason::LocalOverride)
            .count()
            == 2
    );
}

#[test]
fn digest_depends_only_on_selection() {
    let x = item("model_driver", "x", 1, json!({}));
    let y = item("provider_rules", "y", 1, json!({}));
    let c1 = run(&[x.clone(), y.clone()], &[], &[], None);
    let c2 = run(&[y, x], &[], &[], None);
    assert_eq!(c1.digest, c2.digest);
    assert_eq!(c1.digest.len(), 64);
}
