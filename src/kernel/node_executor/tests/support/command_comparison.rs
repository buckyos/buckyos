use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::Value;

pub fn operation_measurement(root: &Path, op_id: &str) -> (u64, u64) {
    for entry in std::fs::read_dir(root.join("ledger/operations")).unwrap() {
        let dir = entry.unwrap().path();
        let request: Value = serde_json::from_slice(&std::fs::read(dir.join("request.json")).unwrap()).unwrap();
        if request["identity"]["op_id"] != op_id {
            continue;
        }
        assert_eq!(request["spec"]["kind"], "exec");
        assert!(!dir.join("upload").exists() && !dir.join("content").exists());
        let reserved = request["reservation_bytes"].as_u64().unwrap();
        let bytes = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
        eprintln!("{op_id}: exec reserved={reserved} actual={bytes}");
        return (reserved, bytes);
    }
    panic!("missing operation {op_id}");
}

pub fn report_script(work: &Path) {
    let script = work.join("report");
    std::fs::write(
        &script,
        r#"#!/bin/sh
printf 'started\n' >> starts
printf 'out %s\n' "$1"
printf 'err %s\n' "$MESSAGE" >&2
exit 23
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn git_env(trace: &Path) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_TRACE2_EVENT".into(), trace.to_str().unwrap().into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
    ])
}

pub fn git_source(work: &Path, repo: &str, bytes: u64) -> String {
    let source = work.join(repo);
    std::fs::create_dir(&source).unwrap();
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.invalid", "-c", "core.compression=0"])
            .current_dir(&source)
            .args(args)
            .status()
            .unwrap()
            .success());
    };
    git(&["init", "--initial-branch=main", "--quiet"]);
    git(&["config", "core.compression", "0"]);
    let mut payload = std::fs::File::create(source.join("file")).unwrap();
    let mut random = std::io::Read::take(std::fs::File::open("/dev/urandom").unwrap(), bytes);
    assert_eq!(std::io::copy(&mut random, &mut payload).unwrap(), bytes);
    drop(payload);
    git(&["add", "file"]);
    git(&["commit", "-qm", "fixture"]);
    format!("file://{}", source.display())
}

pub fn verify_checkout(work: &Path, id: &str, bytes: u64) {
    let checkout = work.join("checkout");
    assert_eq!(std::fs::metadata(checkout.join("file")).unwrap().len(), bytes);
    let pack: u64 = std::fs::read_dir(checkout.join(".git/objects/pack"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "pack"))
        .map(|p| p.metadata().unwrap().len())
        .sum();
    assert!(pack >= bytes);
    eprintln!("{id} source={bytes} pack={pack}");
    std::fs::rename(&checkout, work.join(id)).unwrap();
}

pub fn verify_git_starts(trace: &Path, expected: usize) {
    let starts = std::fs::read_to_string(trace)
        .unwrap()
        .lines()
        .filter(|line| {
            let v: Value = serde_json::from_str(line).unwrap();
            v["event"] == "start" && v["argv"][1] == "clone"
        })
        .count();
    assert_eq!(starts, expected);
}
