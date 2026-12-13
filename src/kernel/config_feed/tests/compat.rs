mod common;

use std::collections::BTreeSet;
use std::path::Path;

use common::*;
use config_feed::publish::{build_folder, sign_folder, update_lock, LAYOUT_FILE};
use config_feed::*;
use jsonwebtoken::EncodingKey;
use serde_json::{json, Value};

const FIXED_DID: &str = "did:web:golden.example";
const FIXED_KID: &str = "did:web:golden.example#feed-1";

/// What the code before compatibility versions signed for the same input.
const GOLDEN_SNAPSHOT: &str = "eyJhbGciOiJFZERTQSIsImtpZCI6ImRpZDp3ZWI6Z29sZGVuLmV4YW1wbGUjZmVlZC0xIn0.eyJjaGFubmVsIjoic3RhYmxlIiwiZXhwIjoxODAyNTkyMDAwLCJpYXQiOjE4MDAwMDAwMDAsIml0ZW1zIjpbeyJpYXQiOjE3OTk5OTI4MDAsImlkIjoib3BlbmFpIiwia2luZCI6Im1vZGVsX2RyaXZlciIsIm9ial9pZCI6ImNmZ2l0ZW06MGY3ZTZjMTZmYzRlNzdiNzBkZjFlODVmN2U0ODRlZjFhYzdhMzVkM2I0ODE4YzhhMzY3MjNiM2E1OWM2ZTg3MiIsInBhdGgiOiJpdGVtcy8wZjdlNmMxNmZjNGU3N2I3MGRmMWU4NWY3ZTQ4NGVmMWFjN2EzNWQzYjQ4MThjOGEzNjcyM2IzYTU5YzZlODcyLmpzb24iLCJzY2hlbWFfdmVyc2lvbiI6MX0seyJpYXQiOjE3OTk5OTY0MDAsImlkIjoib3BlbmFpIiwia2luZCI6InByb3ZpZGVyX3ByaWNpbmciLCJvYmpfaWQiOiJjZmdpdGVtOjBiMDdkYmYyMzZmOTU1MTY1MjU5OTUzYmY1MTA2MzU4NTMxM2RmMmM2OTljNGMxNzZiNzc3ZDJkMjU4OTZlZWYiLCJwYXRoIjoiaXRlbXMvMGIwN2RiZjIzNmY5NTUxNjUyNTk5NTNiZjUxMDYzNTg1MzEzZGYyYzY5OWM0YzE3NmI3NzdkMmQyNTg5NmVlZi5qc29uIiwic2NoZW1hX3ZlcnNpb24iOjJ9XSwibmFtZXNwYWNlIjoiYWljYyIsInB1Ymxpc2hlciI6ImRpZDp3ZWI6Z29sZGVuLmV4YW1wbGUifQ.xhW_sFgLu0DHO0bntUh92jLl3NYzZTT2sYpDX6Yc0BH836XhGIX-kpeLoX9YDuAQDDEcJd8ObBuo2OYkuUBuCA";
const GOLDEN_SNAPSHOT_OBJ_ID: &str = "mntgoztfmvsdvxcsikvzeqdva6asuul2jvazr3szk3bvhvspq3bq35ez2jnwogfr";
const GOLDEN_FOLDER_SNAPSHOT: &str = "eyJhbGciOiJFZERTQSIsImtpZCI6ImRpZDp3ZWI6Z29sZGVuLmV4YW1wbGUjZmVlZC0xIn0.eyJjaGFubmVsIjoic3RhYmxlIiwiZXhwIjoxODAyNTkyMDAwLCJpYXQiOjE4MDAwMDAwMDAsIml0ZW1zIjpbeyJpYXQiOjE3OTk5OTY0MDAsImlkIjoib3BlbmFpIiwia2luZCI6Im1vZGVsX2RyaXZlciIsIm9ial9pZCI6ImNmZ2l0ZW06YjQzMmM0MTY3OTlhNDY2OWE0NmYyMmZhYTAxODQzZmM5YzhjZDg3YTJiOWI4MmI1Y2IzMTllNTU2NTcyZDg5NCIsInBhdGgiOiJpdGVtcy9iNDMyYzQxNjc5OWE0NjY5YTQ2ZjIyZmFhMDE4NDNmYzljOGNkODdhMmI5YjgyYjVjYjMxOWU1NTY1NzJkODk0Lmpzb24iLCJzY2hlbWFfdmVyc2lvbiI6MX1dLCJuYW1lc3BhY2UiOiJhaWNjIiwicHVibGlzaGVyIjoiZGlkOndlYjpnb2xkZW4uZXhhbXBsZSJ9.rGltKXASYKAY2A9F27t-LfbWaVsFB2vdV_2DdnFumN6otqtgb5548y3ac4i8TpkM_tGTN2hJrUs0izLUuUVUCw";
const GOLDEN_UNSIGNED: &str = r#"{
  "namespace": "aicc",
  "channel": "stable",
  "items": [
    {
      "kind": "model_driver",
      "id": "openai",
      "obj_id": "cfgitem:b432c416799a4669a46f22faa01843fc9c8cd87a2b9b82b5cb319e556572d894",
      "path": "items/b432c416799a4669a46f22faa01843fc9c8cd87a2b9b82b5cb319e556572d894.json",
      "iat": 1799996400,
      "schema_version": 1
    }
  ]
}
"#;

