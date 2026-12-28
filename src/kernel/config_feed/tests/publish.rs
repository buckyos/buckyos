mod common;

use std::path::Path;

use common::*;
use config_feed::publish::*;
use config_feed::*;
use serde_json::json;

const LAYOUT: &str = r#"{
  "namespace": "aicc",
  "kinds": [
    {"kind": "model_driver", "dir": "models", "id_field": "model_driver_id", "suffix": ".model.json"},
    {"kind": "provider_pricing", "dir": "pricing", "id_field": "provider_profile_id", "suffix": ".pricing.json", "preinstall": false}
  ]
}"#;

fn write(dir: &Path, rel: &str, value: serde_json::Value) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

fn source_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(LAYOUT_FILE), LAYOUT).unwrap();
    write(
        dir.path(),
        "models/openai.model.json",
        json!({"schema_version": 1, "model_driver_id": "openai", "models": ["gpt"]}),
    );
    write(
        dir.path(),
        "models/claude.model.json",
        json!({"schema_version": 1, "model_driver_id": "claude", "models": ["fable"]}),
    );
    write(
        dir.path(),
        "pricing/openai.pricing.json",
        json!({"schema_version": 1, "provider_profile_id": "openai", "pricing_basis": []}),
    );
    dir
}

fn read_files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for sub in ["models", "pricing"] {
        for entry in std::fs::read_dir(dir.join(sub)).unwrap() {
            let entry = entry.unwrap();
            out.push((
                format!("{sub}/{}", entry.file_name().to_string_lossy()),
                std::fs::read(entry.path()).unwrap(),
            ));
        }
    }
    out
}

#[test]
fn lock_keeps_iat_for_unchanged_content() {
    let dir = source_dir();
    let changes = update_lock(dir.path(), 1000).unwrap();
    assert_eq!(changes.added.len(), 3);
    let first = LockFile::load(dir.path()).unwrap().unwrap();
    assert!(first.items.iter().all(|e| e.iat == 1000));
    let text = std::fs::read_to_string(dir.path().join(LOCK_FILE)).unwrap();

    assert!(update_lock(dir.path(), 2000).unwrap().is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.path().join(LOCK_FILE)).unwrap(),
        text,
        "stable"
    );

    write(
        dir.path(),
        "models/openai.model.json",
        json!({"schema_version": 1, "model_driver_id": "openai", "models": ["gpt", "gpt-mini"]}),
    );
    let changes = update_lock(dir.path(), 3000).unwrap();
    assert_eq!(
        changes.changed,
        vec![ItemKey::new("model_driver", "openai")]
    );
    let lock = LockFile::load(dir.path()).unwrap().unwrap();
    assert_eq!(lock.get("model_driver", "openai").unwrap().iat, 3000);
    assert_eq!(lock.get("model_driver", "claude").unwrap().iat, 1000);

    write(
        dir.path(),
        "models/openai.model.json",
        json!({"schema_version": 1, "model_driver_id": "openai", "models": ["gpt"]}),
    );
    update_lock(dir.path(), 3000).unwrap();
    let lock = LockFile::load(dir.path()).unwrap().unwrap();
    assert_eq!(
        lock.get("model_driver", "openai").unwrap().iat,
        3001,
        "iat strictly increases"
    );

    std::fs::remove_file(dir.path().join("models/claude.model.json")).unwrap();
    let changes = update_lock(dir.path(), 4000).unwrap();
    assert_eq!(
        changes.removed,
        vec![ItemKey::new("model_driver", "claude")]
    );
}

#[test]
fn check_lock_detects_stale_missing_and_extra() {
    let dir = source_dir();
    let problems = check_lock(dir.path()).unwrap_err();
    assert!(problems[0].contains("missing"));
    update_lock(dir.path(), 1000).unwrap();
    check_lock(dir.path()).unwrap();

    write(
        dir.path(),
        "models/openai.model.json",
        json!({"schema_version": 1, "model_driver_id": "openai", "models": ["changed"]}),
    );
    write(
        dir.path(),
        "models/new.model.json",
        json!({"schema_version": 1, "model_driver_id": "new"}),
    );
    std::fs::remove_file(dir.path().join("pricing/openai.pricing.json")).unwrap();
    let problems = check_lock(dir.path()).unwrap_err().join("\n");
    assert!(problems.contains("model_driver/openai") && problems.contains("content changed"));
    assert!(problems.contains("model_driver/new") && problems.contains("not in"));
    assert!(problems.contains("provider_pricing/openai") && problems.contains("no such file"));
}

