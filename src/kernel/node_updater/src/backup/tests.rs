use super::scope::Layout;
use super::*;
use crate::Report;
use std::collections::BTreeMap;
use tempfile::TempDir;

struct Node {
    _dir: TempDir,
    base: PathBuf,
    root: PathBuf,
    key: String,
    jwk: Value,
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn base() -> TempDir {
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

/// An installed, unactivated node: program files and this computer's files only.
fn installed(root: &Path) {
    write(&root.join("bin/node-updater/node_updater"), "program");
    write(&root.join("etc/scheduler/boot.toml"), "program");
    write(&root.join("etc/boot_gateway.yaml"), "program");
    write(
        &root.join("etc/machine.json"),
        r#"{"web3_bridge":{"bns":"web3.example.org"},"bns_host":"bns.example.org"}"#,
    );
    write(
        &root.join("etc/product.json"),
        serde_json::to_vec(&buckyos_api::ProductProfile::full()).unwrap(),
    );
    reset::reseed(&layout(root)).unwrap();
}

fn layout(root: &Path) -> Layout {
    Layout::new(root.to_path_buf(), root.join("security")).unwrap()
}

fn device_doc(jwk: &Value, containers: bool) -> name_lib::DeviceDocument {
    let jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(jwk.clone()).unwrap();
    let mut doc = name_lib::DeviceDocument::new_by_jwk("ood1", jwk);
    doc.id = name_lib::DID::from_str("did:web:ood1.zone.example.org").unwrap();
    doc.owner = name_lib::DID::from_str("did:bns:alice").unwrap();
    doc.iat = 100;
    doc.exp = 4_000_000_000;
    doc.support_container = containers;
    doc
}

fn signed_doc(key: &str, doc: &impl serde::Serialize) -> String {
    sign(key, &serde_json::to_value(doc).unwrap())
}

fn device_doc_jwt(key: &str, jwk: &Value, containers: bool) -> String {
    signed_doc(key, &device_doc(jwk, containers))
}

fn sign(key: &str, claims: &Value) -> String {
    let key = jsonwebtoken::EncodingKey::from_ed_pem(key.as_bytes()).unwrap();
    jsonwebtoken::encode(&jsonwebtoken::Header::new(jsonwebtoken::Algorithm::EdDSA), claims, &key).unwrap()
}

/// The Zone Document activation writes, signed by the owner key.
fn zone_document_jwt(key: &str, jwk: &Value) -> String {
    use name_lib::DIDDocumentTrait;
    let key = jsonwebtoken::EncodingKey::from_ed_pem(key.as_bytes()).unwrap();
    let boot = name_lib::ZoneBootDocument {
        id: Some(name_lib::DID::from_str("did:web:zone.example.org").unwrap()),
        oods: vec!["ood1@wan".parse().unwrap()],
        sn: None,
        exp: 4_000_000_000,
        owner: Some(name_lib::DID::from_str("did:bns:alice").unwrap()),
        owner_key: Some(serde_json::from_value(jwk.clone()).unwrap()),
        extra_info: Default::default(),
    };
    let boot_jwt = boot.encode(Some(&key)).unwrap().to_string();
    boot.to_zone_document(&boot_jwt).encode(Some(&key)).unwrap().to_string()
}

/// An activated node with a little of everything a backup has to carry.
fn activated() -> Node {
    let dir = base();
    let base = dir.path().to_path_buf();
    let root = base.join("root");
    installed(&root);
    let (key, jwk) = name_lib::generate_ed25519_key_pair();
    write(
        &root.join(NODE_IDENTITY),
        serde_json::to_vec(&json!({
            "schema": "buckyos.node_identity.v2", "zone_did": "did:web:zone.example.org",
            "owner_did": "did:bns:alice", "owner_public_key": jwk, "device_name": "ood1",
            "device_did": "did:web:ood1.zone.example.org", "zone_iat": 1
        }))
        .unwrap(),
    );
    write(&root.join("etc/zone_document.jwt"), zone_document_jwt(&key, &jwk));
    write(&root.join("security/start_config.json"), r#"{"schema":"buckyos.start_config.v1"}"#);
    write(&root.join("security/ood1.zone.example.org/authentication.private.pem"), &key);
    write(
        &root.join("local/identity/ood1.zone.example.org/device_doc.jwt"),
        device_doc_jwt(&key, &jwk, true),
    );
    {
        let db = crate::readers::ver0_system_config(&root.join("local/system_config"));
        db.insert(
            b"nodes/ood1/settings",
            serde_json::to_vec(&json!({"executor": {"owner_agents": {"enabled": true, "workdir_roots": ["/home/old"]}}})).unwrap(),
        )
        .unwrap();
        db.flush().unwrap();
    }
    write(&root.join("data/home/alice/文件 é.txt"), "unicode name");
    fs::create_dir_all(root.join("data/home/alice/empty")).unwrap();
    write(&root.join("data/srv/publish/hello.txt"), "hello");
    write(&root.join("storage/named_store1/aa/0123"), "chunk");
    write(&root.join("data/cache/download.bin"), "cache");
    write(&root.join("local/did_docs/doc.json"), "cache");
    write(&root.join("logs/node_daemon/x.log"), "log");
    write(&root.join("data/home/alice/agents/a1/.cache/npm/x"), "cache");
    // A database whose last write is still in its WAL: copied while the writer
    // keeps it open, so the node's copy is not held open (Windows cannot delete it).
    let writer = base.join("writer");
    fs::create_dir_all(&writer).unwrap();
    let conn = rusqlite::Connection::open(writer.join("app.db")).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE t(v TEXT); INSERT INTO t VALUES('in the wal');")
        .unwrap();
    for name in ["app.db", "app.db-wal"] {
        fs::copy(writer.join(name), root.join("data/home/alice").join(name)).unwrap();
    }
    std::mem::forget(conn);
    #[cfg(unix)]
    std::os::unix::fs::symlink("文件 é.txt", root.join("data/home/alice/link")).unwrap();
    Node {
        _dir: dir,
        base,
        root,
        key,
        jwk,
    }
}

fn report() -> Report {
    let mut r = Report::new();
    r.status = "success";
    r
}

fn status_of(result: Result<()>, report: &mut Report) -> &'static str {
    match result {
        Ok(()) => "success",
        Err(e) => {
            report.reason = format!("{e:#}");
            match e.downcast_ref::<Refusal>() {
                Some(r) => {
                    report.extra.extend(r.extra.clone());
                    r.status
                }
                None => "migration_failed",
            }
        }
    }
}

fn export_args(dest: &Path) -> export::Args {
    export::Args {
        dest: dest.to_path_buf(),
        level: Level::Full,
        dry_run: false,
        stop: false,
        leave_stopped: false,
        exported_by: Some("did:bns:alice".into()),
        no_validate: false,
    }
}

fn export(node: &Node, args: &export::Args) -> (&'static str, Report) {
    let mut r = report();
    let status = status_of(export::run(&layout(&node.root), args, &mut r, &Ui::new(false)), &mut r);
    (status, r)
}

fn exported(node: &Node) -> PathBuf {
    let dest = node.base.join("dest");
    fs::create_dir_all(&dest).unwrap();
    let (status, r) = export(node, &export_args(&dest));
    assert_eq!(status, "success", "{}", r.reason);
    PathBuf::from(r.extra["backup"]["path"].as_str().unwrap())
}

/// `<root>`-relative path -> contents, for the backup scope.
fn tree(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    scope::walk(&layout(root), scope::TOP, &scope::included, &mut |_| {}, &mut |f| {
        let content = if f.meta.is_file() { Some(fs::read(&f.path)?) } else { None };
        out.insert(f.rel, content);
        Ok(())
    })
    .unwrap();
    out
}

fn import(root: &Path, backup: &Path) -> (&'static str, Report) {
    let mut r = report();
    let args = import::Args {
        backup: backup.to_path_buf(),
        owner_proof: None,
        device_doc: None,
        skip_owner_check: true,
        stop: false,
        start_after: false,
    };
    let status = status_of(import::run(&layout(root), &args, &mut r, &Ui::new(false)), &mut r);
    (status, r)
}

fn empty_node(base: &Path, name: &str) -> PathBuf {
    let root = base.join(name);
    installed(&root);
    root
}

fn inspect(backup: &Path, root: Option<&Path>) -> (&'static str, Report) {
    let mut r = report();
    let args = inspect::Args {
        backup: backup.to_path_buf(),
        layout: root.map(layout),
        deep: true,
    };
    let status = status_of(inspect::run(&args, &mut r, &Ui::new(false)), &mut r);
    (status, r)
}

/// Rewrite backup.json after changing it, keeping it otherwise valid.
fn edit_manifest(backup: &Path, f: impl FnOnce(&mut Value)) {
    let mut m = read_json(&backup.join(MANIFEST)).unwrap();
    f(&mut m);
    fs::write(backup.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
}

#[test]
fn scope_takes_the_data_and_leaves_programs_caches_and_this_computer() {
    let node = activated();
    // Rebuilt where they are missing: model deployments, the finder's cache,
    // unpacked archives, ZIPs made for a download and sign-ins in flight.
    let rebuilt = [
        ("local/model_runtime", "models/qwen.json"),
        ("local/node_daemon/finder_cache.json", ""),
        ("data/.fsdb/archive", "objects/aa"),
        ("data/.fsdb/zip_downloads", "0a1b.zip"),
        ("data/var/control-panel/oauth.sqlite", ""),
    ];
    for (area, file) in rebuilt {
        let path = node.root.join(area);
        write(&if file.is_empty() { path } else { path.join(file) }, "rebuilt");
    }
    let rels: Vec<String> = tree(&node.root).into_keys().collect();
    for (area, _) in rebuilt {
        assert!(!scope::included(area), "{area}");
        assert!(!rels.iter().any(|r| r.starts_with(area)), "{area} in {rels:?}");
    }
    for expected in [
        "data/home/alice/文件 é.txt",
        "data/home/alice/empty",
        "data/srv/publish/hello.txt",
        "storage/named_store1/aa/0123",
        "local/system_config",
        "etc/node_identity.json",
        "security/start_config.json",
        "bin/applist.json",
    ] {
        assert!(rels.iter().any(|r| r == expected), "{expected} missing from {rels:?}");
    }
    for rel in &rels {
        assert!(!scope::is_program(rel), "program file {rel}");
        for excluded in ["data/cache", "local/did_docs", "logs", "etc/machine.json", "etc/product.json", ".cache"] {
            assert!(!rel.starts_with(excluded) && !rel.contains("/.cache"), "{rel} ({excluded})");
        }
    }
    assert!(scope::is_program("bin/node-updater/node_updater"));
    assert!(scope::is_program("etc/scheduler/boot.toml"));
    assert!(!scope::included("etc/scheduler/boot.toml"));
    assert!(!scope::included("data/home/alice/app.db-shm"));
    assert!(scope::included("data/home/alice/app.db-wal"));
}

#[test]
fn export_copies_byte_for_byte_and_import_restores_it_elsewhere() {
    let node = activated();
    let before = tree(&node.root);
    let backup = exported(&node);
    assert_eq!(tree(&node.root), before, "the source must not change");
    let manifest: Manifest = serde_json::from_slice(&fs::read(backup.join(MANIFEST)).unwrap()).unwrap();
    assert_eq!(manifest.owner.did, "did:bns:alice");
    assert_eq!(manifest.zone.hostname, "zone.example.org");
    assert!(manifest.validated);
    let index = read_index(&backup).unwrap();
    assert!(index.iter().any(|e| e.path == "data/home/alice/empty" && e.kind == Kind::Dir));
    assert!(index.iter().any(|e| e.path == "data/home/alice/app.db-wal"));
    #[cfg(unix)]
    {
        let link = index.iter().find(|e| e.path == "data/home/alice/link").unwrap();
        assert_eq!((link.kind, link.target.as_deref()), (Kind::Link, Some("文件 é.txt")));
        assert!(!inspect::payload_path(&backup, "data/home/alice/link").exists());
    }
    assert!(!index.iter().any(|e| e.path.starts_with("data/cache") || e.path.starts_with("logs")));

    // A sync tool changed every permission and time: still the same backup.
    let mut all = Vec::new();
    scope::walk(&Layout { root: backup.clone(), security: backup.join("none") }, &["payload"], &|_| true, &mut |_| {}, &mut |f| {
        all.push(f.path);
        Ok(())
    })
    .unwrap();
    for p in all.iter().rev() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(p, fs::Permissions::from_mode(if p.is_dir() { 0o777 } else { 0o666 })).unwrap();
        }
        if p.is_file() {
            File::options().write(true).open(p).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        }
    }
    assert_eq!(inspect(&backup, None).0, "success");

    let target = empty_node(&node.base, "other-root");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{} {}", r.reason, r.extra.get("warnings").cloned().unwrap_or_default());
    assert_eq!(r.recovery, "committed");
    let restored = tree(&target);
    let outside_sled = |t: &BTreeMap<String, Option<Vec<u8>>>| -> Vec<String> {
        t.keys().filter(|k| !k.starts_with("local/system_config/")).cloned().collect()
    };
    assert_eq!(outside_sled(&restored), outside_sled(&before));
    for (rel, content) in &before {
        if rel.starts_with("local/system_config") {
            continue; // the executor settings of the old root were converted
        }
        assert_eq!(&restored[rel], content, "{rel}");
    }
    let wal = rusqlite::Connection::open(target.join("data/home/alice/app.db")).unwrap();
    let v: String = wal.query_row("SELECT v FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(v, "in the wal");
    let record = read_json(&target.join(RESTORE_RECORD)).unwrap();
    assert_eq!(record["backup_id"], manifest.backup_id);
    assert_eq!(fs::read(target.join("etc/machine.json")).unwrap(), fs::read(node.root.join("etc/machine.json")).unwrap());
    let db = sled::open(target.join("local/system_config")).unwrap();
    let settings: Value = serde_json::from_slice(&db.get(b"nodes/ood1/settings").unwrap().unwrap()).unwrap();
    assert!(settings["executor"].get("owner_agents").is_none(), "moved to another root");
    assert!(!target.join(".node-updater").join(status::PENDING_RESTORE).exists());
}

#[test]
fn cancelled_or_changed_exports_leave_no_backup() {
    let node = activated();
    let dest = node.base.join("dest");
    fs::create_dir_all(&dest).unwrap();
    let mut r = report();
    let result = export::run(&layout(&node.root), &export_args(&dest), &mut r, &Ui::cancelled_now());
    assert_eq!(status_of(result, &mut r), "cancelled");
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);

    let l = layout(&node.root);
    let scanned = export::scan(&l, Level::Full, true).unwrap();
    write(&node.root.join("data/home/alice/文件 é.txt"), "changed while copying");
    let mut r = report();
    let changed = export::unchanged(&l, Level::Full, &scanned.entries);
    assert_eq!(status_of(changed, &mut r), "source_changed");
    assert!(r.extra["changed"].to_string().contains("文件 é.txt"));
}

#[test]
fn names_other_systems_cannot_store_stop_the_export_before_anything_is_copied() {
    // Windows cannot hold the name at all (`:` names an alternate data stream).
    #[cfg(not(windows))]
    names_written_on_unix_are_checked();
    let windows = export::unportable_names(
        ["data/home/alice/a:b.txt", "data/x/Readme", "data/x/README", "data/x/CON.txt"].into_iter(),
        &[portable_name_rule("R1"), portable_name_rule("R2"), portable_name_rule("R3"), portable_name_rule("R4")],
        true,
    );
    let paths: Vec<_> = windows.iter().map(|v| v["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["data/home/alice/a:b.txt", "data/x/README", "data/x/CON.txt"]);
    assert_eq!(windows[1]["conflict"], "data/x/Readme");
}

#[cfg(not(windows))]
fn names_written_on_unix_are_checked() {
    let node = activated();
    write(&node.root.join("data/home/alice/a:b.txt"), "colon");
    let dest = node.base.join("dest");
    fs::create_dir_all(&dest).unwrap();
    let mut args = export_args(&dest);
    args.dry_run = true;
    let (status, r) = export(&node, &args);
    assert_eq!(status, "unportable_names");
    assert_eq!(r.extra["unportable"][0]["path"], "data/home/alice/a:b.txt");
    assert_eq!(r.extra["unportable"][0]["rules"], json!(["R2"]));
    args.dry_run = false;
    assert_eq!(export(&node, &args).0, "unportable_names");
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    args.no_validate = true;
    let (status, r) = export(&node, &args);
    assert_eq!(status, "success", "{} {:?}", r.reason, r.extra);
    let backup = PathBuf::from(r.extra["backup"]["path"].as_str().unwrap());
    assert!(!read_json(&backup.join(MANIFEST)).unwrap()["validated"].as_bool().unwrap());
}

fn portable_name_rule(code: &str) -> buckyos_api::portable_name::Rule {
    serde_json::from_value(json!(code)).unwrap()
}

#[test]
fn inspect_names_what_is_wrong_with_a_backup() {
    let node = activated();
    let backup = exported(&node);
    let (status, r) = inspect(&backup, Some(&empty_node(&node.base, "empty")));
    assert_eq!(status, "success", "{}", r.reason);
    assert_eq!(r.extra["restorable"], true);
    assert_eq!(r.extra["local"]["state"], "empty");
    assert!(r.extra["conversions"].to_string().contains("Agent session locations move"));
    let (_, activated) = inspect(&backup, Some(&node.root));
    assert_eq!((activated.extra["restorable"].as_bool(), activated.extra["local"]["state"].as_str()), (Some(true), Some("activated")));

    let missing = node.base.join("nothing");
    fs::create_dir_all(&missing).unwrap();
    assert_eq!(inspect(&missing, None).0, "backup_invalid");
    // Two backups under the chosen folder: the caller picks one.
    let second = exported(&node);
    let (status, r) = inspect(second.parent().unwrap(), None);
    assert_eq!(status, "backup_invalid");
    assert_eq!(r.extra["candidates"].as_array().unwrap().len(), 2);

    let damaged = inspect::payload_path(&backup, "data/srv/publish/hello.txt");
    fs::write(&damaged, "HELLO").unwrap();
    let (status, r) = inspect(&backup, None);
    assert_eq!((status, r.extra["damaged"].as_str()), ("backup_invalid", Some("data/srv/publish/hello.txt")));
    fs::write(&damaged, "hello").unwrap();

    edit_manifest(&backup, |m| m["owner"]["did"] = "did:bns:mallory".into());
    assert_eq!(inspect(&backup, None).0, "owner_mismatch");
    edit_manifest(&backup, |m| m["owner"]["did"] = "did:bns:alice".into());

    fs::write(backup.join(INDEX), fs::read_to_string(backup.join(INDEX)).unwrap().replace("hello.txt", "hellO.txt")).unwrap();
    assert_eq!(inspect(&backup, None).0, "backup_invalid");
}

#[test]
fn aiworkspace_v1_backup_is_migrated_on_restore() {
    use buckyos_api::AiWorkspaceSettings;

    const KEY: &str = "services/aiworkspace/settings";
    let node = activated();
    let db = sled::open(node.root.join("local/system_config")).unwrap();
    let settings = json!({
        "schema": "buckyos.aiworkspace.settings.v1",
        "max_asset_bytes": 32 << 20,
        "max_ops": 456
    });
    db.insert(KEY, settings.to_string().as_bytes()).unwrap();
    db.flush().unwrap();
    drop(db);

    let backup = exported(&node);
    edit_manifest(&backup, |m| {
        m["source"]["build"] = "0+build261207".into();
        let schema = &mut m["source"]["schemas"]["service-settings"];
        *schema = schema.as_str().unwrap()
            .replace("buckyos.aiworkspace.settings.v2", "buckyos.aiworkspace.settings.v1")
            .replace("text-editor 1", "buckyos.samba.settings.v1, SMB sync arrays, text-editor 1").into();
    });
    let (status, r) = inspect(&backup, None);
    assert_eq!(status, "success", "{}", r.reason);
    assert!(r.extra["modules"].as_array().unwrap().iter().any(|m| {
        m["id"] == "service-settings" && m["action"] == "convert"
    }));
    let target = empty_node(&node.base, "target");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{}", r.reason);
    let db = sled::open(target.join("local/system_config")).unwrap();
    let raw = db.get(KEY).unwrap().unwrap();
    let restored = AiWorkspaceSettings::parse(std::str::from_utf8(&raw).unwrap()).unwrap();
    assert_eq!(restored.max_asset_bytes, AiWorkspaceSettings::default().max_asset_bytes);
    assert_eq!(restored.max_ops, 456);

    edit_manifest(&backup, |m| {
        let schema = &mut m["source"]["schemas"]["service-settings"];
        *schema = schema.as_str().unwrap()
            .replace("buckyos.aicc.settings.v1", "buckyos.aicc.settings.v99").into();
    });
    assert_eq!(inspect(&backup, None).0, "unsupported_schema");
}

#[test]
fn ver0_package_paths_are_fixed_on_restore() {
    const KEY: &str = "system/install_settings";
    let settings = |version: &str| {
        json!({
            "pre_install_apps": {},
            "agent_templates": {"jarvis.buckyos.bns.did": {
                "schema_version": 1, "pikg_path": format!("data/cache/jarvis.buckyos.bns.did{version}.pikg")
            }}
        })
    };
    let node = activated();
    let db = sled::open(node.root.join("local/system_config")).unwrap();
    db.insert(KEY, settings("-0.7.0").to_string().as_bytes()).unwrap();
    db.flush().unwrap();
    drop(db);

    let backup = exported(&node);
    edit_manifest(&backup, |m| m["source"]["build"] = "0+build261207".into());
    let target = empty_node(&node.base, "target");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{}", r.reason);
    let db = sled::open(target.join("local/system_config")).unwrap();
    let restored: Value = serde_json::from_slice(&db.get(KEY).unwrap().unwrap()).unwrap();
    assert_eq!(restored, settings(""));
}

#[test]
fn aicc_11_backup_is_migrated_on_restore() {
    const DB: &str = "data/aicc/aicc-usage-log.db";
    let node = activated();
    fs::create_dir_all(node.root.join("data/aicc")).unwrap();
    let db = rusqlite::Connection::open(node.root.join(DB)).unwrap();
    for ddl in [
        include_str!("../../../../frame/aicc/src/storage/schema.sql"),
        include_str!("../../../../frame/aicc/src/storage/policy.sql"),
        include_str!("../../../../frame/aicc/src/storage/voice.sql"),
    ] {
        db.execute_batch(ddl).unwrap();
    }
    let record = json!({
        "scope": {"tenant_id": "tenant-a", "method": "video.generate", "key": "task-1"},
        "usage_event_id": "usage-1", "trace_id": null, "user_id": "alice", "caller_app_id": "app-a",
        "request_model": "video.generate", "body_fingerprint": "fp", "task_id": "task-1",
        "event_ref": "task-1/events", "state": "running", "output": null, "error": null,
        "created_at_ms": 1, "expires_at_ms": 2,
        "binding": {
            "runtime_generation": 1, "origin_provider": "openai", "exact_model": "sora-2@openai-video",
            "provider_model_id": "sora-2", "provider_instance_name": "openai-video",
            "protocol_adapter_id": "openai-videos", "operation": "videos.create",
            "api_type": "video.generate", "remote_task_id": "video_1", "result_artifacts": {},
            "cancel_supported": true, "resume": null, "pricing": null, "reported_cost_currency": null
        }
    });
    db.execute_batch("INSERT INTO aicc_schema_meta VALUES ('aicc',11,0)").unwrap();
    db.execute(
        "INSERT INTO aicc_execution_record VALUES ('tenant-a','video.generate','task-1','task-1','fp','running',?1,1,2)",
        [record.to_string()],
    )
    .unwrap();
    drop(db);

    let backup = exported(&node);
    edit_manifest(&backup, |m| {
        m["source"]["build"] = "0+build261207".into();
        m["source"]["schemas"]["aicc"] = "11".into();
    });
    let (status, r) = inspect(&backup, None);
    assert_eq!(status, "success", "{}", r.reason);
    assert!(r.extra["modules"].as_array().unwrap().iter().any(|m| {
        m["id"] == "aicc" && m["action"] == "convert"
    }));
    let target = empty_node(&node.base, "target");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{}", r.reason);
    let db = rusqlite::Connection::open(target.join(DB)).unwrap();
    let version: i64 = db
        .query_row("SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, ::aicc::STORAGE_SCHEMA_VERSION);
    let raw: String = db
        .query_row("SELECT record_json FROM aicc_execution_record", [], |r| r.get(0))
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&raw).unwrap()["binding"]["origin_model"], "sora-2");
    drop(db);

    edit_manifest(&backup, |m| m["source"]["schemas"]["aicc"] = "10".into());
    assert_eq!(inspect(&backup, None).0, "unsupported_schema");
}

#[test]
fn message_store_13_backup_is_migrated_on_restore() {
    const DB: &str = "data/msg-center/msg-center-main.db";
    let node = activated();
    fs::create_dir_all(node.root.join("data/msg-center")).unwrap();
    let db = rusqlite::Connection::open(node.root.join(DB)).unwrap();
    for ddl in [
        buckyos_api::MSG_CENTER_RDB_SCHEMA_SQLITE,
        include_str!("../../../../frame/msg_center/src/groups.sql"),
        include_str!("../../../../frame/msg_center/src/notify.sql"),
        "PRAGMA user_version=13; INSERT INTO group_states VALUES('g','history')",
    ] {
        db.execute_batch(ddl).unwrap();
    }
    drop(db);
    let backup = exported(&node);
    edit_manifest(&backup, |m| {
        m["source"]["build"] = "0+build261207".into();
        m["source"]["schemas"]["msg-center"] = "13".into();
    });
    let (status, r) = inspect(&backup, None);
    assert_eq!(status, "success", "{}", r.reason);
    assert!(r.extra["modules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| { m["id"] == "msg-center" && m["action"] == "convert" }));
    let target = empty_node(&node.base, "target");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{}", r.reason);
    let restored = rusqlite::Connection::open(target.join(DB)).unwrap();
    let version: u64 = restored
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, buckyos_api::MSG_CENTER_RDB_SCHEMA_VERSION);
    let history: String = restored
        .query_row("SELECT state_json FROM group_states", [], |r| r.get(0))
        .unwrap();
    assert_eq!(history, "history");
}

#[test]
fn a_backup_from_a_newer_version_is_refused_and_the_node_is_untouched() {
    let node = activated();
    let backup = exported(&node);
    edit_manifest(&backup, |m| {
        m["source"]["build"] = "9.9.9+build999999".into();
        m["source"]["schemas"]["msg-center"] = "99".into();
    });
    let (status, r) = inspect(&backup, None);
    assert_eq!(status, "unsupported_schema");
    assert!(r.reason.contains("newer"), "{}", r.reason);
    let target = empty_node(&node.base, "target");
    let before = tree(&target);
    let (status, r) = import(&target, &backup);
    assert_eq!((status, r.recovery), ("unsupported_schema", "unchanged"));
    assert_eq!(tree(&target), before);
}

#[test]
fn pre_release_data_is_neither_restored_nor_exported() {
    // Readers that differ in a backup that is not newer: it was made before ver0.
    let node = activated();
    let backup = exported(&node);
    edit_manifest(&backup, |m| {
        m["source"]["build"] = "0+build250101".into();
        m["source"]["schemas"]["msg-center"] = "12".into();
    });
    let (status, r) = inspect(&backup, None);
    assert_eq!(status, "unsupported_schema");
    assert!(r.reason.contains("pre-release"), "{}", r.reason);
    let modules = r.extra["modules"].as_array().unwrap();
    assert!(modules.iter().all(|m| m["action"] == "same" || m["action"] == "unsupported"));
    let target = empty_node(&node.base, "target");
    let before = tree(&target);
    let (status, r) = import(&target, &backup);
    assert_eq!((status, r.recovery), ("unsupported_schema", "unchanged"));
    assert_eq!(tree(&target), before);

    // A node that still has the pre-release layout is not exported and stays as it is.
    let config = fs::read(node.root.join("security/start_config.json")).unwrap();
    write(&node.root.join("etc/start_config.json"), &config);
    let before = tree(&node.root);
    let dest = node.base.join("refused");
    fs::create_dir_all(&dest).unwrap();
    let (status, r) = export(&node, &export_args(&dest));
    assert_eq!(status, "unsupported_schema", "{}", r.reason);
    assert!(r.reason.contains("pre-release"), "{}", r.reason);
    assert_eq!(tree(&node.root), before);
    assert_eq!(fs::read(node.root.join("etc/start_config.json")).unwrap(), config);
}

#[test]
fn a_failed_import_returns_to_an_empty_node_and_an_interrupted_one_is_redone() {
    let node = activated();
    let backup = exported(&node);
    let target = empty_node(&node.base, "target");
    let empty = tree(&target);
    let damaged = inspect::payload_path(&backup, "storage/named_store1/aa/0123");
    fs::write(&damaged, "CHUNK").unwrap();
    let (status, r) = import(&target, &backup);
    assert_eq!((status, r.recovery), ("backup_invalid", "rolled_back"));
    assert_eq!(tree(&target), empty);
    assert!(!target.join(NODE_IDENTITY).exists());
    fs::write(&damaged, "chunk").unwrap();

    // Killed while copying: data without identity and a pending record.
    let state = target.join(".node-updater");
    fs::create_dir_all(&state).unwrap();
    write(&state.join(status::PENDING_RESTORE), "{}");
    write(&target.join("data/home/alice/partial"), "half");
    assert_eq!(status::pending(&target), Some("restore"));
    assert_eq!(status::node(&layout(&target))["state"], "residual");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{}", r.reason);
    assert!(!target.join("data/home/alice/partial").exists());
    assert_eq!(status::pending(&target), None);
    assert_eq!(status::node(&layout(&target))["state"], "activated");
}

#[test]
fn import_refuses_a_node_with_data_and_an_unproven_owner() {
    let node = activated();
    let backup = exported(&node);
    let (status, r) = import(&node.root, &backup);
    assert_eq!(status, "not_empty");
    assert!(r.extra["residual"].to_string().contains(NODE_IDENTITY));

    let target = empty_node(&node.base, "target");
    let manifest: Manifest = serde_json::from_slice(&fs::read(backup.join(MANIFEST)).unwrap()).unwrap();
    let claims = |backup_id: &str| {
        json!({"purpose": import::PROOF_PURPOSE, "backup_id": backup_id, "zone_did": manifest.zone.did,
               "owner_did": manifest.owner.did, "iat": now(), "exp": now() + 300})
    };
    let proof = node.base.join("proof.jwt");
    let (other_key, _) = name_lib::generate_ed25519_key_pair();
    for (key, id) in [(&other_key, manifest.backup_id.as_str()), (&node.key, "another-backup")] {
        fs::write(&proof, sign(key, &claims(id))).unwrap();
        assert_eq!(import::check_proof(&proof, &manifest).map_err(|e| e.downcast::<Refusal>().unwrap().status).unwrap_err(), "owner_mismatch");
    }
    fs::write(&proof, sign(&node.key, &claims(&manifest.backup_id))).unwrap();
    import::check_proof(&proof, &manifest).unwrap();
    let mut r = report();
    let args = import::Args {
        backup: backup.clone(),
        owner_proof: Some(proof),
        device_doc: None,
        skip_owner_check: false,
        stop: false,
        start_after: false,
    };
    let result = import::run(&layout(&target), &args, &mut r, &Ui::new(false));
    assert_eq!(status_of(result, &mut r), "success", "{}", r.reason);
    assert_eq!(node.jwk, read_json(&target.join(NODE_IDENTITY)).unwrap()["owner_public_key"]);
}

#[test]
fn reset_backs_up_the_identity_first_and_leaves_an_empty_node() {
    let node = activated();
    let originals: BTreeMap<String, Vec<u8>> = tree(&node.root)
        .into_iter()
        .filter(|(rel, c)| scope::identity(rel) && c.is_some())
        .map(|(rel, c)| (rel, c.unwrap()))
        .collect();
    assert!(originals.contains_key("security/ood1.zone.example.org/authentication.private.pem"));
    let run = |dest: &Path| {
        let mut r = report();
        let args = reset::Args {
            identity_backup: Some(dest.to_path_buf()),
            stop: false,
            start_after: false,
            interactive: false,
            yes: true,
        };
        let s = status_of(reset::run(&layout(&node.root), &args, &mut r, &Ui::new(false)), &mut r);
        (s, r)
    };
    // The identity backup cannot be written: nothing is deleted.
    let blocked = node.base.join("blocked");
    fs::write(&blocked, "a file, not a folder").unwrap();
    let before = tree(&node.root);
    assert_ne!(run(&blocked).0, "success");
    assert_eq!(tree(&node.root), before);

    let dest = node.base.join("identity");
    let (status, r) = run(&dest);
    assert_eq!(status, "success", "{}", r.reason);
    let saved = PathBuf::from(r.extra["identity_backup"].as_str().unwrap());
    let (manifest, index) = inspect::check_backup(&saved, true).unwrap();
    assert_eq!(manifest.level, Level::Identity);
    for (rel, bytes) in &originals {
        assert_eq!(&fs::read(inspect::payload_path(&saved, rel)).unwrap(), bytes, "{rel}");
    }
    assert!(index.iter().all(|e| scope::identity(&e.path) || e.kind == Kind::Dir));
    assert_eq!(status::node(&layout(&node.root))["state"], "empty", "{}", status::node(&layout(&node.root)));
    assert!(node.root.join("bin/node-updater/node_updater").exists());
    assert!(node.root.join("etc/machine.json").exists());
    assert_eq!(
        read_json(&node.root.join("etc/node_gateway_params.json")).unwrap()["params"]["device_did"],
        "did:bns:unactivated.local"
    );
    assert!(!node.root.join("logs/node_daemon/x.log").exists());

    // Interrupted after the identity was deleted: status says so, a rerun finishes.
    write(&node.root.join(".node-updater").join(status::PENDING_RESET), "{}");
    write(&node.root.join("data/home/alice/left"), "left");
    assert_eq!(status::pending(&node.root), Some("reset"));
    let (status, _) = run(&dest);
    assert_eq!(status, "success");
    assert_eq!(status::pending(&node.root), None);
    assert_eq!(status::node(&layout(&node.root))["state"], "empty");
}

#[test]
fn status_reports_the_node_and_a_held_lock() {
    let node = activated();
    let l = layout(&node.root);
    let mut r = report();
    status::run(&l, &mut r).unwrap();
    assert_eq!(r.extra["node"]["state"], "activated");
    assert_eq!(r.extra["node"]["owner_did"], "did:bns:alice");
    assert_eq!(r.extra["node"]["zone_host"], "zone.example.org");
    assert_eq!(r.extra["busy"], false);
    let held = crate::transaction::Store::open(&l.root, &l.security).unwrap();
    let mut r = report();
    status::run(&l, &mut r).unwrap();
    assert_eq!(r.extra["busy"], true);
    drop(held);
    let empty = empty_node(&node.base, "empty");
    assert_eq!(status::node(&layout(&empty))["state"], "empty");
    assert_eq!(status::node(&layout(&node.base.join("absent")))["state"], "absent");
}

#[test]
fn persisted_paths_follow_the_installation_across_roots_and_systems() {
    let to = Path::new("/srv/buckyos");
    assert_eq!(
        scope::relocate("/opt/buckyos/data/home/a/s1", "/opt/buckyos", to),
        Some(to.join("data").join("home").join("a").join("s1"))
    );
    assert_eq!(scope::relocate("/opt/buckyos2/x", "/opt/buckyos", to), None);
    assert_eq!(
        scope::relocate(r"c:\Users\Bob\AppData\Roaming\buckyos\data\x", r"C:\Users\Bob\AppData\Roaming\buckyos", to),
        Some(to.join("data").join("x"))
    );
    assert_eq!(scope::relocate("/opt/buckyos/../etc", "/opt/buckyos", to), None);

    let node = activated();
    let agent = node.root.join("data/home/alice/agents/a1");
    let layout_a = libopendan::state::AgentLayout::new(&agent);
    fs::create_dir_all(layout_a.sessions_dir()).unwrap();
    let old = r"C:\Users\Bob\AppData\Roaming\buckyos";
    let inside = format!(r"{old}\data\home\alice\agents\a1\sessions\s1");
    write(&layout_a.registry_entry("s1"), serde_json::to_vec(&json!({"session_id": "s1", "location": inside})).unwrap());
    write(&layout_a.registry_entry("s2"), serde_json::to_vec(&json!({"session_id": "s2", "location": r"D:\work\s2"})).unwrap());
    let binding = agent.join("sessions/s1").join(libopendan::protocol::STATE_DIR).join(libopendan::protocol::BINDING_FILE);
    write(&binding, "{}");
    write(
        &agent.join("state/workspaces/ws-1.json"),
        serde_json::to_vec(&json!({"location": {"directory": format!(r"{old}\data\home\alice\work")}})).unwrap(),
    );
    let mut manifest: Manifest = serde_json::from_value(json!({
        "schema": SCHEMA, "backup_id": "b", "level": "full", "state": "complete", "created_at": 0, "finished_at": 0,
        "owner": {"did": "", "public_key": {}}, "zone": {"did": "", "hostname": ""}, "device": {"name": "", "did": ""},
        "source": {"updater_build": "", "schemas": {}, "platform": "amd64-windows", "edition": "full", "root": old, "network": {}},
        "validated": true, "content": {"files": 0, "bytes": 0, "index_sha256": "", "areas": []}
    }))
    .unwrap();
    let mut warnings = Vec::new();
    let mut ctx = convert::Convert {
        root: &node.root,
        manifest: &manifest,
        warnings: &mut warnings,
    };
    convert::agents(&mut ctx).unwrap();
    let entry = read_json(&layout_a.registry_entry("s1")).unwrap();
    assert_eq!(entry["location"], scope::native(&agent.join("sessions").join("s1")));
    assert!(!binding.exists(), "the binding names the old runtime");
    assert!(layout_a.unreachable_mark("s2").exists());
    assert_eq!(
        read_json(&agent.join("state/workspaces/ws-1.json")).unwrap()["location"]["directory"],
        scope::native(&node.root.join("data").join("home").join("alice").join("work"))
    );
    assert!(warnings.iter().any(|w| w.contains(r"D:\work\s2")));
    manifest.source.root = scope::native(&node.root);
    manifest.source.platform = platform();
    let mut warnings = Vec::new();
    let mut ctx = convert::Convert {
        root: &node.root,
        manifest: &manifest,
        warnings: &mut warnings,
    };
    assert!(!ctx.moved());
    convert::executor_owner_agents(&mut ctx).unwrap();
    assert!(warnings.is_empty(), "same host keeps the executor settings");
}

#[test]
fn verify_requests_every_available_address() {
    use std::io::{BufRead as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = io::BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue; // the TLS probe of the Zone's own address
            }
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = line.split(' ').nth(1).unwrap_or("/").to_string();
            let (code, body) = match path.as_str() {
                "/ok" => ("200 OK", "hello".to_string()),
                "/meta" => ("200 OK", r#"{"object_id":"b"}"#.to_string()),
                "/locked" => ("401 Unauthorized", String::new()),
                "/" => ("200 OK", String::new()),
                _ => ("404 Not Found", String::new()),
            };
            let mut s = stream;
            let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let node = activated();
    let backup = exported(&node);
    let url = |p: &str| format!("http://127.0.0.1:{port}{p}");
    let mut meta = buckyos_api::backup_checklist::ChecklistExpect::ok();
    meta.json.insert("/object_id".into(), json!("a"));
    let mut locked = buckyos_api::backup_checklist::ChecklistExpect::ok();
    locked.status = vec![200, 401];
    let mut sized = buckyos_api::backup_checklist::ChecklistExpect::ok();
    sized.size = Some(5);
    use buckyos_api::backup_checklist::{ChecklistCategory as C, ChecklistExpect as E, ChecklistItem as I};
    let items = vec![
        I { category: C::Public, url: url("/ok"), expect: sized, label: None },
        I { category: C::Share, url: url("/locked"), expect: locked, label: None },
        I { category: C::Share, url: url("/meta"), expect: meta, label: Some("a share".into()) },
        I { category: C::Ndn, url: url("/missing"), expect: E::ok(), label: None },
        I { category: C::Share, url: url("/gone"), expect: E::gone("expired"), label: None },
    ];
    fs::write(backup.join(CHECKLIST), serde_json::to_vec(&json!({ "items": items })).unwrap()).unwrap();
    edit_manifest(&backup, |m| m["zone"]["hostname"] = format!("127.0.0.1:{port}").into());
    let mut r = report();
    let args = verify::Args {
        backup: backup.clone(),
        local: false,
        ca: None,
        wait_secs: 1,
    };
    let result = verify::run(&args, &mut r, &Ui::new(false));
    assert_eq!(status_of(result, &mut r), "verify_failed");
    let c = &r.extra["categories"];
    assert_eq!((c["public"]["passed"].as_u64(), c["public"]["total"].as_u64()), (Some(1), Some(1)));
    assert_eq!((c["share"]["passed"].as_u64(), c["share"]["skipped"].as_u64()), (Some(1), Some(1)));
    assert!(c["share"]["failed"][0]["reason"].as_str().unwrap().contains("/object_id"));
    assert_eq!(c["ndn"]["failed"][0]["reason"], "HTTP 404");
}

#[test]
fn another_edition_gets_the_device_document_signed_again_by_the_owner() {
    use name_lib::{DIDDocumentTrait, EncodedDocument};
    let node = activated();
    let backup = exported(&node);
    let target = empty_node(&node.base, "lite");
    write(&target.join("etc/product.json"), include_str!("../../../../product/lite.json"));
    let (status, r) = inspect(&backup, Some(&target));
    assert_eq!(status, "success", "{}", r.reason);
    let payload = r.extra["device_doc"].clone();
    assert_eq!(payload["support_container"], false);
    assert!(r.extra["conversions"].to_string().contains("signs the device document"));
    // Same edition: nothing to sign.
    assert!(inspect(&backup, Some(&empty_node(&node.base, "full"))).1.extra["device_doc"].is_null());

    let manifest: Manifest = serde_json::from_slice(&fs::read(backup.join(MANIFEST)).unwrap()).unwrap();
    let proof = node.base.join("proof.jwt");
    fs::write(&proof, sign(&node.key, &json!({"purpose": import::PROOF_PURPOSE, "backup_id": manifest.backup_id,
        "zone_did": manifest.zone.did, "owner_did": manifest.owner.did, "iat": now(), "exp": now() + 300}))).unwrap();
    let run = |doc: Option<&Path>| {
        let mut r = report();
        let args = import::Args {
            backup: backup.clone(),
            owner_proof: Some(proof.clone()),
            device_doc: doc.map(Path::to_path_buf),
            skip_owner_check: false,
            stop: false,
            start_after: false,
        };
        let s = status_of(import::run(&layout(&target), &args, &mut r, &Ui::new(false)), &mut r);
        (s, r)
    };
    let (status, r) = run(None);
    assert_eq!((status, r.recovery), ("device_doc_required", "unchanged"));
    assert_eq!(r.extra["device_doc"]["support_container"], false);

    let signed = node.base.join("device_doc.jwt");
    let mut renamed = payload.clone();
    renamed["name"] = "ood2".into();
    fs::write(&signed, sign(&node.key, &renamed)).unwrap();
    assert_eq!(run(Some(&signed)).0, "owner_mismatch");
    let (other, _) = name_lib::generate_ed25519_key_pair();
    fs::write(&signed, sign(&other, &payload)).unwrap();
    assert_eq!(run(Some(&signed)).0, "owner_mismatch");

    fs::write(&signed, sign(&node.key, &payload)).unwrap();
    let (status, r) = run(Some(&signed));
    assert_eq!(status, "success", "{}", r.reason);
    let installed = fs::read_to_string(target.join("local/identity/ood1.zone.example.org/device_doc.jwt")).unwrap();
    let key = jsonwebtoken::DecodingKey::from_jwk(&serde_json::from_value(node.jwk.clone()).unwrap()).unwrap();
    let doc = name_lib::DeviceDocument::decode(&EncodedDocument::from_str(installed).unwrap(), Some(&key)).unwrap();
    assert!(!doc.support_container);
    assert_eq!(doc.name, "ood1");
    let did_json = read_json(&target.join("local/identity/ood1.zone.example.org/did.json")).unwrap();
    assert_eq!(did_json["support_container"], false);
}

/// The reader schemas each released version wrote into its backups (`tests/released/<version>-schemas.json`).
fn released_schemas() -> Vec<(String, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/released");
    let mut out: Vec<(String, Value)> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), read_json(&p).unwrap()))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(out.iter().any(|(name, _)| name == "ver0-schemas.json"));
    out
}

/// A Workspace document, `ws_ver0aaaa`, and an aiworkspace data folder around it, as ver0 left them.
fn ver0_workspace_data(root: &Path) -> PathBuf {
    let data = root.join("data/aiworkspace");
    let dir = data.join("workspaces/ws_ver0aaaa");
    crate::readers::tests::ver0_workspace(&dir, "ws_ver0aaaa");
    for (name, version, ddl) in [
        ("sessions.sqlite", 1i64, include_str!("../../../../frame/aiworkspace/store/src/session/sessions.sql")),
        ("users.sqlite", 1, include_str!("../../../../frame/aiworkspace/store/src/users.sql")),
        ("library.sqlite", i64::from(aiworkspace_store::library::SCHEMA_VERSION), aiworkspace_store::library::DDL),
    ] {
        let db = rusqlite::Connection::open(data.join(name)).unwrap();
        db.execute_batch(ddl).unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
    }
    dir
}

fn assert_ver0_workspace_converted(source: &Path, target: &Path) {
    let (version, values) = crate::readers::tests::workspace_state(
        &target.join("data/aiworkspace/workspaces/ws_ver0aaaa/doc.sqlite"),
    );
    assert_eq!(version, "1.5");
    assert_eq!(values, json!({"title": "门票", "price": "30.00", "n": 2}), "the formula cell is empty, the others stay");
    let local = rusqlite::Connection::open(target.join("data/aiworkspace/workspaces/ws_ver0aaaa/local.sqlite")).unwrap();
    assert_eq!(local.query_row("SELECT count(*) FROM macro_releases", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    for name in ["library.sqlite", "users.sqlite", "sessions.sqlite"] {
        let file = |root: &Path| fs::read(root.join("data/aiworkspace").join(name)).unwrap();
        assert_eq!(file(target), file(source), "{name}");
    }
}

#[test]
fn ver0_workspace_backup_is_migrated_on_restore() {
    let node = activated();
    ver0_workspace_data(&node.root);
    let backup = exported(&node);
    edit_manifest(&backup, |m| {
        m["source"]["build"] = "0+build261207".into();
        m["source"]["schemas"]["aiworkspace"] = crate::readers::AIWORKSPACE_VER0.into();
    });
    let (status, r) = inspect(&backup, None);
    assert_eq!(status, "success", "{}", r.reason);
    assert!(r.extra["modules"].as_array().unwrap().iter().any(|m| m["id"] == "aiworkspace" && m["action"] == "convert"));
    let target = empty_node(&node.base, "target");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{}", r.reason);
    assert_ver0_workspace_converted(&node.root, &target);

    edit_manifest(&backup, |m| {
        m["source"]["schemas"]["aiworkspace"] = "format 0.9, doc 7, local 1, library 2, users 1, sessions 1".into();
    });
    let (status, r) = inspect(&backup, None);
    assert_eq!((status, r.module.as_str()), ("unsupported_schema", "aiworkspace"));
}

/// A backup brings back an older state under keys clients have seen since.
#[test]
fn buckets_are_new_instances_after_a_restore() {
    let node = activated();
    let index = crate::readers::tests::ver0_bucket_index(&node.root);
    let tx = index.unchecked_transaction().unwrap();
    tx.execute_batch(bucket_store::db::SCHEMA).unwrap();
    bucket_store::restart_instances(&tx, 1).unwrap();
    tx.pragma_update(None, "user_version", bucket_store::INDEX_SCHEMA_VERSION).unwrap();
    tx.commit().unwrap();
    let epochs = |db: &rusqlite::Connection| -> Vec<(String, String)> {
        db.prepare("SELECT epoch, history FROM bucket_instances ORDER BY bucket_id").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    let before = epochs(&index);
    drop(index);
    let backup = exported(&node);
    let target = empty_node(&node.base, "target");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{}", r.reason);
    let restored = rusqlite::Connection::open(target.join("data/nfs-server/bucket-index.db")).unwrap();
    let after = epochs(&restored);
    assert_eq!(after.len(), before.len());
    assert!(after.iter().all(|(epoch, history)| history == "partial" && before.iter().all(|(old, _)| old != epoch)));
    assert_eq!(crate::readers::tests::key_states(&restored).len(), 3);
}

/// What Apps may read is chosen again after a restore; shared links go on working.
#[test]
fn folders_given_to_apps_end_with_a_restore_and_links_do_not() {
    let node = activated();
    let db = crate::readers::tests::ver0_filedb(&node.root);
    db.execute_batch(
        r#"ALTER TABLE grants ADD COLUMN issuer TEXT;
           ALTER TABLE grants ADD COLUMN app_instance TEXT;
           CREATE INDEX idx_share_ops_share ON share_operations(share_id);
           UPDATE share_operations SET input_json=json_set(input_json, '$.input_version', 2, '$.source_kind', 'path');
           INSERT INTO grants(cap_id,token_hash,subtree,ops_json,expires_at,created_at,issuer,app_instance) VALUES
             ('cap_app','','cyfs:///home/alice/photos','["list","read"]',9999999999,1,'alice','luz@alice');
           PRAGMA user_version=2;"#,
    )
    .unwrap();
    drop(db);
    let backup = exported(&node);
    let target = empty_node(&node.base, "target");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{}", r.reason);
    let warnings = r.extra.get("warnings").cloned().unwrap_or_default().to_string();
    assert!(warnings.contains("1 folders have to be chosen again") && warnings.contains("1 shared links"), "{warnings}");
    let db = rusqlite::Connection::open(target.join("data/.fsdb/filedb.sqlite")).unwrap();
    let revoked = crate::readers::tests::rows(&db, "SELECT cap_id, revoked FROM grants ORDER BY 1");
    assert_eq!(serde_json::json!(revoked), json!([["cap_app", 1], ["cap_dir", 0], ["cap_link", 0]]));
}

/// Every reader whose schema a released version wrote differently is converted on restore. A reader whose
/// `schema` changed needs a branch in `inspect::modules` (Node Updater 设计 §5).
#[test]
fn every_released_manifest_is_restorable() {
    let node = activated();
    let backup = exported(&node);
    let mut manifest: Manifest = serde_json::from_value(read_json(&backup.join(MANIFEST)).unwrap()).unwrap();
    let local = reader_schemas();
    manifest.source.build = Some("0+build261207".into());
    for (name, schemas) in released_schemas() {
        manifest.source.schemas = schemas.clone();
        let modules = inspect::modules(&manifest);
        assert_eq!(modules.len(), schemas.as_object().unwrap().len(), "{name}");
        for m in &modules {
            let differs = local.get(m["id"].as_str().unwrap()) != Some(&m["source"]);
            let expected = if differs { "convert" } else { "same" };
            assert_eq!(m["action"], expected, "{name}: {m}");
        }
        if name == "ver0-schemas.json" {
            let mut converted: Vec<&str> = modules
                .iter()
                .filter(|m| m["action"] == "convert")
                .map(|m| m["id"].as_str().unwrap())
                .collect();
            converted.sort();
            assert_eq!(converted, ["agent-storage", "aicc", "aiworkspace", "application-config", "msg-center", "nfs-metadata", "nfs-server", "service-settings"]);
        }
    }
}

/// One ver0 backup with every format 0.7.1 converts: aiworkspace settings v1, the versioned package paths,
/// msg-center 13, AICC 11, a 1.0 Workspace in use and in the trash, and executor records with a `baseline`.
#[test]
fn a_ver0_backup_with_every_old_format_is_restored_in_one_import() {
    use crate::readers::tests::{ver0_executor_records, ver0_workspace, without_baselines, VER0_INSTALL_SETTINGS};

    let node = activated();
    let root = &node.root;
    let db = sled::open(root.join("local/system_config")).unwrap();
    db.insert("services/aiworkspace/settings", json!({"schema": "buckyos.aiworkspace.settings.v1", "max_asset_bytes": 32 << 20, "max_ops": 456}).to_string().as_bytes()).unwrap();
    db.insert("system/install_settings", VER0_INSTALL_SETTINGS.as_bytes()).unwrap();
    let executors = ver0_executor_records();
    for (key, value) in &executors {
        db.insert(key.as_str(), value.to_string().as_bytes()).unwrap();
    }
    db.flush().unwrap();
    drop(db);

    fs::create_dir_all(root.join("data/msg-center")).unwrap();
    let messages = rusqlite::Connection::open(root.join("data/msg-center/msg-center-main.db")).unwrap();
    for ddl in [
        buckyos_api::MSG_CENTER_RDB_SCHEMA_SQLITE,
        include_str!("../../../../frame/msg_center/src/groups.sql"),
        include_str!("../../../../frame/msg_center/src/notify.sql"),
        "PRAGMA user_version=13; INSERT INTO group_states VALUES('g','history')",
    ] {
        messages.execute_batch(ddl).unwrap();
    }
    drop(messages);

    fs::create_dir_all(root.join("data/aicc")).unwrap();
    let aicc = rusqlite::Connection::open(root.join("data/aicc/aicc-usage-log.db")).unwrap();
    for ddl in [
        include_str!("../../../../frame/aicc/src/storage/schema.sql"),
        include_str!("../../../../frame/aicc/src/storage/policy.sql"),
        include_str!("../../../../frame/aicc/src/storage/voice.sql"),
        "INSERT INTO aicc_schema_meta VALUES ('aicc',11,0)",
    ] {
        aicc.execute_batch(ddl).unwrap();
    }
    let binding = json!({
        "runtime_generation": 1, "origin_provider": "openai", "exact_model": "sora-2@openai-video",
        "provider_model_id": "sora-2", "provider_instance_name": "openai-video",
        "protocol_adapter_id": "openai-videos", "operation": "videos.create",
        "api_type": "video.generate", "remote_task_id": "video_1", "result_artifacts": {},
        "cancel_supported": true, "resume": null, "pricing": null, "reported_cost_currency": null
    });
    let record = json!({
        "scope": {"tenant_id": "tenant-a", "method": "video.generate", "key": "task-1"},
        "usage_event_id": "usage-1", "trace_id": null, "user_id": "alice", "caller_app_id": "app-a",
        "request_model": "video.generate", "body_fingerprint": "fp", "task_id": "task-1",
        "event_ref": "task-1/events", "state": "running", "output": null, "error": null,
        "created_at_ms": 1, "expires_at_ms": 2, "binding": binding
    });
    aicc.execute(
        "INSERT INTO aicc_execution_record VALUES ('tenant-a','video.generate','task-1','task-1','fp','running',?1,1,2)",
        [record.to_string()],
    )
    .unwrap();
    drop(aicc);

    drop(crate::readers::tests::ver0_bucket_index(root));
    drop(crate::readers::tests::ver0_filedb(root));

    ver0_workspace_data(root);
    ver0_workspace(&root.join("data/aiworkspace/trash/ws_ver0bbbb-1765000000000"), "ws_ver0bbbb");

    let backup = exported(&node);
    let ver0 = released_schemas().into_iter().find(|(name, _)| name == "ver0-schemas.json").unwrap().1;
    edit_manifest(&backup, |m| {
        m["source"]["build"] = "0+build261207".into();
        m["source"]["schemas"] = ver0;
    });
    let (status, r) = inspect(&backup, None);
    assert_eq!(status, "success", "{}", r.reason);
    let target = empty_node(&node.base, "target");
    let (status, r) = import(&target, &backup);
    assert_eq!(status, "success", "{}", r.reason);

    let config = system_config::sled_provider::SledStore::open_existing(&target.join("local/system_config"))
        .unwrap()
        .snapshot()
        .unwrap();
    let value = |key: &str| -> Value { serde_json::from_slice(&config[key.as_bytes()]).unwrap() };
    let settings = buckyos_api::AiWorkspaceSettings::parse(&value("services/aiworkspace/settings").to_string()).unwrap();
    assert_eq!((settings.max_asset_bytes, settings.max_ops), (buckyos_api::AiWorkspaceSettings::default().max_asset_bytes, 456));
    let packages = value("system/install_settings");
    assert_eq!(packages["agent_templates"]["jarvis.buckyos.bns.did"]["pikg_path"], "data/cache/jarvis.buckyos.bns.did.pikg");
    assert_eq!(packages["pre_install_apps"]["text-editor.buckyos.bns.did"]["pikg_path"], "data/cache/text-editor.buckyos.bns.did.pikg");
    for (key, record) in &executors {
        let mut expected = without_baselines(record);
        if key == "nodes/ood1/settings" {
            // the source's host execution settings stay with the source computer (`executor_owner_agents`)
            expected["executor"].as_object_mut().unwrap().remove("owner_agents");
        }
        assert_eq!(value(key), expected, "{key}");
    }

    let messages = rusqlite::Connection::open(target.join("data/msg-center/msg-center-main.db")).unwrap();
    let version: u64 = messages.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
    assert_eq!(version, buckyos_api::MSG_CENTER_RDB_SCHEMA_VERSION);
    let aicc = rusqlite::Connection::open(target.join("data/aicc/aicc-usage-log.db")).unwrap();
    let raw: String = aicc.query_row("SELECT record_json FROM aicc_execution_record", [], |r| r.get(0)).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&raw).unwrap()["binding"]["origin_model"], "sora-2");

    let index = rusqlite::Connection::open(target.join("data/nfs-server/bucket-index.db")).unwrap();
    assert_eq!(crate::readers::tests::key_states(&index).len(), 3);
    let files = rusqlite::Connection::open(target.join("data/.fsdb/filedb.sqlite")).unwrap();
    assert_eq!(files.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), 2);

    assert_ver0_workspace_converted(root, &target);
    let (version, values) = crate::readers::tests::workspace_state(
        &target.join("data/aiworkspace/trash/ws_ver0bbbb-1765000000000/doc.sqlite"),
    );
    assert_eq!((version.as_str(), values), ("1.5", json!({"title": "门票", "price": "30.00", "n": 2})));
}