/// A PKCS#8 Ed25519 key whose seed is the bytes 1..=32.
fn fixed_key() -> EncodingKey {
    let mut der = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend(1u8..=32);
    EncodingKey::from_ed_der(&der)
}

fn layout(compat_version: Option<u32>) -> String {
    let mut value = json!({
        "namespace": "aicc",
        "kinds": [{"kind": "model_driver", "dir": "models", "id_field": "model_driver_id", "suffix": ".model.json"}]
    });
    if let Some(version) = compat_version {
        value["compat_version"] = json!(version);
    }
    value.to_string()
}

fn source_dir(compat_version: Option<u32>, models: &[(&str, Value)], locked_at: u64) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(LAYOUT_FILE), layout(compat_version)).unwrap();
    std::fs::create_dir_all(dir.path().join("models")).unwrap();
    for (id, extra) in models {
        let mut content = json!({"schema_version": 1, "model_driver_id": id});
        content.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        std::fs::write(
            dir.path().join(format!("models/{id}.model.json")),
            serde_json::to_vec(&content).unwrap(),
        )
        .unwrap();
    }
    update_lock(dir.path(), locked_at).unwrap();
    dir
}

fn rejected_reason(outcome: &SourceOutcome) -> String {
    match outcome {
        SourceOutcome::Rejected { reason, .. } => reason.clone(),
        other => panic!("expected rejection, got {other:?}"),
    }
}

fn dir_names(path: &Path) -> BTreeSet<String> {
    std::fs::read_dir(path)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect()
}

