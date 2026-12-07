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
    installed(&source);
    installed(&target);
    fs::create_dir_all(&dest).unwrap();
    let (_, jwk) = name_lib::generate_ed25519_key_pair();
    write(
        &source.join("etc/node_identity.json"),
        serde_json::to_vec(&json!({"schema": "buckyos.node_identity.v2", "zone_did": "did:web:zone.example.org",
            "owner_did": "did:bns:alice", "owner_public_key": jwk, "device_name": "ood1",
            "device_did": "did:web:ood1.zone.example.org", "zone_iat": 1})).unwrap(),
    );
    write(&source.join("security/start_config.json"), r#"{"schema":"buckyos.start_config.v1"}"#);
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
