//! The command line the client and the installers call (TODO §3.4).
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::{fs, path::PathBuf};

const UPDATER: &str = env!("CARGO_BIN_EXE_node_updater");

fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn installed(root: &Path) {
    write(&root.join("bin/node-updater/node_updater"), "program");
    write(&root.join("etc/machine.json"), r#"{"web3_bridge":{"bns":"web3.example.org"},"bns_host":"bns.example.org"}"#);
    write(&root.join("etc/product.json"), r#"{"schema_version":1,"edition":"lite"}"#);
}

fn activated(source: &Path) {
    installed(source);
    let (_, jwk) = name_lib::generate_ed25519_key_pair();
    write(
        &source.join("etc/node_identity.json"),
        serde_json::to_vec(&json!({"schema": "buckyos.node_identity.v2", "zone_did": "did:web:zone.example.org",
            "owner_did": "did:bns:alice", "owner_public_key": jwk, "device_name": "ood1",
            "device_did": "did:web:ood1.zone.example.org", "zone_iat": 1})).unwrap(),
    );
    write(&source.join("security/start_config.json"), r#"{"schema":"buckyos.start_config.v1"}"#);
}

/// Run a subcommand; returns (exit ok, result, stdout lines).
fn run(args: &[&str], result: &Path, stdin: Option<&str>) -> (bool, Value, Vec<Value>) {
    let _ = fs::remove_file(result);
    let mut child = Command::new(UPDATER)
        .args(args)
        .arg("--result")
        .arg(result)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    if let Some(input) = stdin {
        child.stdin.as_mut().unwrap().write_all(input.as_bytes()).unwrap();
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    let lines = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let report = fs::read(result).map(|b| serde_json::from_slice(&b).unwrap()).unwrap_or(Value::Null);
    (out.status.success(), report, lines)
}

#[test]
fn status_export_inspect_import_and_reset_through_the_command_line() {
    let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let base = dir.path();
    let (source, target, dest) = (base.join("source"), base.join("target"), base.join("dest"));
    let result = base.join("result.json");
    activated(&source);
    installed(&target);
    fs::create_dir_all(&dest).unwrap();
    write(&source.join("data/home/alice/notes.txt"), "notes");
    let s = |p: &PathBuf| p.to_str().unwrap().to_string();

    let (ok, r, _) = run(&["status", "--root", &s(&source)], &result, None);
    assert!(ok);
    assert_eq!((r["status"].as_str(), r["node"]["state"].as_str()), (Some("success"), Some("activated")));
    assert_eq!(r["node"]["edition"], "lite");
    assert_eq!((r["pending"].clone(), r["busy"].clone()), (Value::Null, json!(false)));
    let (_, r, _) = run(&["status", "--root", &s(&target)], &result, None);
    assert_eq!(r["node"]["state"], "empty");

    let (ok, r, _) = run(&["export", "--root", &s(&source), "--dest", &s(&dest), "--dry-run"], &result, None);
    assert!(ok, "{r}");
    assert_eq!(r["estimate"]["files"], 3);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);

    let (ok, r, progress) = run(&["export", "--root", &s(&source), "--dest", &s(&dest)], &result, None);
    assert!(ok, "{r}");
    assert_eq!(r["restarted"], false);
    assert!(progress.iter().any(|p| p["phase"] == "copy" && p["files_total"] == 3));
    assert_eq!(progress.last().unwrap()["phase"], "selfcheck");
    let backup = r["backup"]["path"].as_str().unwrap().to_string();

    let (ok, r, _) = run(&["inspect", "--backup", &s(&dest), "--root", &s(&target)], &result, None);
    assert!(ok, "{r}");
    assert_eq!(r["restorable"], true);
    assert_eq!(r["backup"]["owner"]["did"], "did:bns:alice");
    assert_eq!(r["backup"]["source"]["edition"], "lite");

    let (ok, r, _) = run(&["import", "--root", &s(&target), "--backup", &backup, "--mode", "silent"], &result, None);
    assert!(!ok);
    assert_eq!(r, Value::Null, "a usage error writes no result");
    let (ok, r, _) = run(
        &["import", "--root", &s(&target), "--backup", &backup, "--skip-owner-check", "--mode", "silent"],
        &result,
        None,
    );
    assert!(ok, "{r}");
    assert_eq!((r["recovery"].as_str(), r["node"]["state"].as_str()), (Some("committed"), Some("activated")));
    assert_eq!(fs::read(target.join("data/home/alice/notes.txt")).unwrap(), b"notes");

    let (ok, r, _) = run(&["reset", "--root", &s(&target), "--mode", "silent"], &result, None);
    assert!(!ok, "silent reset needs --yes: {r}");
    let (ok, r, _) = run(
        &["reset", "--root", &s(&target), "--mode", "silent", "--yes", "--identity-backup", &s(&base.join("id"))],
        &result,
        None,
    );
    assert!(ok, "{r}");
    assert!(r["identity_backup"].as_str().unwrap().contains("BuckyOS-Identity-zone.example.org-"));
    let (_, r, _) = run(&["status", "--root", &s(&target)], &result, None);
    assert_eq!(r["node"]["state"], "empty");
}

#[test]
fn managed_app_rdb_survives_migration_and_restore_with_an_uncheckpointed_wal() {
    use buckyos_api::{completed_install::target_build, AppServiceSpec, BuckyOSInfo, BUCKYOS_INFO_KEY};
    use rusqlite::Connection;

    let base = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let source = base.path().join("source");
    let target = base.path().join("target");
    let dest = base.path().join("dest");
    let result = base.path().join("result.json");
    activated(&source);
    installed(&target);
    fs::create_dir_all(&dest).unwrap();

    let key = "users/alice/apps/notes.alice.bns.did/spec";
    let mut fixture: Value =
        serde_json::from_str(include_str!("../../scheduler/src/testdata/no_model_rounds.golden.json")).unwrap();
    let mut spec: AppServiceSpec = serde_json::from_value(fixture[0]["written"][key].take()).unwrap();
    spec.spec_config.rdb_instances = serde_json::from_value(json!({
        "games":{"backend":"sqlite","version":1,"partitions":["user_data"]},
        "preview":{"backend":"sqlite","version":1,"partitions":["cache"]}
    }))
    .unwrap();
    {
        let config = source.join("local/system_config");
        drop(system_config::sled_provider::SledStore::open(&config).unwrap());
        let store = sled::open(config).unwrap();
        let info = BuckyOSInfo::from_runtime("0.7.0+build261207", "beta", "amd64-linux", 1);
        store.insert(BUCKYOS_INFO_KEY, serde_json::to_vec(&info).unwrap()).unwrap();
        store.insert(key, serde_json::to_vec(&spec).unwrap()).unwrap();
        store.flush().unwrap();
    }
    let rel = |id: &str| {
        buckyos_api::resolve_app_rdb(
            &source,
            spec.app_id().as_str(),
            &spec.owner_user_id,
            &spec.spec_config.rdb_instances,
            id,
            None,
        )
        .unwrap().path.strip_prefix(&source).unwrap().to_owned()
    };
    let games = rel("games");
    let preview = rel("preview");
    let path = base.path().join("fixture.db");
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA user_version=1;
             CREATE TABLE claims(request_id TEXT UNIQUE); INSERT INTO claims VALUES ('move-42')",
        )
        .unwrap();
    let main = fs::read(&path).unwrap();
    let wal = fs::read(path.with_extension("db-wal")).unwrap();
    drop(writer);
    write(&source.join(&games), &main);
    write(&source.join(&games).with_extension("db-wal"), &wal);
    write(&source.join(&preview), fs::read(&path).unwrap());

    let messages = source.join("data/msg-center/msg-center-main.db");
    fs::create_dir_all(messages.parent().unwrap()).unwrap();
    let db = Connection::open(&messages).unwrap();
    for sql in [
        buckyos_api::MSG_CENTER_RDB_SCHEMA_SQLITE,
        include_str!("../../../frame/msg_center/src/groups.sql"),
        include_str!("../../../frame/msg_center/src/notify.sql"),
        "PRAGMA user_version=13",
    ] {
        db.execute_batch(sql).unwrap();
    }
    drop(db);
    let previous = fs::read(&messages).unwrap();
    let migrate = || run(&[
        "migrate", "--root", source.to_str().unwrap(),
        "--security-root", source.join("security").to_str().unwrap(),
        "--target-build", target_build(), "--profile", "lite", "--mode", "silent",
    ], &result, None);
    let broken = source.join("data/srv/workflow/workflow.db");
    write(&broken, b"interrupted service upgrade");
    let (ok, report, _) = migrate();
    assert!(!ok && report["recovery"] == "unchanged" && report["module"] == "workflow", "{report}");
    assert_eq!(fs::read(&messages).unwrap(), previous);
    fs::remove_file(&broken).unwrap();
    let (ok, report, _) = migrate();
    assert!(ok && report["changed_areas"] == 1, "{report}");
    assert_ne!(fs::read(&messages).unwrap(), previous);

    let (ok, report, _) =
        run(&["export", "--root", source.to_str().unwrap(), "--dest", dest.to_str().unwrap()], &result, None);
    assert!(ok, "{report}");
    let backup = report["backup"]["path"].as_str().unwrap();
    let (ok, report, _) = run(
        &["import", "--root", target.to_str().unwrap(), "--backup", backup, "--skip-owner-check", "--mode", "silent"],
        &result,
        None,
    );
    assert!(ok, "{report}");
    assert_eq!(fs::read(source.join(&games)).unwrap(), main);
    assert_eq!(fs::read(source.join(&games).with_extension("db-wal")).unwrap(), wal);
    assert!(!source.join(&games).with_extension("db-shm").exists());
    assert!(!target.join(&preview).exists());
    let restored = Connection::open(target.join(&games)).unwrap();
    assert_eq!(restored.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(restored.query_row("SELECT request_id FROM claims", [], |r| r.get::<_, String>(0)).unwrap(), "move-42");
}

#[test]
fn backing_up_pre_release_data_says_what_to_do() {
    let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let (source, dest, result) = (dir.path().join("source"), dir.path().join("dest"), dir.path().join("result.json"));
    installed(&source);
    fs::create_dir_all(&dest).unwrap();
    let (_, jwk) = name_lib::generate_ed25519_key_pair();
    write(
        &source.join("etc/node_identity.json"),
        serde_json::to_vec(&json!({"schema": "buckyos.node_identity.v2", "zone_did": "did:web:zone.example.org",
            "owner_did": "did:bns:alice", "owner_public_key": jwk, "device_name": "ood1",
            "device_did": "did:web:ood1.zone.example.org", "zone_iat": 1})).unwrap(),
    );
    write(&source.join("etc/start_config.json"), r#"{"schema":"buckyos.start_config.v1"}"#);
    let s = |p: &PathBuf| p.to_str().unwrap().to_string();
    let (ok, r, _) = run(&["export", "--root", &s(&source), "--dest", &s(&dest)], &result, None);
    assert!(!ok);
    assert_eq!((r["status"].as_str(), r["advice"].as_str()), (Some("unsupported_schema"), Some("uninstall_pre_release")), "{r}");
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
}