#[test]
fn compat_version_1_signs_the_bytes_it_always_signed() {
    let items = vec![
        item("model_driver", "openai", T0 - 7200, json!({"models": ["gpt-a", "gpt-b"]})),
        item_v("provider_pricing", "openai", T0 - 3600, 2, json!({"prices": {"gpt-a": 1.5}})),
    ];
    let claims = build_snapshot(FIXED_DID, NS, "stable", T0, T0 + 30 * 86400, &items).unwrap();
    assert_eq!(sign_snapshot(&claims, &fixed_key(), FIXED_KID).unwrap(), GOLDEN_SNAPSHOT);
    assert_eq!(format!("{}", claims.obj_id().unwrap()), GOLDEN_SNAPSHOT_OBJ_ID);
    let keys: BTreeSet<String> = serde_json::to_value(&claims)
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        keys,
        ["channel", "exp", "iat", "items", "namespace", "publisher"]
            .into_iter()
            .map(String::from)
            .collect()
    );
    assert_eq!(claims.clone().with_compat_version(1), claims);

    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join(LAYOUT_FILE), layout(None)).unwrap();
    std::fs::create_dir_all(source.path().join("models")).unwrap();
    std::fs::write(
        source.path().join("models/openai.model.json"),
        r#"{"schema_version":1,"model_driver_id":"openai","models":["gpt-cloud"]}"#,
    )
    .unwrap();
    update_lock(source.path(), T0 - 3600).unwrap();
    let out = tempfile::tempdir().unwrap();
    let report = build_folder(source.path(), "stable", out.path()).unwrap();
    assert_eq!(report.compat_version, 1);
    let unsigned = out.path().join("aicc/stable/snapshot.unsigned.json");
    assert_eq!(report.unsigned_snapshot, unsigned);
    assert_eq!(std::fs::read_to_string(&unsigned).unwrap(), GOLDEN_UNSIGNED);
    sign_folder(out.path(), "aicc", "stable", 1, &fixed_key(), FIXED_KID, FIXED_DID, 30, T0).unwrap();
    assert_eq!(
        std::fs::read_to_string(out.path().join("aicc/stable/snapshot.jwt")).unwrap(),
        GOLDEN_FOLDER_SNAPSHOT
    );
}

#[tokio::test]
async fn compat_version_1_keeps_its_address_and_directory() {
    let p = TestKey::new("did:web:publisher.example");
    let env = Env::new(Vec::new());
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let feed = env.open().await;
    let cloud = item("model_driver", "openai", 200, json!({"v": "cloud"}));
    env.fetcher.publish(SRC_A, "stable", &p.sign("stable", T0 - 10, &[cloud.clone()]), &[cloud.clone()]);

    let report = feed.check_now().await.unwrap();
    assert!(matches!(outcome(&report, 0), SourceOutcome::Accepted { .. }), "{report:?}");
    assert_eq!(
        env.fetcher.requests(),
        vec![
            format!("{SRC_A}/aicc/stable/snapshot.jwt"),
            format!("{SRC_A}/aicc/{}", item_path(&cloud.obj_id)),
        ]
    );
    assert_eq!(feed.status().await.compat_version, 1);
    assert_eq!(dir_names(&env.dir.path().join("config_feed")), BTreeSet::from(["aicc".to_string()]));
    assert!(env.dir.path().join("config_feed/aicc/merged/state.json").is_file());
}

#[tokio::test]
async fn compat_version_2_asks_for_the_versioned_snapshot_and_shares_items() {
    let p = TestKey::new("did:web:publisher.example");
    let mut env = Env::new(Vec::new());
    env.compat_version = 2;
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let feed = env.open().await;
    let cloud = item("model_driver", "openai", 200, json!({"v": "cloud-v2"}));
    let jwt = p.sign_claims(p.claims("stable", T0 - 10, &[cloud.clone()]).with_compat_version(2));
    env.fetcher.publish_stream(SRC_A, 2, "stable", &jwt, &[cloud.clone()]);

    let report = feed.check_now().await.unwrap();
    assert!(matches!(outcome(&report, 0), SourceOutcome::Accepted { new_items: 1, .. }), "{report:?}");
    assert_eq!(
        env.fetcher.requests(),
        vec![
            format!("{SRC_A}/aicc/v2/stable/snapshot.jwt"),
            format!("{SRC_A}/aicc/{}", item_path(&cloud.obj_id)),
        ]
    );
    assert_eq!(selected_id(&feed.current(), "model_driver", "openai"), Some(cloud.obj_id.clone()));
    assert_eq!(feed.status().await.compat_version, 2);
    assert_eq!(dir_names(&env.dir.path().join("config_feed")), BTreeSet::from(["aicc.v2".to_string()]));
    assert!(env.feed_root().join("publishers").join(did_file_name(&p.did)).join("snapshot.jwt").is_file());
}