#[test]
fn preinstalled_skips_non_preinstall_kinds_and_matches_the_folder() {
    let dir = source_dir();
    update_lock(dir.path(), 1000).unwrap();
    let files = read_files(dir.path());
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    let lock = std::fs::read_to_string(dir.path().join(LOCK_FILE)).unwrap();
    let pre = build_preinstalled(LAYOUT, &lock, &refs).unwrap();
    assert_eq!(pre.len(), 2);
    assert!(
        pre.iter().all(|i| i.header.kind == "model_driver"),
        "pricing is not preinstalled"
    );
    assert!(pre.iter().all(|i| i.header.iat == 1000));

    let feed_root = tempfile::tempdir().unwrap();
    build_folder(dir.path(), "stable", feed_root.path()).unwrap();
    for item in &pre {
        let published =
            std::fs::read(feed_root.path().join("aicc").join(item_path(&item.obj_id))).unwrap();
        assert_eq!(
            published,
            item.canonical_json().unwrap().as_bytes(),
            "byte-identical"
        );
    }

    write(
        dir.path(),
        "models/openai.model.json",
        json!({"schema_version": 1, "model_driver_id": "openai", "models": ["edited"]}),
    );
    let files = read_files(dir.path());
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    let err = build_preinstalled(LAYOUT, &lock, &refs).unwrap_err();
    assert!(err.to_string().contains("differs"));

    let unknown: Vec<(&str, &[u8])> = vec![("other/x.json", b"{}")];
    assert!(build_preinstalled(LAYOUT, &lock, &unknown).is_err());
}

#[test]
fn build_refuses_stale_lock() {
    let dir = source_dir();
    update_lock(dir.path(), 1000).unwrap();
    write(
        dir.path(),
        "models/claude.model.json",
        json!({"schema_version": 1, "model_driver_id": "claude", "models": ["edited"]}),
    );
    let out = tempfile::tempdir().unwrap();
    let err = build_folder(dir.path(), "stable", out.path()).unwrap_err();
    assert!(err.to_string().contains("content changed"));
}

#[test]
fn build_sign_verify_folder() {
    let dir = source_dir();
    update_lock(dir.path(), 1000).unwrap();
    let out = tempfile::tempdir().unwrap();
    let report = build_folder(dir.path(), "stable", out.path()).unwrap();
    assert_eq!((report.items, report.written), (3, 3));
    assert!(report.unsigned_snapshot.exists());

    let key = TestKey::new("did:web:test.example");
    let table = TrustTable::new(vec![key.entry(100)]);
    let pending = verify_folder(out.path(), &table, T0);
    assert!(!pending.is_ok());
    assert!(pending.warnings.iter().any(|w| w.contains("not signed")));

    let signed = sign_folder(
        out.path(),
        "aicc",
        "stable",
        1,
        &key.enc,
        &key.kid,
        &key.did,
        30,
        T0,
    )
    .unwrap();
    assert_eq!(signed.iat, T0);
    assert_eq!(signed.exp, T0 + 30 * 86400);
    assert!(!out
        .path()
        .join("aicc/stable/snapshot.unsigned.json")
        .exists());
    let report = verify_folder(out.path(), &table, T0 + 1);
    assert!(report.is_ok(), "{:?}", report.errors);
    assert_eq!(report.snapshots[0].items, 3);

    // Re-signing within the same second still moves iat forward.
    build_folder(dir.path(), "stable", out.path()).unwrap();
    let again = sign_folder(
        out.path(),
        "aicc",
        "stable",
        1,
        &key.enc,
        &key.kid,
        &key.did,
        30,
        T0,
    )
    .unwrap();
    assert_eq!(again.iat, T0 + 1);

    let stranger = TrustTable::new(vec![TestKey::new("did:web:other.example").entry(100)]);
    assert!(!verify_folder(out.path(), &stranger, T0).is_ok());

    let items_dir = out.path().join("aicc/items");
    let victim = std::fs::read_dir(&items_dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&victim).unwrap()).unwrap();
    value["content"]["tampered"] = json!(true);
    std::fs::write(&victim, serde_json::to_vec(&value).unwrap()).unwrap();
    let report = verify_folder(out.path(), &table, T0 + 2);
    assert!(!report.is_ok());
    assert!(report.errors.iter().any(|e| e.contains("ObjId")));
}

#[test]
fn layout_rejects_bad_definitions() {
    assert!(Layout::parse(r#"{"namespace":"Aicc","kinds":[]}"#).is_err());
    assert!(Layout::parse(
        r#"{"namespace":"aicc","kinds":[{"kind":"a","dir":"../x","id_field":"id"}]}"#
    )
    .is_err());
    assert!(Layout::parse(
        r#"{"namespace":"aicc","kinds":[{"kind":"a","dir":"x","id_field":"id"},{"kind":"a","dir":"y","id_field":"id"}]}"#
    )
    .is_err());
}