#[tokio::test]
async fn a_source_without_the_stream_reports_not_published() {
    let p = TestKey::new("did:web:publisher.example");
    let mut env = Env::new(vec![item("model_driver", "openai", 100, json!({"v": "pre"}))]);
    env.compat_version = 2;
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let feed = env.open().await;
    let v1 = item("model_driver", "openai", 200, json!({"v": "cloud-v1"}));
    env.fetcher.publish(SRC_A, "stable", &p.sign("stable", T0 - 10, &[v1.clone()]), &[v1]);

    let report = feed.check_now().await.unwrap();
    assert!(matches!(outcome(&report, 0), SourceOutcome::NotPublished), "{report:?}");
    assert_eq!(feed.current().get("model_driver", "openai").unwrap().origin, ItemOrigin::Preinstalled);
}

#[tokio::test]
async fn a_snapshot_of_another_compat_version_is_rejected() {
    let p = TestKey::new("did:web:publisher.example");
    let cloud = item("model_driver", "openai", 200, json!({"v": "cloud"}));
    let plain = p.sign("stable", T0 - 10, &[cloud.clone()]);
    let v2 = p.sign_claims(p.claims("stable", T0 - 10, &[cloud.clone()]).with_compat_version(2));
    let v3 = p.sign_claims(p.claims("stable", T0 - 10, &[cloud.clone()]).with_compat_version(3));

    let mut env = Env::new(Vec::new());
    env.compat_version = 2;
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let feed = env.open().await;
    for (jwt, found) in [(&plain, 1), (&v3, 3)] {
        env.fetcher.publish_stream(SRC_A, 2, "stable", jwt, &[cloud.clone()]);
        let report = feed.check_now().await.unwrap();
        let reason = rejected_reason(outcome(&report, 0));
        assert!(reason.contains(&format!("compat version {found}, expected 2")), "{reason}");
        assert!(feed.current().items.is_empty());
    }

    let env = Env::new(Vec::new());
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let feed = env.open().await;
    env.fetcher.publish(SRC_A, "stable", &v2, &[cloud.clone()]);
    let report = feed.check_now().await.unwrap();
    let reason = rejected_reason(outcome(&report, 0));
    assert!(reason.contains("compat version 2, expected 1"), "{reason}");
    assert!(feed.current().items.is_empty());
}

#[test]
fn compat_version_1_has_a_single_spelling() {
    let p = TestKey::new("did:web:publisher.example");
    let table = TrustTable::new(vec![p.entry(100)]);
    let cloud = item("model_driver", "openai", 200, json!({"v": "cloud"}));
    let claims = p.claims("stable", T0 - 10, &[cloud]);
    assert!(verify_snapshot(&p.sign_claims(claims.clone()), &table, NS, Some("stable"), 1, T0).is_ok());

    for spelled in [json!(1), json!(0), Value::Null, json!("2")] {
        let mut value = serde_json::to_value(&claims).unwrap();
        value["compat"] = spelled.clone();
        let jwt = ndn_lib::named_obj_to_jwt(&value, &p.enc, Some(p.kid.clone())).unwrap();
        for expected in [1, 2] {
            let rejection = verify_snapshot(&jwt, &table, NS, Some("stable"), expected, T0).unwrap_err();
            assert_eq!(rejection.publisher.as_deref(), Some(p.did.as_str()), "{spelled}: {rejection}");
        }
        assert!(decode_snapshot_unverified(&jwt).is_err(), "{spelled}");
    }
    for bad in [0, 1] {
        let mut wrong = claims.clone();
        wrong.compat = Some(bad);
        assert!(sign_snapshot(&wrong, &p.enc, &p.kid).is_err());
    }
    assert!(serde_json::from_value::<UnsignedSnapshot>(
        json!({"namespace": "aicc", "channel": "stable", "items": [], "compat": null})
    )
    .is_err());
}

#[tokio::test]
async fn each_compat_version_keeps_its_own_cache_and_high_water_mark() {
    let p = TestKey::new("did:web:publisher.example");
    let mut env = Env::new(Vec::new());
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let v1_item = item("model_driver", "openai", 200, json!({"v": "cloud-v1"}));
    let v2_item = item("model_driver", "openai", 150, json!({"v": "cloud-v2"}));

    let feed = env.open().await;
    env.fetcher.publish(SRC_A, "stable", &p.sign("stable", T0 - 10, &[v1_item.clone()]), &[v1_item.clone()]);
    let report = feed.check_now().await.unwrap();
    assert!(matches!(outcome(&report, 0), SourceOutcome::Accepted { .. }), "{report:?}");
    feed.shutdown().await;

    // The version 2 stream was signed before the snapshot version 1 accepted.
    env.compat_version = 2;
    let feed = env.open().await;
    assert!(feed.current().items.is_empty());
    let older = p.sign_claims(p.claims("stable", T0 - 500, &[v2_item.clone()]).with_compat_version(2));
    env.fetcher.publish_stream(SRC_A, 2, "stable", &older, &[v2_item.clone()]);
    let report = feed.check_now().await.unwrap();
    assert!(matches!(outcome(&report, 0), SourceOutcome::Accepted { .. }), "{report:?}");
    assert_eq!(selected_id(&feed.current(), "model_driver", "openai"), Some(v2_item.obj_id.clone()));
    feed.shutdown().await;

    env.compat_version = 1;
    env.fetcher.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let feed = env.open().await;
    assert_eq!(feed.status().await.startup, StartupMode::SavedState);
    assert_eq!(selected_id(&feed.current(), "model_driver", "openai"), Some(v1_item.obj_id.clone()));
    env.fetcher.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    env.fetcher.publish(SRC_A, "stable", &p.sign("stable", T0 - 20, &[v1_item.clone()]), &[v1_item.clone()]);
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("rollback"));
    feed.shutdown().await;

    env.compat_version = 2;
    env.fetcher.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let feed = env.open().await;
    assert_eq!(feed.status().await.startup, StartupMode::SavedState);
    assert_eq!(selected_id(&feed.current(), "model_driver", "openai"), Some(v2_item.obj_id.clone()));
    feed.shutdown().await;

    let root = env.dir.path().join("config_feed");
    std::fs::create_dir_all(root.join("aicc.v02")).unwrap();
    std::fs::create_dir_all(root.join("aicc-other.v2")).unwrap();
    std::fs::create_dir_all(root.join("aicc.v1")).unwrap();
    let versions: Vec<(String, Option<u32>)> = dir_names(&root)
        .into_iter()
        .map(|name| (name.clone(), store_dir_compat_version(&name, NS)))
        .collect();
    assert_eq!(
        versions,
        vec![
            ("aicc".to_string(), Some(1)),
            ("aicc-other.v2".to_string(), None),
            ("aicc.v02".to_string(), None),
            ("aicc.v1".to_string(), None),
            ("aicc.v2".to_string(), Some(2)),
        ]
    );
    check_store(&root.join("aicc")).unwrap();
    check_store(&root.join("aicc.v2")).unwrap();
}

#[test]
fn two_compat_versions_are_built_into_one_folder() {
    let shared = ("claude", json!({"models": ["fable"]}));
    let v1 = source_dir(None, &[shared.clone(), ("openai", json!({"models": ["gpt"]}))], 1000);
    let v2 = source_dir(Some(2), &[shared, ("openai", json!({"models": ["gpt"], "new_field": true}))], 1000);
    assert_eq!(layout_compat_version(&layout(None)).unwrap(), 1);
    assert_eq!(layout_compat_version(&layout(Some(2))).unwrap(), 2);
    assert!(layout_compat_version(&layout(Some(0))).is_err());
    let plain = Layout::parse(&layout(None)).unwrap();
    assert!(serde_json::to_value(&plain).unwrap().get("compat_version").is_none());

    let out = tempfile::tempdir().unwrap();
    let first = build_folder(v1.path(), "stable", out.path()).unwrap();
    let second = build_folder(v2.path(), "stable", out.path()).unwrap();
    assert_eq!((first.compat_version, first.written), (1, 2));
    assert_eq!((second.compat_version, second.written), (2, 1));
    assert_eq!(second.unsigned_snapshot, out.path().join("aicc/v2/stable/snapshot.unsigned.json"));
    assert_eq!(dir_names(&out.path().join("aicc")), BTreeSet::from(["items".into(), "stable".into(), "v2".into()]));
    assert_eq!(dir_names(&out.path().join("aicc/items")).len(), 3);
    let unsigned: Value =
        serde_json::from_slice(&std::fs::read(&second.unsigned_snapshot).unwrap()).unwrap();
    assert_eq!(unsigned["compat"], json!(2));

    let key = TestKey::new("did:web:test.example");
    let table = TrustTable::new(vec![key.entry(100)]);
    let sign = |channel: &str, compat: u32, now: u64| {
        sign_folder(out.path(), "aicc", channel, compat, &key.enc, &key.kid, &key.did, 30, now)
    };
    assert!(sign("stable", 3, T0).is_err());
    assert_eq!(sign("stable", 1, T0).unwrap().iat, T0);
    // Each stream continues its own iat.
    let signed = sign("stable", 2, T0 - 500).unwrap();
    assert_eq!(signed.iat, T0 - 500);
    assert_eq!(signed.snapshot, out.path().join("aicc/v2/stable/snapshot.jwt"));
    let (claims, _) = decode_snapshot_unverified(&std::fs::read_to_string(&signed.snapshot).unwrap()).unwrap();
    assert_eq!(claims.compat, Some(2));

    let report = verify_folder(out.path(), &table, T0 + 1);
    assert!(report.is_ok(), "{:?}", report.errors);
    assert_eq!(
        report.snapshots.iter().map(|s| (s.compat_version, s.channel.as_str(), s.items)).collect::<Vec<_>>(),
        vec![(1, "stable", 2), (2, "stable", 2)]
    );

    for reserved in ["v2", "v1", "v0", "v10", "items"] {
        let err = build_folder(v1.path(), reserved, out.path()).unwrap_err();
        assert!(err.to_string().contains("channel cannot be"), "{err}");
        assert!(sign(reserved, 1, T0).is_err());
    }
    assert!(build_folder(v1.path(), "v2beta", tempfile::tempdir().unwrap().path()).is_ok());

    // A snapshot moved to the other version's address does not verify.
    let swapped = tempfile::tempdir().unwrap();
    for (from, to) in [("aicc/stable", "aicc/v2/stable"), ("aicc/v2/stable", "aicc/stable")] {
        std::fs::create_dir_all(swapped.path().join(to)).unwrap();
        std::fs::copy(out.path().join(from).join("snapshot.jwt"), swapped.path().join(to).join("snapshot.jwt")).unwrap();
    }
    let report = verify_folder(swapped.path(), &table, T0 + 1);
    assert!(report.snapshots.is_empty());
    assert_eq!(report.errors.len(), 2, "{:?}", report.errors);
    assert!(report.errors.iter().all(|e| e.contains("compat version")));

    // An unsigned snapshot cannot be signed as another version.
    build_folder(v2.path(), "stable", out.path()).unwrap();
    std::fs::rename(
        out.path().join("aicc/v2/stable/snapshot.unsigned.json"),
        out.path().join("aicc/stable/snapshot.unsigned.json"),
    )
    .unwrap();
    let err = sign("stable", 1, T0 + 10).unwrap_err();
    assert!(err.to_string().contains("compat version 2"), "{err}");
}
