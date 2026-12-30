use super::*;
use buckyos_api::*;
use rusqlite::Connection;
use system_config::sled_provider::SledStore;
use tempfile::tempdir;

fn current_system_config(path: &Path) -> sled::Db {
    super::ver0_system_config(path)
}

fn run(root: &Path, work: &Path) -> Result<Vec<Change>, Failure> {
    prepare(root, &root.join("security"), work).map(|result| result.changes)
}

fn database(root: &Path, path: &str, ddl: &str) -> Connection {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = Connection::open(path).unwrap();
    db.execute_batch(ddl).unwrap();
    db
}

/// `boot/config` as the scheduler writes it at activation.
fn zone_config() -> Vec<u8> {
    let owner_key = serde_json::from_value(serde_json::json!({
        "kty": "OKP", "crv": "Ed25519", "x": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    }))
    .unwrap();
    let zone = name_lib::ZoneDocument::new(
        name_lib::DID::new("web", "zone.example.org"),
        name_lib::DID::new("bns", "alice"),
        owner_key,
    );
    serde_json::to_vec(&ZoneConfig::new(serde_json::to_string(&zone).unwrap())).unwrap()
}

#[test]
fn fresh_install_does_not_create_data_areas() {
    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    assert!(run(root.path(), work.path()).unwrap().is_empty());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

fn aicc_execution_record(task: &str, state: &str, binding: serde_json::Value) -> String {
    serde_json::json!({
        "scope": {"tenant_id": "tenant-a", "method": "video.generate", "key": task},
        "usage_event_id": format!("usage-{task}"), "trace_id": null, "user_id": "alice",
        "caller_app_id": "app-a", "request_model": "video.generate", "body_fingerprint": "fp",
        "task_id": task, "event_ref": format!("{task}/events"), "state": state,
        "binding": binding, "output": null, "error": null,
        "created_at_ms": 1, "expires_at_ms": 2
    })
    .to_string()
}

fn aicc_v11_binding(instance: &str, model: &str) -> serde_json::Value {
    serde_json::json!({
        "runtime_generation": 1, "origin_provider": "openai", "exact_model": format!("{model}@{instance}"),
        "provider_model_id": model, "provider_instance_name": instance,
        "protocol_adapter_id": "openai-videos", "operation": "videos.create", "api_type": "video.generate",
        "remote_task_id": "video_1", "result_artifacts": {}, "cancel_supported": true,
        "resume": null, "pricing": null, "reported_cost_currency": null
    })
}

/// ver0's bucket index: a documents bucket with a live key, a rewritten one, a deleted one and one
/// whose history alone is left, and a cache bucket, whose keys are not recorded.
pub(crate) fn ver0_bucket_index(root: &Path) -> Connection {
    let new_tables = |sql: &str| sql.contains(" bucket_instances") || sql.contains(" bucket_key_states");
    let ddl: String = bucket_store::db::SCHEMA.split_inclusive(";\n").filter(|s| !new_tables(s)).collect();
    let db = database(root, "data/nfs-server/bucket-index.db", &ddl);
    db.execute_batch(
        "INSERT INTO buckets(bucket_id,kind,data_policy,scope,appid,owner,name,version_seq,created_at) VALUES
           ('user/notes/alice/library','data','documents','user','notes','alice','library',7,1),
           ('zone/notes/_/thumbs','data','cache','zone','notes','_','thumbs',1,1);
         INSERT INTO bindings(bucket_id,key,version,is_current,is_delete_marker,obj_id,created_at,created_by) VALUES
           ('user/notes/alice/library','a',2,1,0,'cyfile:aa',1,'alice'),
           ('user/notes/alice/library','b',3,0,0,'cyfile:bb',1,'alice'),
           ('user/notes/alice/library','b',9,1,0,'cyfile:cc',1,'alice'),
           ('user/notes/alice/library','c',4,0,0,'cyfile:dd',1,'alice'),
           ('user/notes/alice/library','c',5,1,1,NULL,1,'alice'),
           ('user/notes/alice/library','d',6,0,0,'cyfile:ee',1,'alice'),
           ('zone/notes/_/thumbs','t',1,1,0,'cyfile:ff',1,'notes');",
    )
    .unwrap();
    db
}

const FILEDB: [&str; 5] = [
    include_str!("../../../../frame/nfs_server/src/filedb.sql"),
    include_str!("../../../../frame/nfs_server/src/share/share.sql"),
    include_str!("../../../../frame/nfs_server/src/ndm/ndm.sql"),
    include_str!("../../../../frame/nfs_server/src/preview/preview.sql"),
    include_str!("../../../../frame/nfs_server/src/archive/password.sql"),
];

/// ver0's file metadata: a link share with its operation, a handoff, and a folder credential that
/// names neither who issued it nor which App it was for.
pub(crate) fn ver0_filedb(root: &Path) -> Connection {
    let ddl = FILEDB.join("\n");
    let index = "CREATE INDEX IF NOT EXISTS idx_share_ops_share ON share_operations(share_id);\n";
    let columns = ",\n  issuer TEXT,\n  app_instance TEXT";
    assert!(ddl.contains(index) && ddl.contains(columns));
    let db = database(root, "data/.fsdb/filedb.sqlite", &ddl.replace(index, "").replace(columns, ""));
    db.execute_batch(
        r#"INSERT INTO grants(cap_id,token_hash,subtree,ops_json,audience,expires_at,revoked,created_at) VALUES
             ('cap_link','aa','obj:cyfile:aa','["read","list"]',NULL,NULL,0,1),
             ('cap_dir','bb','cyfs:///home/alice/photos','["read","list"]','app:luz@alice',NULL,0,1);
           INSERT INTO share_versions(obj_id,obj_type,root_name,total_size,item_count,source_path,prepared_at) VALUES
             ('cyfile:aa','cyfile','report.txt',5,1,'cyfs:///home/alice/report.txt',1);
           INSERT INTO shares(share_id,kind,owner_user_id,title,obj_id,source_path,cap_id,status,created_at,updated_at) VALUES
             ('sh_link','link','alice','report.txt','cyfile:aa','cyfs:///home/alice/report.txt','cap_link','active',1,1),
             ('sh_post','app_delivery','alice','report.txt','cyfile:aa','cyfs:///home/alice/report.txt',NULL,'active',1,1);
           INSERT INTO share_link_policy(share_id,access) VALUES('sh_link','holder');
           INSERT INTO share_deliveries(share_id,target_app,handoff_at,delivery_state) VALUES('sh_post','messagehub',1,'handed_off');
           INSERT INTO share_operations(operation_id,intent,owner_user_id,actor_user_id,input_json,idempotency_key,share_id,state,created_at,updated_at) VALUES
             ('op_link','create_link','alice','alice','{"intent":"create_link","source":{"path":"home/alice/report.txt"},"title":null,"policy":{"access":"holder","expires_at":null,"allow_download":true,"password_hash":null},"target_app":null,"plan_fingerprint":"f","digest":"d1"}','k1','sh_link','completed',1,1),
             ('op_post','app_handoff','alice','alice','{"intent":"app_handoff","source":{"path":"home/alice/report.txt"},"title":null,"policy":null,"target_app":"messagehub","plan_fingerprint":"f","digest":"d2"}','k2','sh_post','completed',1,1);
           PRAGMA user_version=1;"#,
    )
    .unwrap();
    db
}

/// Every row of `sql`, as JSON values.
pub(crate) fn rows(db: &Connection, sql: &str) -> Vec<Vec<serde_json::Value>> {
    use rusqlite::types::ValueRef;
    let mut stmt = db.prepare(sql).unwrap();
    let columns = stmt.column_count();
    stmt.query_map([], |r| {
        (0..columns)
            .map(|i| {
                Ok(match r.get_ref(i)? {
                    ValueRef::Null => serde_json::Value::Null,
                    ValueRef::Integer(n) => n.into(),
                    v => v.as_str().unwrap().into(),
                })
            })
            .collect()
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn ver0_file_metadata_keeps_its_shares_and_gives_no_app_a_folder() {
    let root = tempdir().unwrap();
    let db = ver0_filedb(root.path());
    let path = root.path().join("data/.fsdb/filedb.sqlite");
    let work = tempdir().unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    let staged = changes.iter().find(|c| c.target == path).unwrap().staged.clone().unwrap();
    let new = Connection::open(&staged).unwrap();
    for same in [
        "SELECT cap_id, token_hash, subtree, ops_json, audience, expires_at, revoked, created_at FROM grants ORDER BY 1",
        "SELECT * FROM shares ORDER BY 1",
        "SELECT * FROM share_versions ORDER BY 1",
        "SELECT * FROM share_deliveries ORDER BY 1",
        "SELECT operation_id, idempotency_key, json_remove(input_json, '$.input_version', '$.source_kind') FROM share_operations ORDER BY 1",
    ] {
        assert_eq!(rows(&new, same), rows(&db, same), "{same}");
    }
    let added = rows(&new, "SELECT json_extract(input_json, '$.input_version'), json_extract(input_json, '$.source_kind'), json_extract(input_json, '$.handoff_deadline') FROM share_operations");
    assert_eq!(serde_json::json!(added), serde_json::json!([[2, "path", null], [2, "path", null]]));
    assert_eq!(rows(&new, "SELECT cap_id FROM grants WHERE issuer IS NOT NULL OR app_instance IS NOT NULL").len(), 0);
    drop(new);

    fs::copy(&staged, &path).unwrap();
    assert!(run(root.path(), tempdir().unwrap().path()).unwrap().is_empty());
    let db = Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA user_version=1").unwrap();
    assert!(run(root.path(), tempdir().unwrap().path()).unwrap_err().unsupported, "1 with the new columns was never released");
}

/// `(key, revision, state)` of every recorded key.
pub(crate) fn key_states(db: &Connection) -> Vec<(String, i64, String)> {
    db.prepare("SELECT key, revision, state FROM bucket_key_states ORDER BY key").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
}

#[test]
fn a_ver0_bucket_index_gets_instances_and_the_states_it_can_prove() {
    let root = tempdir().unwrap();
    let db = ver0_bucket_index(root.path());
    let work = tempdir().unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    let path = root.path().join("data/nfs-server/bucket-index.db");
    let staged = changes.iter().find(|c| c.target == path).unwrap().staged.clone().unwrap();
    let new = Connection::open(&staged).unwrap();
    let state = |key: &str, revision, state: &str| (key.to_string(), revision, state.to_string());
    assert_eq!(key_states(&new), [state("a", 10, "live"), state("b", 11, "live"), state("c", 12, "deleted")]);
    let instances: Vec<(String, String, i64)> = new
        .prepare("SELECT i.epoch, i.history, b.version_seq FROM buckets b JOIN bucket_instances i USING(bucket_id) ORDER BY b.bucket_id").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(instances.iter().map(|(_, h, seq)| (h.as_str(), *seq)).collect::<Vec<_>>(), [("partial", 12), ("partial", 1)]);
    assert_ne!(instances[0].0, instances[1].0);
    let bindings = |db: &Connection| -> Vec<(String, i64, i64)> {
        db.prepare("SELECT key, version, is_current FROM bindings ORDER BY 1, 2").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(bindings(&new), bindings(&db));
    drop(new);
    bucket_store::IndexDb::open(&staged).unwrap();
    assert!(bucket_store::IndexDb::open(&path).is_err(), "the service does not upgrade by itself");

    fs::copy(&staged, &path).unwrap();
    assert!(run(root.path(), tempdir().unwrap().path()).unwrap().is_empty());
    let db = Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA user_version=0").unwrap();
    assert!(run(root.path(), tempdir().unwrap().path()).unwrap_err().unsupported, "0 with the new tables was never released");
}

#[test]
fn aicc_11_bindings_pin_the_origin_model_of_their_last_inventory() {
    let root = tempdir().unwrap();
    let db = database(
        root.path(),
        "data/aicc/aicc-usage-log.db",
        include_str!("../../../../frame/aicc/src/storage/schema.sql"),
    );
    db.execute_batch(include_str!("../../../../frame/aicc/src/storage/policy.sql"))
        .unwrap();
    db.execute_batch(include_str!("../../../../frame/aicc/src/storage/voice.sql"))
        .unwrap();
    db.execute("INSERT INTO aicc_schema_meta VALUES ('aicc',11,0)", []).unwrap();
    let snapshot = serde_json::json!({"models": [
        {"provider_model_id": "sora-2", "origin_model_id": "sora-2-2026"},
        {"provider_model_id": "sora-2-pro", "origin_model_id": "sora-2-pro"}
    ]});
    db.execute(
        "INSERT INTO aicc_provider_inventory_lkgs VALUES ('openai-video',1,'openai','openai-videos','fp',1,NULL,1,?1,'sha',1,1)",
        [snapshot.to_string()],
    )
    .unwrap();
    for (task, state, binding) in [
        ("running", "running", aicc_v11_binding("openai-video", "sora-2")),
        ("queued", "queued", aicc_v11_binding("openai-video", "sora-3")),
        ("other-instance", "submitted", aicc_v11_binding("openai-other", "sora-2")),
        ("finished", "succeeded", aicc_v11_binding("openai-video", "sora-2-pro")),
        ("unbound", "failed", serde_json::Value::Null),
    ] {
        db.execute(
            "INSERT INTO aicc_execution_record VALUES ('tenant-a','video.generate',?1,?1,'fp',?2,?3,1,2)",
            [task, state, &aicc_execution_record(task, state, binding)],
        )
        .unwrap();
    }
    let original = fs::read(root.path().join("data/aicc/aicc-usage-log.db")).unwrap();

    let work = tempdir().unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].target, root.path().join("data/aicc/aicc-usage-log.db"));
    assert_eq!(fs::read(root.path().join("data/aicc/aicc-usage-log.db")).unwrap(), original);
    let staged = Connection::open(changes[0].staged.as_ref().unwrap()).unwrap();
    let version: i64 = staged
        .query_row("SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, ::aicc::STORAGE_SCHEMA_VERSION);
    let record = |task: &str| -> serde_json::Value {
        let raw: String = staged
            .query_row("SELECT record_json FROM aicc_execution_record WHERE task_id=?1", [task], |r| r.get(0))
            .unwrap();
        ::aicc::validate_persisted_json("aicc_execution_record", "record_json", &raw).unwrap();
        serde_json::from_str(&raw).unwrap()
    };
    for (task, origin) in [
        ("running", "sora-2-2026"),
        ("queued", "sora-3"),
        ("other-instance", "sora-2"),
        ("finished", "sora-2-pro"),
    ] {
        assert_eq!(record(task)["binding"]["origin_model"], origin, "{task}");
    }
    assert!(record("unbound")["binding"].is_null());
    drop(staged);

    db.execute("UPDATE aicc_schema_meta SET schema_version=?1", [::aicc::STORAGE_SCHEMA_VERSION])
        .unwrap();
    let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(err.unsupported && err.module == "aicc", "{err}");
    assert!(err.reason.contains("missing field `origin_model`"), "{err}");
}

#[test]
fn host_account_requires_its_inline_schema() {
    use buckyos_api::host_account::{HostAccountFile, HOST_ACCOUNT_FILE};

    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    let etc = root.path().join("etc");
    fs::create_dir(&etc).unwrap();
    let path = etc.join(HOST_ACCOUNT_FILE);
    let sidecar = etc.join("host_account.schema.json");
    let bytes = serde_json::to_vec(&HostAccountFile::V1 {
        account: "alice".into(),
    })
    .unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        serde_json::json!({"schema": "buckyos.host_account.v1", "account": "alice"})
    );
    fs::write(&path, &bytes).unwrap();
    assert!(run(root.path(), work.path()).unwrap().is_empty());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(!sidecar.exists());

    fs::write(sidecar, r#"{"schema_version":1}"#).unwrap();
    for invalid in [
        r#"{"account":"alice"}"#,
        r#"{"schema":"buckyos.host_account.v2","account":"alice"}"#,
        r#"{"schema":"buckyos.host_account.v1","account":"alice","extra":true}"#,
        r#"{"schema":"buckyos.host_account.v1","account":"alice","account":"root"}"#,
    ] {
        fs::write(&path, invalid).unwrap();
        let failure = run(root.path(), work.path()).unwrap_err();
        assert!(failure.unsupported && failure.module == "host-account");
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
    }
}

#[test]
fn aicc_requires_a_released_version_and_its_whole_layout() {
    let root = tempdir().unwrap();
    let db = database(
        root.path(),
        "data/aicc/aicc-usage-log.db",
        include_str!("../../../../frame/aicc/src/storage/schema.sql"),
    );
    db.execute("INSERT INTO aicc_schema_meta VALUES ('aicc',3,0)", [])
        .unwrap();
    // Pre-release builds wrote 3 to 10 and upgraded them on open. None is a released format.
    for version in 3..=10 {
        db.execute("UPDATE aicc_schema_meta SET schema_version=?1", [version])
            .unwrap();
        let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
        assert!(err.unsupported && err.module == "aicc", "{err}");
        assert!(err.reason.contains(&format!("actual schema {version}, target 12")), "{err}");
    }
    db.execute("UPDATE aicc_schema_meta SET schema_version=?1", [::aicc::STORAGE_SCHEMA_VERSION])
        .unwrap();
    let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(err.unsupported && err.module == "aicc", "the policy tables are missing");
    db.execute_batch(include_str!("../../../../frame/aicc/src/storage/policy.sql"))
        .unwrap();
    let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(err.unsupported && err.module == "aicc", "the voice table is missing");
    db.execute_batch(include_str!("../../../../frame/aicc/src/storage/voice.sql"))
        .unwrap();
    assert!(run(root.path(), tempdir().unwrap().path()).unwrap().is_empty());

    // The JSON AICC reads back is checked row by row. A finished execution is only
    // listed, so its record is not.
    db.execute_batch(
        "INSERT INTO aicc_policy_definition VALUES ('p1','P','owner','{}',1,1,0,'owner');
         INSERT INTO aicc_execution_record VALUES ('t','m','k','task1','fp','succeeded','{}',0,0);",
    )
    .unwrap();
    assert!(run(root.path(), tempdir().unwrap().path()).unwrap().is_empty());
    db.execute("UPDATE aicc_execution_record SET state='running'", []).unwrap();
    let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(err.unsupported && err.module == "aicc", "{err}");
    assert!(err.reason.contains("task1") && err.reason.contains("record_json"), "{err}");
    db.execute("DELETE FROM aicc_execution_record", []).unwrap();
    for body in [r#"{"retired":true}"#, r#"{"limits":"all"}"#] {
        db.execute("UPDATE aicc_policy_definition SET body_json=?1", [body]).unwrap();
        let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
        assert!(err.unsupported && err.reason.contains("p1"), "{err}");
    }
    db.execute("UPDATE aicc_policy_definition SET body_json=x'7b7d'", []).unwrap();
    let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(err.unsupported && err.reason.contains("not text"), "{err}");
    db.execute("DELETE FROM aicc_policy_definition", []).unwrap();
    assert!(run(root.path(), tempdir().unwrap().path()).unwrap().is_empty());
    db.execute("DELETE FROM aicc_schema_meta", []).unwrap();
    let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(err.unsupported && err.module == "aicc", "the version marker is missing");
}

#[test]
fn the_start_configuration_is_read_in_the_security_root_only() {
    let root = tempdir().unwrap();
    let probe = || run(root.path(), tempdir().unwrap().path());
    let active = root.path().join("security/start_config.json");
    fs::create_dir_all(active.parent().unwrap()).unwrap();
    fs::write(&active, br#"{"schema":"buckyos.start_config.v1"}"#).unwrap();
    assert!(probe().unwrap().is_empty());

    // Where pre-release builds kept it. Nothing is moved: the installation is refused.
    let pre_release = root.path().join("etc/start_config.json");
    fs::create_dir_all(pre_release.parent().unwrap()).unwrap();
    fs::write(&pre_release, br#"{"schema":"buckyos.start_config.v1"}"#).unwrap();
    let err = probe().unwrap_err();
    assert!(err.unsupported && err.module == "node-daemon", "{err}");
    assert!(err.area.ends_with("start_config.json") && err.reason.contains("pre-release"), "{err}");
    assert!(pre_release.is_file() && !root.path().join("security/start_config.legacy.json").exists());
    fs::remove_file(&pre_release).unwrap();

    for invalid in [b"{}".as_slice(), br#"{"schema":"buckyos.start_config.v0"}"#] {
        fs::write(&active, invalid).unwrap();
        let err = probe().unwrap_err();
        assert!(err.unsupported && err.module == "node-daemon", "{err}");
        assert_eq!(fs::read(&active).unwrap(), invalid);
    }
}

#[test]
fn the_control_library_requires_the_version_its_owner_creates() {
    use aiworkspace_store::library::{DDL, SCHEMA_VERSION};
    let root = tempdir().unwrap();
    let db = database(root.path(), "data/aiworkspace/library.sqlite", DDL);
    let probe = || run(root.path(), tempdir().unwrap().path());
    // 0: no marker. 1: the pre-release layout its owner used to upgrade on open.
    for version in [0, SCHEMA_VERSION - 1, SCHEMA_VERSION + 1] {
        db.pragma_update(None, "user_version", version).unwrap();
        let err = probe().unwrap_err();
        assert!(err.unsupported && err.module == "aiworkspace", "{err}");
    }
    db.pragma_update(None, "user_version", SCHEMA_VERSION).unwrap();
    assert!(probe().unwrap().is_empty());
    db.execute_batch("ALTER TABLE library_packages ADD COLUMN mode TEXT")
        .unwrap();
    let err = probe().unwrap_err();
    assert!(err.unsupported && err.module == "aiworkspace", "{err}");
}

#[test]
fn both_task_partitions_require_the_physical_version_and_full_schema() {
    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    let open = |partition: &str| {
        let path = format!("{partition}/task-manager/task-mgr-main.db");
        let db = database(root.path(), &path, TASK_MANAGER_RDB_SCHEMA_SQLITE);
        db.execute(
            "INSERT INTO task_store_meta VALUES ('schema_version',8)",
            [],
        )
        .unwrap();
        db
    };
    drop(open("data"));
    let local = open("local");
    assert!(run(root.path(), work.path()).unwrap().is_empty());
    local
        .execute("UPDATE task_store_meta SET meta_value=7", [])
        .unwrap();
    let err = run(root.path(), work.path()).unwrap_err();
    assert!(err.unsupported && err.reason.contains("7"));
    local
        .execute("UPDATE task_store_meta SET meta_value=8", [])
        .unwrap();
    local
        .execute_batch("ALTER TABLE task ADD COLUMN future TEXT")
        .unwrap();
    assert!(run(root.path(), work.path()).unwrap_err().unsupported);
}

#[test]
fn message_store_13_preserves_idempotency_rows_and_only_stages_the_version_change() {
    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    let rel = "data/msg-center/msg-center-main.db";
    let db = database(root.path(), rel, MSG_CENTER_RDB_SCHEMA_SQLITE);
    db.execute_batch(include_str!("../../../../frame/msg_center/src/groups.sql"))
        .unwrap();
    db.execute_batch(include_str!("../../../../frame/msg_center/src/notify.sql"))
        .unwrap();
    db.pragma_update(None, "user_version", 13).unwrap();
    let result = r#"{"ok":true, "msg_id":"msg:old", "deliveries":[]}"#;
    db.execute(
        "INSERT INTO msg_idempotency VALUES
         ('post_send','owner','request','msg:old','bucket','completed',?1,123,456,789)",
        [result],
    )
    .unwrap();
    let path = root.path().join(rel);
    let before = fs::read(&path).unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].target, path);
    assert_eq!(fs::read(&path).unwrap(), before);
    let staged = Connection::open(changes[0].staged.as_ref().unwrap()).unwrap();
    for (conn, expected) in [(&db, 13), (&staged, 14)] {
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, expected);
        let body: String = conn
            .query_row(
                "SELECT result_json FROM msg_idempotency
                 WHERE scope='post_send' AND owner_scope='owner' AND idempotency_key='request'
                   AND msg_id='msg:old' AND retention_key='bucket' AND state='completed'
                   AND created_at_ms=123 AND updated_at_ms=456 AND expires_at_ms=789",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(body, result);
    }
    for version in [12, 15] {
        db.pragma_update(None, "user_version", version).unwrap();
        let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
        assert!(err.unsupported && err.module == "msg-center", "{err}");
        assert!(err.reason.contains(&format!("schema {version}")), "{err}");
    }
    db.pragma_update(None, "user_version", 13).unwrap();
    db.execute_batch("DROP INDEX idx_msg_idempotency_expire")
        .unwrap();
    let before = fs::read(&path).unwrap();
    let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(
        err.unsupported && err.reason.contains("idx_msg_idempotency_expire"),
        "{err}"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn current_message_store_includes_wal_and_unversioned_store_is_rejected() {
    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    let rel = "data/msg-center/msg-center-main.db";
    let db = database(
        root.path(),
        rel,
        "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0",
    );
    for sql in [
        MSG_CENTER_RDB_SCHEMA_SQLITE,
        include_str!("../../../../frame/msg_center/src/groups.sql"),
        include_str!("../../../../frame/msg_center/src/notify.sql"),
    ] {
        db.execute_batch(sql).unwrap();
    }
    db.execute(
        "INSERT INTO group_states VALUES('g','legacy message body')",
        [],
    )
    .unwrap();
    let src = root.path().join(rel);
    let before = fs::read(&src).unwrap();
    let failed = run(root.path(), work.path()).unwrap_err();
    assert!(failed.unsupported && failed.reason.contains("schema 0"));
    db.pragma_update(None, "user_version", MSG_CENTER_RDB_SCHEMA_VERSION)
        .unwrap();
    assert!(run(root.path(), tempdir().unwrap().path())
        .unwrap()
        .is_empty());
    assert_eq!(before, fs::read(&src).unwrap());
    assert_eq!(
        db.query_row("SELECT state_json FROM group_states", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "legacy message body"
    );
    db.execute_batch("DROP TABLE notifies").unwrap();
    let error = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(error.unsupported && error.module == "msg-center");
}

#[test]
fn configuration_is_not_applied_if_later_storage_fails() {
    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    let path = root.path().join("local/system_config");
    let signed = zone_config();
    {
        let db = current_system_config(&path);
        db.insert(b"boot/config", signed.as_slice()).unwrap();
        db.flush().unwrap();
    }
    let data = root.path().join("data/.fsdb/filedb.sqlite");
    fs::create_dir_all(data.parent().unwrap()).unwrap();
    fs::write(&data, b"unknown persisted format").unwrap();
    let before = fs::read(path.join("db")).unwrap();
    assert_eq!(
        run(root.path(), work.path()).unwrap_err().module,
        "nfs-metadata"
    );
    assert_eq!(before, fs::read(path.join("db")).unwrap());
    fs::remove_file(data).unwrap();
    let work = tempdir().unwrap();
    assert!(run(root.path(), work.path()).unwrap().is_empty());
    let original = sled::open(path).unwrap();
    assert_eq!(
        original.get(b"boot/config").unwrap().as_deref(),
        Some(signed.as_slice())
    );
    assert!(original.scan_prefix("__meta/revision/").next().is_none());
}

#[test]
fn service_settings_require_the_owners_schema() {
    const KEY: &str = "services/aicc/settings";
    const SCHEMA: &str = "buckyos.aicc.settings.v1";
    let root = tempdir().unwrap();
    let path = root.path().join("local/system_config");
    let mut document = serde_json::json!({"providers": []});
    for version in [None, Some("unrecognized"), Some(SCHEMA)] {
        if let Some(version) = version {
            document["schema"] = serde_json::Value::from(version);
        }
        let db = current_system_config(&path);
        db.insert(KEY, document.to_string().as_bytes()).unwrap();
        db.flush().unwrap();
        drop(db);
        let result = run(root.path(), tempdir().unwrap().path());
        if version == Some(SCHEMA) {
            assert!(result.unwrap().is_empty());
        } else {
            let error = result.unwrap_err();
            assert!(error.unsupported && error.area == KEY);
        }
    }
}

fn set_config(root: &Path, key: &str, value: &[u8]) {
    let db = current_system_config(&root.join("local/system_config"));
    db.insert(key, value).unwrap();
    db.flush().unwrap();
}

#[test]
fn domain_hosting_requires_its_schema_version() {
    let hosting = |version: serde_json::Value, mode: &str| {
        serde_json::json!({
            "schema_version": version, "mode": mode, "certificate": "upload",
            "domain": "home.example.com",
        })
    };
    let mut unversioned = hosting(1.into(), "sn");
    unversioned.as_object_mut().unwrap().remove("schema_version");
    let mut extended = hosting(1.into(), "sn");
    extended["token"] = "x".into();
    for (value, accepted) in [
        (hosting(1.into(), "sn"), true),
        (hosting(1.into(), "manual"), true),
        (unversioned, false),
        (hosting(0.into(), "sn"), false),
        (hosting(2.into(), "sn"), false),
        (hosting(1.into(), "dns_api"), false),
        (hosting(1.into(), "future"), false),
        (extended, false),
    ] {
        let root = tempdir().unwrap();
        set_config(root.path(), DOMAIN_HOSTING_KEY, value.to_string().as_bytes());
        match run(root.path(), tempdir().unwrap().path()) {
            Ok(changes) => assert!(accepted && changes.is_empty(), "{value}"),
            Err(e) => assert!(
                !accepted
                    && e.unsupported
                    && e.module == "kernel-config"
                    && e.area == DOMAIN_HOSTING_KEY,
                "{value}: {e}"
            ),
        }
    }
}

#[test]
fn only_the_dns_credential_in_use_is_read_and_its_secret_is_not_reported() {
    const TOKEN: &str = "top-secret-token";
    let root = tempdir().unwrap();
    let hosting = |credential: &str| {
        serde_json::json!({
            "schema_version": 1, "mode": "dns_api", "certificate": "acme",
            "domain": "home.example.com", "provider": "cloudflare", "credential_id": credential,
        })
        .to_string()
    };
    let probe = || run(root.path(), tempdir().unwrap().path());
    let security = root.path().join("security");
    let path = cyfs_dns_provider::credential_path(&security, "home-1").unwrap();

    let unused = cyfs_dns_provider::credential_path(&security, "unused").unwrap();
    fs::create_dir_all(unused.parent().unwrap()).unwrap();
    fs::write(&unused, "not a credential").unwrap();
    assert!(probe().unwrap().is_empty());

    set_config(root.path(), DOMAIN_HOSTING_KEY, hosting("home-1").as_bytes());
    assert!(probe().unwrap().is_empty());

    cyfs_dns_provider::save_credential(
        &path,
        &cyfs_dns_provider::DnsCredential {
            provider: "cloudflare".into(),
            fields: BTreeMap::from([("api_token".into(), TOKEN.into())]),
            endpoint: None,
        },
    )
    .unwrap();
    let current = fs::read_to_string(&path).unwrap();
    assert!(probe().unwrap().is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), current);

    for invalid in [
        current.replace("buckyos.dns_credential.v1", "buckyos.dns_credential.v2"),
        current.replace("\"schema\"", "\"other\""),
        current.replace("\"cloudflare\"", "\"retired-service\""),
        current.replace("\"api_token\"", "\"renamed_field\""),
        current[..current.len() - 2].to_string(),
    ] {
        fs::write(&path, &invalid).unwrap();
        let failure = probe().unwrap_err();
        assert!(
            failure.unsupported
                && failure.module == "dns-credential"
                && failure.area == path.display().to_string(),
            "{failure}"
        );
        assert!(!failure.to_string().contains(TOKEN), "{failure}");
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
    }

    #[cfg(unix)]
    {
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&unused, &path).unwrap();
        assert!(probe().unwrap_err().reason.contains("symbolic link"));
    }
    set_config(root.path(), DOMAIN_HOSTING_KEY, hosting("../home-1").as_bytes());
    let failure = probe().unwrap_err();
    assert!(failure.unsupported && failure.area == DOMAIN_HOSTING_KEY, "{failure}");
}

#[test]
fn login_sources_and_account_bindings_are_verified_without_reporting_them() {
    use serde_json::json;
    const ISSUER: &str = "https://accounts.google.com";
    let did = "did:web:alice.google.com";
    let subject_key = oauth_subject_key(ISSUER, "stable-alice");
    let subject = |sub: &str| {
        json!({
            "identity": {
                "source_id": "google", "issuer": ISSUER, "sub": sub, "email": "alice@gmail.com",
                "label": "alice", "did": did, "webhost": "google.com",
            },
            "did": did, "email": "alice@gmail.com",
        })
        .to_string()
    };
    let source = json!({
        "id": "google", "display_name": "Google", "enabled": true, "kind": "google",
        "client_id": "client", "secret_ref": "google-demo",
    });
    let mut future_source = source.clone();
    future_source["future"] = json!(true);
    let subject_path = format!("{OAUTH_SUBJECTS_PREFIX}/{subject_key}");
    let label_path = oauth_label_key(did);
    let binding_path = oauth_binding_key(ISSUER, "stable-alice");
    let native_path = native_login_binding_key(did);
    let source_path = "services/control_panel/user_login_sources/alice/google";
    let retired = json!([{
        "id": "acme", "kind": "oidc", "webhost": "acme.example", "issuer": "https://acme.example",
    }]);
    for (key, valid, invalid) in [
        (
            SSO_SETTINGS_KEY,
            json!({"oauth_sources": [source], "did_login_enabled": false}).to_string(),
            vec![
                json!({"oauth_sources": [future_source]}).to_string(),
                json!({"did_login_enabled": "alice@gmail.com"}).to_string(),
            ],
        ),
        (
            RETIRED_OAUTH_SOURCES_KEY,
            retired.to_string(),
            vec!["{}".into(), json!([{"id": "acme"}]).to_string()],
        ),
        (
            &subject_path,
            subject("stable-alice"),
            vec![subject("another"), json!({"did": did}).to_string()],
        ),
        (
            &label_path,
            subject_key.clone(),
            vec![String::new(), json!(subject_key).to_string()],
        ),
        (
            &binding_path,
            "alice".into(),
            vec![String::new(), "../alice".into()],
        ),
        (
            &native_path,
            json!("alice").to_string(),
            vec!["alice".into(), json!("").to_string()],
        ),
        (
            source_path,
            json!(did).to_string(),
            vec![did.into(), json!("alice@gmail.com").to_string()],
        ),
    ] {
        let root = tempdir().unwrap();
        for invalid in invalid {
            set_config(root.path(), key, invalid.as_bytes());
            let failure = run(root.path(), tempdir().unwrap().path()).unwrap_err();
            assert!(
                failure.unsupported && failure.module == "sso-config" && failure.area == key,
                "{key} {invalid}: {failure}"
            );
            assert!(!failure.reason.contains("alice"), "{failure}");
        }
        set_config(root.path(), key, valid.as_bytes());
        assert!(run(root.path(), tempdir().unwrap().path())
            .unwrap()
            .is_empty());
        let db = sled::open(root.path().join("local/system_config")).unwrap();
        assert_eq!(db.get(key).unwrap().as_deref(), Some(valid.as_bytes()));
    }
}

#[test]
fn app_rdb_prepare_leaves_creation_and_business_schema_to_the_app() {
    let root = tempdir().unwrap();
    let root = root.path();
    let key = "users/alice/apps/rdblab.alice.bns.did/spec";
    let rel = "data/alice/rdblab.alice.bns.did/games.db";
    let probe = || run(root, tempdir().unwrap().path());
    let private = root.join("data/home/alice/.local/share/rdblab.alice.bns.did/games.db");
    fs::create_dir_all(private.parent().unwrap()).unwrap();
    fs::write(&private, b"opaque app-private file").unwrap();
    set_config(root, key, br#"{"spec_config":{}}"#);
    assert!(probe().unwrap().is_empty());

    let spec = serde_json::json!({"spec_config":{"rdb_instances":{"games":{
        "backend":"sqlite", "version":1, "partitions":["user_data"],
        "schema":{"sqlite":"not executable SQL"}
    }}}});
    set_config(root, key, spec.to_string().as_bytes());
    assert!(probe().unwrap().is_empty());
    let path = root.join(rel);
    assert!(!path.parent().unwrap().exists());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, []).unwrap();
    assert!(probe().unwrap().is_empty());
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);

    drop(database(
        root,
        rel,
        "CREATE TABLE games(id INTEGER CHECK (id > 0));
         PRAGMA ignore_check_constraints=ON;
         INSERT INTO games VALUES(0)",
    ));
    let before = fs::read(&path).unwrap();
    assert!(probe().unwrap().is_empty());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read(private).unwrap(), b"opaque app-private file");

    let damaged = [0x53; 4096];
    fs::write(&path, damaged).unwrap();
    let err = probe().unwrap_err();
    assert_eq!(err.module, "rdb");
    assert!(err.reason.contains("App rdblab.alice.bns.did of alice, instance games"), "{err}");
    assert_eq!(fs::read(&path).unwrap(), damaged);
}

/// A directory link that needs no privilege: a junction on Windows.
fn link_dir(target: &Path, at: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([at, target])
        .output()
        .unwrap()
        .status
        .success());
}

#[test]
fn a_folder_mounted_in_data_through_a_link_is_not_app_data() {
    let root = tempdir().unwrap();
    let root = root.path();
    let nas = tempdir().unwrap();
    let probe = || run(root, tempdir().unwrap().path());
    let app = "album.alice.bns.did";
    fs::create_dir_all(nas.path().join(app).join(".buckyos-rdb")).unwrap();
    fs::create_dir(root.join("data")).unwrap();
    link_dir(nas.path(), &root.join("data").join("Photo"));
    assert!(probe().unwrap().is_empty());

    let gone = tempdir().unwrap();
    link_dir(gone.path(), &root.join("data").join("offline"));
    drop(gone);
    assert!(fs::symlink_metadata(root.join("data/offline")).is_ok() && !root.join("data/offline").exists());
    assert!(probe().unwrap().is_empty());

    // The same content in a real directory is an app's, and is checked.
    fs::create_dir_all(root.join("data/alice").join(app).join(".buckyos-rdb")).unwrap();
    let err = probe().unwrap_err();
    assert_eq!(err.module, "app-rdb-upgrade");
    assert!(err.reason.contains("catalog is missing"), "{err}");
}

#[test]
fn app_rdb_rejects_overlaps_orphan_sidecars_and_unknown_system_readers() {
    let root = tempdir().unwrap();
    let root = root.path();
    let probe = || run(root, tempdir().unwrap().path()).unwrap_err();
    let key = "users/alice/apps/rdblab.alice.bns.did/spec";
    let mut spec = serde_json::json!({"spec_config":{"rdb_instances":{
        "games":{"backend":"sqlite","version":1,"partitions":["user_data"]},
        "alias":{"backend":"sqlite","version":1,"partitions":["user_data"],
                 "connection":"sqlite:$partdata/games.db?mode=rwc"}
    }}});
    set_config(root, key, spec.to_string().as_bytes());
    let err = probe();
    assert!(err.unsupported && err.reason.contains("instance_path_conflict"), "{err}");
    spec["spec_config"]["rdb_instances"].as_object_mut().unwrap().remove("alias");
    spec["spec_config"]["rdb_instances"]["games"]["backend"] = "postgres".into();
    set_config(root, key, spec.to_string().as_bytes());
    let err = probe();
    assert!(err.unsupported && err.reason.contains("unsupported_backend"), "{err}");
    assert!(!root.join("data").exists());

    spec["spec_config"]["rdb_instances"]["games"]["backend"] = "sqlite".into();
    set_config(root, key, spec.to_string().as_bytes());
    let wal = root.join("data/alice/rdblab.alice.bns.did/games.db-wal");
    fs::create_dir_all(wal.parent().unwrap()).unwrap();
    fs::write(&wal, b"orphan").unwrap();
    let err = probe();
    assert!(err.module == "rdb" && err.reason.contains("sidecar"), "{err}");
    assert_eq!(fs::read(&wal).unwrap(), b"orphan");
    fs::remove_file(wal).unwrap();

    let mut service = spec.clone();
    service["spec_config"]["rdb_instances"]["games"]["connection"] =
        "sqlite:$partdata/rdblab.alice.bns.did/games.db-wal".into();
    set_config(root, "services/alice/spec", service.to_string().as_bytes());
    let err = probe();
    assert!(err.unsupported && err.reason.contains("overlapping"), "{err}");
    set_config(root, "services/alice/spec", br#"{"spec_config":{}}"#);

    set_config(root, "services/example/spec", spec.to_string().as_bytes());
    drop(database(root, "data/example/games.db", "CREATE TABLE games(id)"));
    let err = probe();
    assert!(err.unsupported && err.reason.contains("no data reader"), "{err}");
}

#[test]
fn non_sqlite_declaration_fails_even_if_instance_was_never_created() {
    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    let path = root.path().join("local/system_config");
    {
        let db = current_system_config(&path);
        db.insert(
            b"services/example/spec",
            &br#"{"spec_config":{"rdb_instances":{"mydb":{"backend":"postgres","version":1,"partitions":["user_data"]}}}}"#[..],
        )
        .unwrap();
        db.flush().unwrap();
    }
    let err = run(root.path(), work.path()).unwrap_err();
    assert!(err.unsupported && err.reason.contains("Postgres") && err.reason.contains("mydb"));
    assert!(!root.path().join("data").exists());
}

#[test]
fn workspaces_require_current_explicit_versions_for_both_databases() {
    use aiworkspace_store::schema::{COMMAND_DDL, DOC_DDL, LOCAL_DDL, LOCAL_SCHEMA_VERSION, MACRO_DDL};
    let root = tempdir().unwrap();
    let id = "ws_2611abcd";
    let dir = format!("data/aiworkspace/workspaces/{id}");
    let doc = database(root.path(), &format!("{dir}/doc.sqlite"), DOC_DDL);
    for (name, value) in [
        ("workspace_id", id),
        ("format_version", "1.0"),
        ("storage_schema_version", "7"),
    ] {
        doc.execute("INSERT INTO workspace_meta VALUES (?1,?2)", [name, value])
            .unwrap();
    }
    let local = database(root.path(), &format!("{dir}/local.sqlite"), LOCAL_DDL);
    let probe = || run(root.path(), tempdir().unwrap().path());
    assert!(probe().unwrap_err().unsupported);
    local.pragma_update(None, "user_version", 1).unwrap();
    local.execute("INSERT INTO local_meta (key, value) VALUES ('acl_rev', '7')", []).unwrap();
    let work = tempdir().unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    assert_eq!(changes.len(), 2);
    let staged = Connection::open(changes.iter().find(|c| c.target.ends_with("local.sqlite")).unwrap().staged.as_ref().unwrap()).unwrap();
    assert_eq!(staged.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0)).unwrap(), LOCAL_SCHEMA_VERSION);
    assert_eq!(staged.query_row("SELECT value FROM local_meta WHERE key='acl_rev'", [], |r| r.get::<_, String>(0)).unwrap(), "7");
    for table in ["macro_releases", "macro_schedules", "run_steps", "macro_grants"] {
        assert_eq!(staged.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
    assert_eq!(local.query_row("SELECT count(*) FROM sqlite_schema WHERE name='macro_releases'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    local.execute_batch("CREATE TABLE stray (a TEXT)").unwrap();
    assert!(probe().unwrap_err().unsupported);
    local.execute_batch("DROP TABLE stray").unwrap();
    local.execute_batch(MACRO_DDL).unwrap();
    local.execute_batch(COMMAND_DDL).unwrap();
    local.pragma_update(None, "user_version", LOCAL_SCHEMA_VERSION).unwrap();
    let work = tempdir().unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    assert_eq!(changes.len(), 1);
    let staged = Connection::open(changes[0].staged.as_ref().unwrap()).unwrap();
    let version = |db: &Connection| db.query_row(
        "SELECT value FROM workspace_meta WHERE key='format_version'", [], |r| r.get::<_, String>(0)
    ).unwrap();
    assert_eq!(version(&staged), "1.5");
    assert_eq!(version(&doc), "1.0");
    let storage = |db: &Connection| db.query_row(
        "SELECT value FROM workspace_meta WHERE key='storage_schema_version'", [], |r| r.get::<_, String>(0)
    ).unwrap();
    assert_eq!((storage(&staged), storage(&doc)), ("8".to_string(), "7".to_string()));
    // a 1.1 document converts the same way
    let note = r##"{"kind":"note","body":"旧便签","style":{"color":"#dbe8ff","size":"l"}}"##;
    doc.execute(
        "INSERT INTO entities (entity_id,type_id,schema_version,payload_json,created_seq,meta_rev,content_rev,life_rev) VALUES ('old-note','buckyos.annotation',1,?1,1,1,1,1)",
        [note],
    ).unwrap();
    doc.execute("UPDATE workspace_meta SET value='1.1' WHERE key='format_version'", []).unwrap();
    let work = tempdir().unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    assert_eq!(changes.len(), 1);
    let upgraded = Connection::open(changes[0].staged.as_ref().unwrap()).unwrap();
    assert_eq!(version(&upgraded), "1.5");
    assert_eq!(upgraded.query_row("SELECT payload_json FROM entities WHERE entity_id='old-note'", [], |r| r.get::<_, String>(0)).unwrap(), note);
    // a 1.2 document: its formula cells are empty, every other value is as it was
    doc.execute("UPDATE workspace_meta SET value='1.2' WHERE key='format_version'", []).unwrap();
    doc.execute(
        "INSERT INTO entities (entity_id,type_id,schema_version,payload_json,created_seq,meta_rev,content_rev,life_rev) VALUES ('budget','buckyos.table-source',1,'{}',1,1,1,1)",
        [],
    ).unwrap();
    let discussion = r#"{"kind":"note","author":"alice","body":"旧讨论","poll":{"options":[{"id":"a","text":"甲"},{"id":"b","text":"乙"}]},"resolution":{"text":"甲"}}"#;
    doc.execute("UPDATE entities SET payload_json=?1 WHERE entity_id='old-note'", [discussion]).unwrap();
    let formula = r#"{"$formula":{"lang":"aiws","version":"1","expr":"price * n"}}"#;
    for (record, values, meta) in [
        ("r1", format!(r#"{{"title":"门票","price":"30.00","n":2,"total":{formula}}}"#), "{}".to_string()),
        ("r2", r#"{"title":"\"$formula\" 只是文字","total":"60.00"}"#.to_string(), r#"{"total":{"derived":{"program":"formula","formula":"price * n","by":"alice"}},"n":{"derived":{"program":"macro","run_id":"x"}}}"#.to_string()),
        ("r3", r#"{"title":"午饭","ext":{"$formula":{"lang":"aiws"},"other":1}}"#.to_string(), "{}".to_string()),
    ] {
        doc.execute(
            "INSERT INTO table_records (source_id,record_id,values_json,revs_json,meta_json,created_seq,rev) VALUES ('budget',?1,?2,'{}',?3,1,1)",
            [record, values.as_str(), meta.as_str()],
        ).unwrap();
    }
    let work = tempdir().unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    assert_eq!(changes.len(), 1);
    let upgraded = Connection::open(changes[0].staged.as_ref().unwrap()).unwrap();
    assert_eq!(version(&upgraded), "1.5");
    assert_eq!(upgraded.query_row("SELECT payload_json FROM entities WHERE entity_id='old-note'", [], |r| r.get::<_, String>(0)).unwrap(), discussion);
    let record = |db: &Connection, id: &str| -> (serde_json::Value, serde_json::Value) {
        let (v, m): (String, String) = db.query_row("SELECT values_json, meta_json FROM table_records WHERE record_id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        (serde_json::from_str(&v).unwrap(), serde_json::from_str(&m).unwrap())
    };
    assert_eq!(record(&upgraded, "r1").0, serde_json::json!({ "title": "门票", "price": "30.00", "n": 2 }));
    assert_eq!(record(&upgraded, "r2"), (serde_json::json!({ "title": "\"$formula\" 只是文字", "total": "60.00" }), serde_json::json!({ "n": { "derived": { "program": "macro", "run_id": "x" } } })));
    assert_eq!(record(&upgraded, "r3").0, serde_json::json!({ "title": "午饭", "ext": { "$formula": { "lang": "aiws" }, "other": 1 } }), "an object that only holds such a key is a value");
    assert!(record(&doc, "r1").0["total"].is_object(), "the live database is not touched");
    doc.execute_batch("DELETE FROM table_records; DELETE FROM entities WHERE entity_id='budget'; UPDATE workspace_meta SET value='1.4' WHERE key='format_version'").unwrap();
    // a 1.4 document of storage 7: only the versions move, the history it holds stays as written
    doc.execute("INSERT INTO commits (seq,commit_id,principal,origin,idem_key,request_digest,accepted_at,result_json) VALUES (1,'cm','alice','human','k','d','2026-12-23T00:00:00.000Z','{}')", []).unwrap();
    doc.execute("INSERT INTO commit_deltas VALUES (1, '{\"richtext_states\":[{\"ast_json\":\"{}\"}]}')", []).unwrap();
    let work = tempdir().unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    assert_eq!(changes.len(), 1);
    let staged = Connection::open(changes[0].staged.as_ref().unwrap()).unwrap();
    assert_eq!((version(&staged), storage(&staged)), ("1.5".to_string(), "8".to_string()));
    let delta = |db: &Connection| db.query_row("SELECT rows_json FROM commit_deltas WHERE seq=1", [], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!(delta(&staged), delta(&doc));
    // a 1.4 document of the current storage: the format alone moves
    doc.execute_batch("DELETE FROM commit_deltas; DELETE FROM commits; UPDATE workspace_meta SET value='8' WHERE key='storage_schema_version'").unwrap();
    let work = tempdir().unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    assert_eq!(changes.len(), 1);
    let staged = Connection::open(changes[0].staged.as_ref().unwrap()).unwrap();
    assert_eq!((version(&staged), storage(&staged)), ("1.5".to_string(), "8".to_string()));
    doc.execute("UPDATE workspace_meta SET value='1.5' WHERE key='format_version'", []).unwrap();
    assert!(probe().unwrap().is_empty());
    local
        .execute_batch("INSERT INTO entry_acceptances VALUES ('share', 'member', 0, 1)")
        .unwrap();
    assert!(probe().unwrap().is_empty());
    let created = |db: &Connection, name: &str| -> String {
        db.query_row(
            "SELECT sql FROM sqlite_schema WHERE name=?1",
            [name],
            |r| r.get(0),
        )
        .unwrap()
    };
    let index = created(&doc, "table_records_created");
    doc.execute_batch("DROP INDEX table_records_created; CREATE INDEX table_records_created ON table_records(source_id)").unwrap();
    assert!(probe().unwrap_err().unsupported);
    doc.execute_batch("DROP INDEX table_records_created")
        .unwrap();
    assert!(probe().unwrap_err().unsupported);
    doc.execute_batch(&index).unwrap();
    assert!(probe().unwrap().is_empty());

    let registered = created(&local, "registered_entries");
    local
        .execute_batch("DROP TABLE registered_entries")
        .unwrap();
    assert!(probe().unwrap_err().unsupported);
    local.execute_batch(&registered).unwrap();
    let acceptances = created(&local, "entry_acceptances");
    local
        .execute_batch("ALTER TABLE entry_acceptances ADD COLUMN extra TEXT")
        .unwrap();
    assert!(probe().unwrap_err().unsupported);
    assert_eq!(
        local
            .query_row(
                "SELECT committed FROM entry_acceptances WHERE member='member'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    local.execute_batch("DROP TABLE entry_acceptances").unwrap();
    assert!(probe().unwrap_err().unsupported);
    local.execute_batch(&acceptances).unwrap();
    assert!(probe().unwrap().is_empty());
    for old in ["5", "6", "9"] {
        doc.execute(
            "UPDATE workspace_meta SET value=? WHERE key='storage_schema_version'",
            [old],
        )
        .unwrap();
        assert!(probe().unwrap_err().unsupported);
        assert_eq!(
            doc.query_row(
                "SELECT value FROM workspace_meta WHERE key='storage_schema_version'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            old
        );
    }
}

#[test]
fn malformed_text_editor_data_aborts_after_verified_config_and_bucket_copies() {
    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    let sys = root.path().join("local/system_config");
    {
        let db = current_system_config(&sys);
        db.insert(b"boot/config", zone_config()).unwrap();
        db.flush().unwrap();
    }
    let storage = root.path().join("storage");
    fs::create_dir(&storage).unwrap();
    let cfg = storage.join("named_store.json");
    fs::write(
        &cfg,
        br#"{"epoch":1,"stores":[{"store_id":"local","path":"./local","weight":1}]}"#,
    )
    .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let obj = runtime.block_on(async {
        let ndm = named_store::NamedDataMgr::get_store_mgr(&cfg, &Default::default())
            .await
            .unwrap();
        bucket_store::content::store_bytes(
            &ndm,
            "entry.json",
            br#"{"format":"buckyos.text-editor.recovery/9"}"#,
            Some("application/json"),
        )
        .await
        .unwrap()
        .1
    });
    drop(runtime);
    let index = database(
        root.path(),
        "data/nfs-server/bucket-index.db",
        bucket_store::db::SCHEMA,
    );
    index.pragma_update(None, "user_version", bucket_store::INDEX_SCHEMA_VERSION).unwrap();
    index.execute("INSERT INTO buckets(bucket_id,kind,data_policy,scope,appid,owner,name,created_at) VALUES('r','user','app','user','text-editor.buckyos.bns.did','alice','recovery',0)",[]).unwrap();
    index.execute("INSERT INTO bindings(bucket_id,key,version,is_current,obj_id,created_at,created_by) VALUES('r','save/entry.json',1,1,?1,0,'alice')",[obj.to_string()]).unwrap();
    let err = run(root.path(), work.path()).unwrap_err();
    assert_eq!(err.module, "text-editor", "{err}");
    assert!(err.unsupported, "{err}");
    let db = sled::open(sys).unwrap();
    assert_eq!(
        db.get(SledStore::SCHEMA_KEY).unwrap().as_deref(),
        Some(&b"1"[..])
    );
    assert!(db.scan_prefix("__meta/revision/").next().is_none());
    assert_eq!(
        index
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        bucket_store::INDEX_SCHEMA_VERSION
    );
}

#[path = "../../registry_paths.rs"]
mod registry_paths;

#[test]
fn registry_detects_filename_globs_overlapping_subtrees() {
    use registry_paths::overlaps;
    assert!(overlaps("file/etc/*.json", "file/etc/x.zone_lkgs.json"));
    assert!(overlaps("file/etc/tool-*.json", "file/etc/*-receipt.*"));
    assert!(overlaps(
        "kv/users/*/apps",
        "kv/users/alice/apps/editor/settings"
    ));
    assert!(overlaps("file/etc", "file/etc/future/x"));
    assert!(!overlaps("file/etc/*.json", "file/etc/*.toml"));
    assert!(!overlaps("file/local/kmsg", "sled/local/kmsg"));
}

#[test]
fn an_existing_system_config_requires_its_own_schema() {
    let root = tempdir().unwrap();
    let path = root.path().join("local/system_config");
    for invalid in [None, Some(b"0"), Some(b"2")] {
        {
            let db = sled::open(&path).unwrap();
            db.insert(b"boot/config", b"opaque").unwrap();
            if let Some(version) = invalid {
                db.insert(SledStore::SCHEMA_KEY, version).unwrap();
            }
            db.flush().unwrap();
        }
        let failure = run(root.path(), tempdir().unwrap().path()).unwrap_err();
        assert!(failure.unsupported && failure.module == "system-config");
        assert!(SledStore::open(&path).is_err());
        let db = sled::open(&path).unwrap();
        assert_eq!(
            db.get(SledStore::SCHEMA_KEY).unwrap().as_deref(),
            invalid.map(|v| v.as_slice())
        );
    }
}

#[test]
fn service_specs_select_explicit_partition_connections_for_the_dispatcher() {
    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    let id = TASK_DISPATCHER_RDB_INSTANCE_ID;
    let dir = root.path().join("local/system_config");
    let spec = serde_json::json!({"spec_config":{"rdb_instances":{id:{"backend":"sqlite","version":TASK_DISPATCHER_RDB_SCHEMA_VERSION,"partitions":["user_data"],"connection":"sqlite:$partdata/custom.db?mode=rwc"}}}});
    {
        let config = current_system_config(&dir);
        config
            .insert(
                b"services/task-manager/spec",
                serde_json::to_vec(&spec).unwrap(),
            )
            .unwrap();
        config.flush().unwrap();
    }
    let path = "data/task-manager/custom.db";
    let db = database(root.path(), path, TASK_DISPATCHER_RDB_SCHEMA_SQLITE);
    assert!(run(root.path(), work.path()).unwrap_err().unsupported);
    db.pragma_update(None, "user_version", TASK_DISPATCHER_RDB_SCHEMA_VERSION)
        .unwrap();
    assert!(run(root.path(), tempdir().unwrap().path())
        .unwrap()
        .is_empty());
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        4
    );
    assert!(!root.path().join("data/task-dispatcher").exists());
}

#[test]
fn fresh_owner_schemas_match_the_optional_offline_baselines() {
    let root = tempdir().unwrap();
    let work = tempdir().unwrap();
    let kmsg_path = root.path().join("local/kmsg");
    drop(kmsg::sled_msg_queue::SledMsgQueue::new_in_dir(&kmsg_path).unwrap());
    let fs_meta = root.path().join("var/fs_meta/fs_meta.db");
    fs::create_dir_all(fs_meta.parent().unwrap()).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        drop(
            fs_meta::fs_meta_service::FSMetaService::new(fs_meta.to_string_lossy().into_owned())
                .unwrap(),
        )
    });
    drop(rt);
    let index = root.path().join("bin/pkgs/meta_index.db");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    package_lib::MetaIndexDb::create_or_open(&index).unwrap();
    let changes = run(root.path(), work.path()).unwrap();
    assert!(changes.is_empty());
    let conn = Connection::open(&index).unwrap();
    conn.pragma_update(None, "user_version", 1).unwrap();
    assert!(
        run(root.path(), tempdir().unwrap().path())
            .unwrap_err()
            .unsupported
    );
}

#[test]
fn current_and_invalid_kmsg_databases_are_never_rebased() {
    use kmsg::sled_msg_queue::SledMsgQueue;
    let root = tempdir().unwrap();
    let path = root.path().join("local/kmsg");
    drop(SledMsgQueue::new_in_dir(&path).unwrap());
    assert!(run(root.path(), tempdir().unwrap().path())
        .unwrap()
        .is_empty());
    for invalid in [None, Some(0u64), Some(2)] {
        {
            let db = sled::open(&path).unwrap();
            let meta = db.open_tree("meta").unwrap();
            match invalid {
                Some(v) => meta.insert(b"schema_version", &v.to_be_bytes()).unwrap(),
                None => meta.remove(b"schema_version").unwrap(),
            };
            db.flush().unwrap();
        }
        let failure = run(root.path(), tempdir().unwrap().path()).unwrap_err();
        assert!(failure.unsupported && failure.module == "kmsg");
        assert!(SledMsgQueue::new_in_dir(&path).is_err());
        let db = sled::open(&path).unwrap();
        let raw = db
            .open_tree("meta")
            .unwrap()
            .get(b"schema_version")
            .unwrap();
        assert_eq!(
            raw.as_deref(),
            invalid.map(u64::to_be_bytes).as_ref().map(|v| v.as_slice())
        );
    }
    {
        let db = sled::open(&path).unwrap();
        db.open_tree("meta")
            .unwrap()
            .insert(b"schema_version", &1u64.to_be_bytes())
            .unwrap();
        db.drop_tree("queue_subs").unwrap();
        db.flush().unwrap();
    }
    assert!(
        run(root.path(), tempdir().unwrap().path())
            .unwrap_err()
            .unsupported
    );
    assert!(SledMsgQueue::new_in_dir(&path).is_err());
    assert!(!sled::open(&path)
        .unwrap()
        .tree_names()
        .iter()
        .any(|n| n.as_ref() == b"queue_subs"));
}

#[test]
fn external_storage_authorizes_only_configured_databases_and_requires_the_volume() {
    let root = tempdir().unwrap();
    let other = tempdir().unwrap();
    let work = tempdir().unwrap();
    let external = other.path().join("named");
    fs::create_dir(&external).unwrap();
    let main = external.join("named_store.db");
    drop(named_store::NamedLocalStoreDB::new(main.to_string_lossy().into_owned()).unwrap());
    let cfg = root.path().join("storage/named_store.json");
    fs::create_dir(cfg.parent().unwrap()).unwrap();
    fs::write(
        &cfg,
        serde_json::to_vec(&serde_json::json!({"stores":[{"path":external}]})).unwrap(),
    )
    .unwrap();
    let source = other.path().join("metadata.sqlite");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        drop(
            fs_meta::fs_meta_service::FSMetaService::new(source.to_string_lossy().into_owned())
                .unwrap(),
        )
    });
    drop(rt);
    let fc = root.path().join("etc/fs_daemon.json");
    fs::create_dir(fc.parent().unwrap()).unwrap();
    fs::write(
        &fc,
        serde_json::to_vec(&serde_json::json!({"fs_meta_db_path":source})).unwrap(),
    )
    .unwrap();
    for p in [&source, &main] {
        assert_eq!(
            crate::absolute_root(p).unwrap().as_os_str(),
            p.canonicalize().unwrap().as_os_str()
        );
        assert!(configured_external_db(root.path(), p).unwrap());
        for extension in ["-wal", "-shm", "-journal"] {
            let mut sidecar = p.as_os_str().to_owned();
            sidecar.push(extension);
            assert!(
                configured_external_db(root.path(), Path::new(&sidecar)).unwrap(),
                "{}",
                Path::new(&sidecar).display()
            );
        }
    }
    assert!(!configured_external_db(root.path(), &external).unwrap());
    assert!(!configured_external_db(root.path(), &external.join("neighbor.db")).unwrap());
    assert!(
        configured_external_db(root.path(), &external.join("../named/named_store.db")).is_err()
    );
    let changes = run(root.path(), work.path()).unwrap();
    assert!(changes.is_empty());
    #[cfg(windows)]
    {
        let canonical_root = root.path().canonicalize().unwrap();
        assert!(configured_external_db(&canonical_root, &main.canonicalize().unwrap()).unwrap());
        assert!(configured_external_db(&canonical_root, &main).unwrap());
        assert!(configured_external_db(&canonical_root, &source.canonicalize().unwrap()).unwrap());
        let inside = root.path().join("var/internal-fs-meta.db");
        fs::write(
            &fc,
            serde_json::to_vec(&serde_json::json!({"fs_meta_db_path": inside})).unwrap(),
        )
        .unwrap();
        assert!(!configured_external_db(&canonical_root, &inside).unwrap());
        fs::write(
            &fc,
            serde_json::to_vec(&serde_json::json!({"fs_meta_db_path":source})).unwrap(),
        )
        .unwrap();
    }
    fs::remove_file(&main).unwrap();
    let retry = tempdir().unwrap();
    assert!(run(root.path(), retry.path())
        .unwrap_err()
        .reason
        .contains("mount"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&source, &main).unwrap();
        assert!(configured_external_db(root.path(), &main).is_err());
    }
}

#[test]
fn registered_external_opendan_sessions_are_read_only() {
    use libopendan::protocol::*;
    use libopendan::state::AgentLayout;
    use name_lib::{generate_ed25519_key_pair, AgentDocument, DID};
    use serde_json::json;
    let installation = tempdir().unwrap();
    let volume = tempdir().unwrap();
    let root = installation.path().canonicalize().unwrap();
    let location = volume
        .path()
        .canonicalize()
        .unwrap()
        .join("work-20261101-1");
    let sid = location.file_name().unwrap().to_str().unwrap();

    let owner = "alice";
    let did = DID::new("web", "agent.example.com");
    let (_, key) = generate_ed25519_key_pair();
    let doc = AgentDocument::new(
        did.clone(),
        DID::new("web", "alice.example.com"),
        serde_json::from_value(key).unwrap(),
    );
    let (object_id, _) =
        ndn_lib::build_named_object_by_json("agentdoc", &serde_json::to_value(&doc).unwrap());
    let agent_id = AgentId::from_agent_did(&did).unwrap();
    let spec = AgentSpec {
        schema_version: AGENT_SPEC_SCHEMA_VERSION,
        agent_id: agent_id.clone(),
        agent_did: did.clone(),
        agent_doc: doc,
        agent_doc_object_id: object_id.clone(),
        permission_mode: AgentPermissionMode::ReadWrite,
        binding: AgentServiceBinding {
            schema_version: AGENT_SPEC_SCHEMA_VERSION,
            agent_did: did.clone(),
            agent_doc_object_id: object_id,
            target_app_instance_id: format!("{agent_id}@{owner}").parse().unwrap(),
            service_name: "www".into(),
            generation: 1,
        },
        generation: 1,
    };
    {
        let db = current_system_config(&root.join("local/system_config"));
        db.insert(
            agent_spec_key(owner, &agent_id).as_bytes(),
            serde_json::to_vec(&spec).unwrap(),
        )
        .unwrap();
        db.flush().unwrap();
    }

    let layout = AgentLayout::new(
        root.join("data/home")
            .join(owner)
            .join("agents")
            .join(agent_id.as_str()),
    );
    fs::create_dir_all(layout.sessions_dir()).unwrap();
    let actor = json!({"principal":"app:example@alice"});
    // An ordinary drive path in a registry is valid when the installer root
    // arrived through Windows canonicalize() with a verbatim prefix.
    let registered_location = location.to_str().unwrap();
    #[cfg(windows)]
    let registered_location = registered_location
        .strip_prefix(r"\\?\")
        .unwrap_or(registered_location);
    let entry = json!({"session_id":sid, "location":registered_location, "kind":"work", "created_by":actor, "driver":actor, "status":SessionStatus::created(1)});
    let registry = layout.registry_entry(sid);
    fs::write(&registry, serde_json::to_vec(&entry).unwrap()).unwrap();

    let area = location.join(STATE_DIR);
    fs::create_dir_all(&area).unwrap();
    let write = |name: &str, value: serde_json::Value| {
        fs::write(area.join(name), serde_json::to_vec(&value).unwrap()).unwrap()
    };
    let mut cfg = json!({"schema":SESSION_CONFIG_SCHEMA,"session":{"session_id":sid,"agent_did":did,"kind":"work","created_at_ms":1,"created_by":actor,"driver":actor}});
    write(SESSION_CONFIG_FILE, cfg.clone());
    write(
        STATE_FILE,
        json!(SessionState::initial(
            WorklogBoundary {
                committed_seq: 0,
                committed_bytes: 0
            },
            1
        )),
    );
    write(SUMMARY_FILE, json!(SessionSummary::initial()));
    fs::write(area.join(WORKLOG_FILE), b"uncommitted tail").unwrap();
    let subdir = area.join("unknown");
    fs::create_dir(&subdir).unwrap();
    fs::write(subdir.join("user-file"), b"unowned").unwrap();
    let probe = || run(&root, tempdir().unwrap().path());
    // Snapshot the directory and the full contents, including the uncommitted
    // tail. Probing must never take a lease or call LiveSession recovery.
    let contents = || {
        let names: BTreeSet<_> = fs::read_dir(&area)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let records: Vec<_> = [
            SESSION_CONFIG_FILE,
            STATE_FILE,
            SUMMARY_FILE,
            WORKLOG_FILE,
            "unknown/user-file",
        ]
        .iter()
        .map(|n| fs::read(area.join(n)).unwrap())
        .collect();
        (names, records, fs::read(&registry).unwrap())
    };
    let initial = contents();
    let session = libopendan::SessionDir::open(&location).unwrap();
    assert_eq!(session.config().unwrap().session_id(), sid);
    assert!(probe()
        .unwrap()
        .iter()
        .all(|change| change.target.starts_with(&root)));
    assert_eq!(contents(), initial);
    assert!(!configured_external_db(&root, &area.join(STATE_FILE)).unwrap());

    cfg["schema"] = json!("opendan.session_config/999");
    write(SESSION_CONFIG_FILE, cfg.clone());
    let unknown = contents();
    let error = probe().unwrap_err();
    assert!(
        error.unsupported && error.module == "agent-storage",
        "{error}"
    );
    assert_eq!(contents(), unknown);
    cfg["schema"] = json!(SESSION_CONFIG_SCHEMA);
    write(SESSION_CONFIG_FILE, cfg);

    // The session's TodoList, as the session's host writes it.
    use agent_tool::todo_tools::{TodoList, TODO_LIST_FILE};
    write(TODO_LIST_FILE, json!(TodoList::default()));
    assert!(probe().is_ok());
    for invalid in [json!({"next_seq": 1, "rev": 0}), json!({"schema": "opendan.todo_list/0", "next_seq": 1, "rev": 0})] {
        write(TODO_LIST_FILE, invalid);
        let error = probe().unwrap_err();
        assert!(error.unsupported && error.module == "agent-storage", "{error}");
    }
    fs::remove_file(area.join(TODO_LIST_FILE)).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let binding = area.join(BINDING_FILE);
        symlink(&registry, &binding).unwrap();
        assert!(probe().unwrap_err().reason.contains("symbolic link"));
        fs::remove_file(&binding).unwrap();
        fs::create_dir(&binding).unwrap();
        assert!(probe()
            .unwrap_err()
            .reason
            .contains("regular session record"));
        fs::remove_dir(&binding).unwrap();
    }

    fs::rename(&area, location.join("relocated")).unwrap();
    assert!(probe().is_err());
    let mark = layout.unreachable_mark(sid);
    fs::create_dir_all(mark.parent().unwrap()).unwrap();
    fs::write(&mark, b"1700000000000").unwrap();
    assert!(probe().is_ok());
    assert_eq!(fs::read(&mark).unwrap(), b"1700000000000");
    // Joining ".." to a verbatim Windows PathBuf normalizes it immediately.
    // Persist the literal registry string to exercise the reader's check.
    let separator = std::path::MAIN_SEPARATOR;
    let escaped =
        format!("{registered_location}{separator}missing{separator}..{separator}different");
    assert!(Path::new(&escaped)
        .components()
        .any(|c| c == Component::ParentDir));
    let mut moved = entry;
    moved["location"] = json!(escaped);
    fs::write(&registry, serde_json::to_vec(&moved).unwrap()).unwrap();
    assert!(probe().is_err());
}

#[test]
fn a_zone_without_the_ver0_install_record_is_pre_release() {
    for info in [
        None,
        Some(serde_json::json!({
            "schema_version": 1, "version": "0.7.0", "build_version": "build261120",
            "release_channel": "beta", "target": "amd64-linux", "installed_at": 1, "updated_at": 1,
        })),
    ] {
        let root = tempdir().unwrap();
        let work = tempdir().unwrap();
        let path = root.path().join("local/system_config");
        drop(SledStore::open(&path).unwrap());
        let db = sled::open(&path).unwrap();
        db.insert(b"boot/config", b"signed.payload").unwrap();
        if let Some(info) = &info {
            db.insert(BUCKYOS_INFO_KEY, serde_json::to_vec(info).unwrap()).unwrap();
        }
        db.flush().unwrap();
        drop(db);
        let e = run(root.path(), work.path()).unwrap_err();
        assert!(e.unsupported && e.module == "kernel-config" && e.area == BUCKYOS_INFO_KEY, "{e}");
    }
}

#[test]
fn named_store_accepts_only_its_current_config_names_and_layout() {
    let root = tempdir().unwrap();
    let storage = root.path().join("storage");
    let db = storage.join("local/named_store.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    drop(named_store::NamedLocalStoreDB::new(db.to_string_lossy().into_owned()).unwrap());
    let cfg = storage.join("named_store.json");
    let current = r#"{"stores":[{"store_id":"local","path":"./local"}]}"#;
    fs::write(&cfg, current).unwrap();
    let work = tempdir().unwrap();
    assert!(run(root.path(), work.path()).unwrap().is_empty());

    for renamed in [
        r#"{"targets":[{"store_id":"local","path":"./local"}]}"#,
        r#"{"stores":[{"store_id":"local","base_dir":"./local"}]}"#,
    ] {
        fs::write(&cfg, renamed).unwrap();
        let work = tempdir().unwrap();
        let e = run(root.path(), work.path()).unwrap_err();
        assert_eq!(e.module, "named-store", "{e}");
    }

    fs::write(&cfg, current).unwrap();
    Connection::open(&db)
        .unwrap()
        .execute_batch("ALTER TABLE chunk_items ADD COLUMN progress TEXT")
        .unwrap();
    let work = tempdir().unwrap();
    let e = run(root.path(), work.path()).unwrap_err();
    assert!(e.unsupported && e.module == "named-store", "{e}");
}

/// Each `(path, value)` replaced in turn must make `probe` refuse the data as
/// `module`'s; the original bytes are put back after each.
fn refused_one_by_one(
    probe: impl Fn() -> Result<Vec<Change>, Failure>,
    module: &str,
    cases: &[(&Path, &[u8])],
) {
    for (path, invalid) in cases {
        let original = fs::read(path).unwrap();
        fs::write(path, invalid).unwrap();
        let err = probe().unwrap_err();
        assert!(
            err.unsupported && err.module == module,
            "{} as {:?}: {err}",
            path.display(),
            String::from_utf8_lossy(invalid)
        );
        fs::write(path, original).unwrap();
    }
    assert!(probe().unwrap().is_empty());
}

/// `claims` as a JWT signed with the Ed25519 key `pem`.
fn sign(pem: &str, claims: &impl serde::Serialize) -> String {
    let key = jsonwebtoken::EncodingKey::from_ed_pem(pem.as_bytes()).unwrap();
    let header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::EdDSA);
    jsonwebtoken::encode(&header, claims, &key).unwrap()
}

#[test]
fn the_node_identity_is_verified_with_its_owner_key() {
    use name_client::{IdentityRoots, IdentityUsage, X509Metadata, X509_METADATA_SCHEMA};
    use name_lib::{DeviceDocument, ZoneBootDocument, DID};
    let root = tempdir().unwrap();
    let probe = || run(root.path(), tempdir().unwrap().path());
    let etc = root.path().join("etc");
    fs::create_dir_all(&etc).unwrap();
    let (owner_pem, owner_jwk) = name_lib::generate_ed25519_key_pair();
    let (device_pem, device_jwk) = name_lib::generate_ed25519_key_pair();
    let (stranger_pem, _) = name_lib::generate_ed25519_key_pair();
    let zone = DID::new("web", "home.example.com");
    let owner = DID::new("bns", "alice");
    let device_did = build_device_did("ood1", &zone).unwrap();
    let identity = LocalNodeIdentityConfig::new(
        zone.clone(),
        owner.clone(),
        serde_json::from_value(owner_jwk.clone()).unwrap(),
        "ood1".into(),
        device_did.clone(),
        1,
    );
    let mut device = DeviceDocument::new_by_jwk("ood1", serde_json::from_value(device_jwk).unwrap());
    device.id = device_did.clone();
    device.owner = owner.clone();
    device.iat = 100;
    device.exp = 4_000_000_000;
    let device_jwt = sign(&owner_pem, &device);
    let roots = IdentityRoots::new(root.path().join("local/identity"), root.path().join("security"));
    let paths = save_local_device_identity_for_roots(
        &etc, &roots, &identity, &device, &device_jwt, &device_jwt, &device_pem,
    )
    .unwrap();
    let boot = ZoneBootDocument {
        id: Some(zone.clone()),
        oods: vec!["ood1@wan".parse().unwrap()],
        sn: None,
        exp: 4_000_000_000,
        owner: Some(owner.clone()),
        owner_key: Some(serde_json::from_value(owner_jwk).unwrap()),
        extra_info: Default::default(),
    };
    let boot_jwt = sign(&owner_pem, &boot);
    let zone_jwt = save_zone_document_jwt(&etc, &sign(&owner_pem, &boot.to_zone_document(&boot_jwt))).unwrap();
    let provisioned = zone_document_override_path(&etc, &zone);
    fs::write(&provisioned, &boot_jwt).unwrap();
    // A certificate of the Zone's host, with the key reference beside its key.
    let meta = root.path().join("local/identity/home.example.com/server.meta.json");
    fs::create_dir_all(meta.parent().unwrap()).unwrap();
    let metadata = X509Metadata {
        schema: Some(X509_METADATA_SCHEMA.into()),
        did: "did:web:home.example.com".into(),
        raw_host_uri: "home.example.com".into(),
        dir_name: "home.example.com".into(),
        usage: IdentityUsage::Server,
        match_info: None,
        certificate: None,
        san: None,
        paths: None,
        did_binding: None,
        renewal: None,
        updated_at: None,
        generation: None,
    };
    fs::write(&meta, serde_json::to_vec(&metadata).unwrap()).unwrap();
    let keyref = root.path().join("security/home.example.com/server.keyref.json");
    fs::create_dir_all(keyref.parent().unwrap()).unwrap();
    let mut reference = serde_json::json!({
        "schema": "buckyos.identity.keyref.v1", "did": "did:web:home.example.com", "usage": "server",
        "algorithm": "ed25519", "public_key_fingerprint": "sha256:00", "mode": "file",
        "ref": {"type": "file", "path": "server.private.pem"},
    });
    fs::write(&keyref, serde_json::to_vec(&reference).unwrap()).unwrap();
    assert!(probe().unwrap().is_empty());

    let mut pre_release = serde_json::to_value(&identity).unwrap();
    pre_release["schema"] = "buckyos.node_identity.v1".into();
    let pre_release = serde_json::to_vec(&pre_release).unwrap();
    let mut no_schema = serde_json::to_value(&metadata).unwrap();
    no_schema["schema"] = serde_json::Value::Null;
    let no_schema = serde_json::to_vec(&no_schema).unwrap();
    reference.as_object_mut().unwrap().remove("schema");
    let keyref_without_schema = serde_json::to_vec(&reference).unwrap();
    let stranger_device = sign(&stranger_pem, &device);
    let stranger_zone = sign(&stranger_pem, &boot);
    refused_one_by_one(
        probe,
        "node-daemon",
        &[
            (&etc.join("node_identity.json"), &pre_release),
            (&paths.device_doc_jwt, stranger_device.as_bytes()),
            (&paths.authentication_private_key, b"device key"),
            (&zone_jwt, stranger_zone.as_bytes()),
            (&provisioned, b"{}"),
            (&meta, &no_schema),
            (&keyref, &keyref_without_schema),
        ],
    );
    // Files the identity names but that are not there are not read.
    fs::remove_file(&paths.authentication_private_key).unwrap();
    fs::remove_file(&zone_jwt).unwrap();
    assert!(probe().unwrap().is_empty());
}


#[test]
fn extension_tool_records_require_their_schemas_and_a_finished_activation() {
    use buckyos_api::ext_tools_install::*;
    let root = tempdir().unwrap();
    let probe = || run(root.path(), tempdir().unwrap().path());
    let tools = root.path().join("tools");
    let versions = tools.join("versions/ffmpeg");
    fs::create_dir_all(versions.join("7.1-0123456789ab/bin")).unwrap();
    let sidecar = versions.join("7.1-0123456789ab.json");
    let version = VersionSidecar {
        schema: EXT_TOOLS_VERSION_SCHEMA.into(),
        version: "7.1".into(),
        payload_digest: "sha256:00".into(),
        pikg_digest: None,
        app_doc_object_id: None,
        platform: "linux-amd64".into(),
    };
    fs::write(&sidecar, serde_json::to_vec(&version).unwrap()).unwrap();
    fs::write(versions.join("7.2-0123456789ab.json.tmp"), b"being written").unwrap();
    let online = tools.join("online/whisper-base.json");
    fs::create_dir_all(tools.join("online/whisper-base")).unwrap();
    let record = serde_json::json!({
        "schema": EXT_TOOLS_ONLINE_SCHEMA, "id": "whisper-base", "version": "1", "package": "ext-asr",
        "platform": "linux-amd64", "sha256": "00", "state": "ready", "size_bytes": 1,
        "downloaded_bytes": 1, "error": null, "updated_at_ms": 1,
    });
    fs::write(&online, serde_json::to_vec(&record).unwrap()).unwrap();
    assert!(probe().unwrap().is_empty());

    let mut renamed = record.clone();
    renamed["id"] = "whisper-large".into();
    let mut unmarked = record.clone();
    unmarked.as_object_mut().unwrap().remove("schema");
    refused_one_by_one(
        probe,
        "tool-receipts",
        &[
            (&sidecar, br#"{"version":"7.1","payload_digest":"sha256:00","platform":"linux-amd64"}"#),
            (&sidecar, &serde_json::to_vec(&serde_json::json!({"extra": 1, "schema": EXT_TOOLS_VERSION_SCHEMA})).unwrap()),
            (&online, &serde_json::to_vec(&unmarked).unwrap()),
            (&online, &serde_json::to_vec(&renamed).unwrap()),
        ],
    );

    // An activation cut short is finished by node_daemon, not by the update.
    fs::write(tools.join(EXT_TOOLS_JOURNAL_FILE), br#"{"id":"ffmpeg","to_dir":"7.1-0123456789ab"}"#).unwrap();
    let err = probe().unwrap_err();
    assert!(!err.unsupported && err.module == "tool-receipts", "{err}");
    assert!(err.reason.contains("start BuckyOS once"), "{err}");
}

#[test]
fn the_file_metadata_keys_are_read_as_nfs_server_reads_them() {
    use buckyos_api::nfs_filedb::*;
    let root = tempdir().unwrap();
    let probe = || run(root.path(), tempdir().unwrap().path());
    let db = database(root.path(), "data/.fsdb/filedb.sqlite", &FILEDB.join("\n"));
    db.pragma_update(None, "user_version", 2).unwrap();
    let key = "11".repeat(32);
    let mounts = serde_json::to_string(&NfsMountTable::new(Vec::new())).unwrap();
    for (k, v) in [
        (NFS_KV_MOUNTS, mounts.as_str()),
        (NFS_KV_SHARE_TOKEN_SECRET, key.as_str()),
        (NFS_KV_HANDLE_KEY, key.as_str()),
        (NFS_KV_ACL_DEFAULTS_SEEDED, "1"),
        ("not_read", "anything"),
    ] {
        db.execute("INSERT INTO kv(k, v) VALUES (?1, ?2)", [k, v]).unwrap();
    }
    assert!(probe().unwrap().is_empty());
    for (k, invalid) in [
        (NFS_KV_MOUNTS, "[]"),
        (NFS_KV_MOUNTS, r#"{"schema":"buckyos.nfs_server.mounts.v1","mounts":[],"extra":1}"#),
        (NFS_KV_SHARE_TOKEN_SECRET, "secret"),
        (NFS_KV_HANDLE_KEY, &"11".repeat(16)),
        (NFS_KV_ACL_DEFAULTS_SEEDED, "true"),
    ] {
        let original: String = db.query_row("SELECT v FROM kv WHERE k=?1", [k], |r| r.get(0)).unwrap();
        db.execute("UPDATE kv SET v=?2 WHERE k=?1", [k, invalid]).unwrap();
        let err = probe().unwrap_err();
        assert!(err.unsupported && err.module == "nfs-metadata" && err.reason.contains(k), "{k}: {err}");
        db.execute("UPDATE kv SET v=?2 WHERE k=?1", [k, original.as_str()]).unwrap();
    }
    assert!(probe().unwrap().is_empty());
}

/// An Agent registered for `alice` as control-panel registers it; its AgentRoot.
fn registered_agent(root: &Path) -> (PathBuf, name_lib::DID, ndn_lib::ObjId) {
    use name_lib::{generate_ed25519_key_pair, AgentDocument, DID};
    let owner = "alice";
    let did = DID::new("web", "agent.example.com");
    let (_, key) = generate_ed25519_key_pair();
    let doc = AgentDocument::new(
        did.clone(),
        DID::new("web", "alice.example.com"),
        serde_json::from_value(key).unwrap(),
    );
    let (object_id, _) =
        ndn_lib::build_named_object_by_json("agentdoc", &serde_json::to_value(&doc).unwrap());
    let agent_id = AgentId::from_agent_did(&did).unwrap();
    let spec = AgentSpec {
        schema_version: AGENT_SPEC_SCHEMA_VERSION,
        agent_id: agent_id.clone(),
        agent_did: did.clone(),
        agent_doc: doc,
        agent_doc_object_id: object_id.clone(),
        permission_mode: AgentPermissionMode::ReadWrite,
        binding: AgentServiceBinding {
            schema_version: AGENT_SPEC_SCHEMA_VERSION,
            agent_did: did.clone(),
            agent_doc_object_id: object_id.clone(),
            target_app_instance_id: format!("{agent_id}@{owner}").parse().unwrap(),
            service_name: "www".into(),
            generation: 1,
        },
        generation: 1,
    };
    let db = current_system_config(&root.join("local/system_config"));
    db.insert(
        agent_spec_key(owner, &agent_id).as_bytes(),
        serde_json::to_vec(&spec).unwrap(),
    )
    .unwrap();
    db.flush().unwrap();
    let agent = root.join("data/home").join(owner).join("agents").join(agent_id.as_str());
    (agent, did, object_id)
}

/// ver0 recorded the stamps of the installed programs in a run; an overlay
/// install replaces those programs.
#[test]
fn open_runs_name_their_programs_without_the_stamps_of_the_replaced_build() {
    use libopendan::protocol::*;
    use libopendan::state::AgentLayout;
    use serde_json::{json, Value};
    let installation = tempdir().unwrap();
    let volume = tempdir().unwrap();
    let root = installation.path().canonicalize().unwrap();
    let outside = volume.path().canonicalize().unwrap();
    let (agent, did, _) = registered_agent(&root);
    let layout = AgentLayout::new(&agent);
    fs::create_dir_all(layout.sessions_dir()).unwrap();
    let actor = json!({"principal": "app:example@alice"});
    let record = |run_id: &str, status: &str, programs: Value| {
        json!({
            "version": 7, "run_id": run_id, "status": status, "usage": {"total_tokens": 34299},
            "host": {"assembled_by": "libopendan", "env_check": {"env": {"A": "b"}, "bin_manifest": {
                "entries": {"helper": "00"}, "programs": programs, "tool_plan": null, "prepared_at_ms": 5,
            }}},
        })
    };
    let stamps = json!({"llm_understand_media.exe": "17146880:1797619398229142600", "agent-session.exe": "22078976:1797621920388786800"});
    let session = |sid: &str, location: PathBuf| {
        let text = location.to_str().unwrap();
        // A registry holds ordinary drive paths, the root arrives canonicalized.
        let text = text.strip_prefix(r"\\?\").unwrap_or(text);
        let entry = json!({"session_id": sid, "location": text, "kind": "work", "created_by": actor, "driver": actor, "status": SessionStatus::created(1)});
        fs::write(layout.registry_entry(sid), entry.to_string()).unwrap();
        let area = location.join(STATE_DIR);
        fs::create_dir_all(&area).unwrap();
        let config = json!({"schema": SESSION_CONFIG_SCHEMA, "session": {"session_id": sid, "agent_did": did, "kind": "work", "created_at_ms": 1, "created_by": actor, "driver": actor}});
        fs::write(area.join(SESSION_CONFIG_FILE), config.to_string()).unwrap();
        let mut state = json!(SessionState::initial(WorklogBoundary { committed_seq: 0, committed_bytes: 0 }, 1));
        state["live_run"] = json!({"run_id": "run-live"});
        state["process_stack"] = json!([
            {"entry": "main", "role": "caller", "run_id": "run-caller"},
            {"entry": "lost", "role": "caller", "run_id": "run-unreadable"},
            {"entry": "gone", "role": "caller", "run_id": "run-missing"},
        ]);
        fs::write(area.join(STATE_FILE), state.to_string()).unwrap();
        let runs = area.join("runs");
        for (id, status) in [("run-live", "running"), ("run-caller", "paused"), ("run-over", "completed")] {
            fs::create_dir_all(runs.join(id)).unwrap();
            fs::write(runs.join(id).join("run.json"), record(id, status, stamps.clone()).to_string()).unwrap();
        }
        fs::create_dir_all(runs.join("run-unreadable")).unwrap();
        fs::write(runs.join("run-unreadable/run.json"), b"{").unwrap();
        runs
    };
    let runs = session("goal-20261130-1", agent.join("sessions/goal-20261130-1"));
    let external = session("work-20261130-1", outside.join("work-20261130-1"));

    {
        let store = crate::transaction::Store::open(&root, &root.join("security")).unwrap();
        let work = store.work().unwrap();
        let changes = run(&root, work.path()).unwrap();
        let mut targets: Vec<_> = changes.iter().map(|change| change.target.clone()).collect();
        targets.sort();
        assert_eq!(targets, [runs.join("run-caller/run.json"), runs.join("run-live/run.json")]);
        store.apply(&changes, work.path(), "test").unwrap();
    }
    let names = json!(["agent-session.exe", "llm_understand_media.exe"]);
    let saved = |runs: &Path, id: &str| -> Value { serde_json::from_slice(&fs::read(runs.join(id).join("run.json")).unwrap()).unwrap() };
    assert_eq!(saved(&runs, "run-live"), record("run-live", "running", names.clone()), "nothing else changes");
    assert_eq!(saved(&runs, "run-caller"), record("run-caller", "paused", names));
    assert_eq!(saved(&runs, "run-over"), record("run-over", "completed", stamps.clone()));
    assert_eq!(saved(&external, "run-live"), record("run-live", "running", stamps.clone()));
    let files: Vec<_> = fs::read_dir(runs.join("run-live")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(files, ["run.json"], "nothing is left beside it");
    assert!(run(&root, tempdir().unwrap().path()).unwrap().is_empty(), "converted once");
}

#[test]
fn agent_root_records_require_their_marks() {
    use libopendan::agent_root::{RootIdentity, IDENTITY_FILE, SYNC_MANIFEST};
    use serde_json::json;
    let root = tempdir().unwrap();
    let probe = || run(root.path(), tempdir().unwrap().path());
    let (agent, did, object_id) = registered_agent(root.path());
    let put = |rel: &str, value: &[u8]| {
        let path = agent.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, value).unwrap();
        path
    };
    let to = |v: serde_json::Value| serde_json::to_vec(&v).unwrap();
    let identity = put(
        IDENTITY_FILE,
        &serde_json::to_vec(&RootIdentity::new(did.to_string(), Some(object_id))).unwrap(),
    );
    let sync = put(SYNC_MANIFEST, &to(json!({"version": 2, "files": {}})));
    let runtime = json!({
        "version": 5, "runtime_id": "laptop", "name": "Laptop", "runtime_host": "h1",
        "connector": {"type": "native"}, "availability": "available", "revision": 1,
        "registered_by": "owner", "registered_at_ms": 1, "updated_at_ms": 1,
    });
    let runtimes = put("state/runtimes/laptop.json", &to(runtime.clone()));
    put("state/runtimes/.laptop.json.tmp", b"being written");
    let workspace = json!({
        "version": 2, "runtime_host": "h1", "workspace_id": "reading", "name": "Reading",
        "description": "", "location": {"runtime_id": "private", "directory": "/srv/reading"},
        "usage": "private", "lifecycle": "active", "availability": "available", "revision": 1,
        "location_revision": 1, "created_at_ms": 1, "registered_at_ms": 1, "updated_at_ms": 1,
        "checked_at_ms": null, "registered_by": "owner", "source": "owner",
    });
    let workspaces = put("state/workspaces/reading.json", &to(workspace.clone()));
    let observation = r#"{"seq":1,"at_ms":1,"session_id":"s1","kind":"observation","summary":"x"}"#;
    let perception = put("state/perception/s1.jsonl", format!("{observation}\nnot json\n").as_bytes());
    put("state/perception/s1.jsonl.lock", b"");
    put(
        "state/goals/g1/goal.json",
        &to(json!({
            "schema": libopendan::protocol::GOAL_SCHEMA, "goal_id": "g1", "revision": 1, "title": "t",
            "objective": "o", "owner": "alice", "created_by": {"principal": "owner", "via": "owner"},
            "status": "active", "session": {"epoch": 1, "sid": "goal-g1-1"}, "created_at_ms": 1,
        })),
    );
    let job = json!({
        "schema": libopendan::goal_jobs::GOAL_JOB_SCHEMA, "goal_id": "g1", "job_id": "scan",
        "title": "t", "version": 1, "command": ["site", "sync"], "timeout_secs": 60, "enabled": true,
        "updated_at_ms": 1, "updated_by": "owner",
    });
    let jobs = put("state/goals/g1/jobs/scan/job.json", &to(job.clone()));
    let budget = libopendan::protocol::ActivationBudget { max_total_tokens: Some(1_000_000), ..Default::default() };
    libopendan::goal::set_owner_activation_budget(&agent, budget, "alice", 7).unwrap();
    let settings = agent.join(libopendan::goal::GOAL_SETTINGS_FILE);
    let unmarked_settings = json!({"activation": {"max_total_tokens": 1_000_000}, "updated_by": "alice", "updated_at_ms": 7});
    put("state/goals/g1/jobs/scan/data/index.json", b"site CLI data");
    assert!(probe().unwrap().is_empty());

    let other = |mut v: serde_json::Value, field: &str, value: serde_json::Value| {
        v[field] = value;
        to(v)
    };
    let mut unmarked_job = job.clone();
    unmarked_job.as_object_mut().unwrap().remove("schema");
    let claimed = std::fs::read(&identity).unwrap();
    let another = json!({"schema": "opendan.root_identity/1", "agent_did": "did:web:other.example.com"});
    std::fs::write(&identity, to(another)).unwrap();
    assert!(probe().unwrap().is_empty());
    std::fs::write(&identity, claimed).unwrap();
    refused_one_by_one(
        probe,
        "agent-storage",
        &[
            (&identity, &to(json!({"schema": "opendan.root_identity/1", "agent_did": did.to_string(), "owner": "alice"}))),
            (&identity, &to(json!({"agent_did": did.to_string()}))),
            (&sync, &to(json!({"version": 1, "files": {}}))),
            (&runtimes, &other(runtime.clone(), "version", 4.into())),
            (&runtimes, &other(runtime, "runtime_id", "desktop".into())),
            (&workspaces, &other(workspace.clone(), "version", 1.into())),
            (&workspaces, &other(workspace, "workspace_id", "writing".into())),
            (&perception, br#"{"seq":1,"at_ms":1,"session_id":"s1","kind":"run_digest"}
"#),
            (&jobs, &to(unmarked_job)),
            (&jobs, &other(job.clone(), "job_id", "other".into())),
            (&jobs, &other(job, "goal_id", "g2".into())),
            (&settings, &to(unmarked_settings.clone())),
            (&settings, &other(unmarked_settings.clone(), "schema", "opendan.goal_settings/2".into())),
        ],
    );
}

#[path = "../../../../test/install_plan_fixture.rs"]
mod install_plan_fixture;

/// Each of `invalid` at `key` is refused by `module`; `valid` then passes and is left as it is.
/// `context` is written first: the records `key` is checked against.
fn check_record(
    module: &str,
    context: &[(String, String)],
    key: &str,
    valid: &str,
    invalid: &[String],
) -> Vec<Failure> {
    let root = tempdir().unwrap();
    for (k, v) in context {
        set_config(root.path(), k, v.as_bytes());
    }
    let mut failures = Vec::new();
    for bad in invalid {
        set_config(root.path(), key, bad.as_bytes());
        let Err(failure) = run(root.path(), tempdir().unwrap().path()) else {
            panic!("{key} {bad}: accepted");
        };
        assert!(
            failure.unsupported && failure.module == module && failure.area == key,
            "{key} {bad}: {failure}"
        );
        failures.push(failure);
    }
    set_config(root.path(), key, valid.as_bytes());
    let result = run(root.path(), tempdir().unwrap().path());
    assert!(result.as_ref().is_ok_and(Vec::is_empty), "{key}: {result:?}");
    let db = sled::open(root.path().join("local/system_config")).unwrap();
    assert_eq!(db.get(key).unwrap().as_deref(), Some(valid.as_bytes()));
    failures
}

/// `record` with the field at `pointer` set to `value`, or removed.
fn edited(record: &str, pointer: &str, value: Option<serde_json::Value>) -> String {
    let mut record: serde_json::Value = serde_json::from_str(record).unwrap();
    let (parent, field) = pointer.rsplit_once('/').unwrap();
    let parent = record.pointer_mut(parent).unwrap().as_object_mut().unwrap();
    match value {
        Some(value) => drop(parent.insert(field.to_string(), value)),
        None => drop(parent.remove(field)),
    }
    record.to_string()
}

/// The value of `key` in the scheduler's boot template.
fn boot_template(key: &str) -> String {
    let template = include_str!("../../../../rootfs/etc/scheduler/boot.template.toml");
    let head = format!("\"{key}\" = \"\"\"");
    let body = &template[template.find(&head).unwrap() + head.len()..];
    body[..body.find("\"\"\"").unwrap()].trim().to_string()
}

#[test]
fn kernel_keys_are_read_as_activation_writes_them() {
    use serde_json::json;
    let zone = String::from_utf8(zone_config()).unwrap();
    for (key, valid, invalid) in [
        (
            "boot/config",
            zone,
            vec!["signed.payload".to_string(), json!({"zone_document": "signed.payload"}).to_string()],
        ),
        (
            ZONE_OWNER_USER_ID_KEY,
            json!("alice").to_string(),
            vec!["alice".to_string(), json!("alice@gmail.com").to_string()],
        ),
        (
            DEFAULT_DEVICE_KEY,
            json!("ood1").to_string(),
            vec!["ood1".to_string(), json!("").to_string()],
        ),
    ] {
        check_record("kernel-config", &[], key, &valid, &invalid);
    }
}

#[test]
fn user_groups_and_security_keys_are_read_as_their_writers_store_them() {
    use serde_json::json;
    let group = |id: &str| {
        json!({"group_id": id, "name": "Family", "updated_by": "alice", "created_at": 1, "updated_at": 1})
            .to_string()
    };
    let projections = serde_json::to_string(&ContactProjectionConfig {
        rules: default_contact_projection_rules(),
        updated_by: "alice".into(),
        updated_at: 1,
    })
    .unwrap();
    let (private_key, jwk) = name_lib::generate_ed25519_key_pair();
    let garbled = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n".to_string();
    for (key, valid, invalid) in [
        (
            "system/user_groups/family",
            group("family"),
            vec![group("friends"), edited(&group("family"), "/members", Some(json!(["bob"])))],
        ),
        (
            "system/user_groups/_projections",
            projections.clone(),
            vec![
                edited(&projections, "/version", Some(json!(1))),
                edited(&projections, "/rules", None),
            ],
        ),
        (
            "security/alice/key",
            private_key.clone(),
            vec!["device key".to_string(), jwk.to_string(), garbled.clone()],
        ),
        ("security/verify-hub/key", private_key.clone(), vec![jwk.to_string(), garbled.clone()]),
    ] {
        check_record("identity-config", &[], key, &valid, &invalid);
    }
}

#[test]
fn invitations_shares_and_app_logins_are_read_as_control_panel_writes_them() {
    use serde_json::json;
    let app = "notes.example.com@alice";
    let share_id = format!("inv-{}", "a".repeat(32));
    let did = "did:web:bob.example.com";
    let target = json!({"kind": "app", "app_instance_id": app});
    let invite = |id: &str, state: &str| {
        json!({"invite_id": id, "created_by": "alice", "created_at": 1, "state": state, "default_user_type": "user"})
            .to_string()
    };
    let binding = |did: &str, user: &str| {
        json!({"did": did, "user_id": user, "created_by": "alice", "created_at": 1}).to_string()
    };
    let consent = json!({"granted_at": 1, "profile_scope": 1});
    let consented = format!("did:web:zone.example.org|app:{app}");
    let share = |id: &str| {
        json!({
            "invite_id": id, "issuer": "alice", "target": target,
            "target_url": "https://notes.example.com/doc/1", "resource_id": "doc-1", "sharer": "alice",
            "title": "Doc", "operations": ["read"], "methods": {}, "audience": {"kind": "directed", "did": did},
            "expires_at": null,
        })
        .to_string()
    };
    let acceptance = |did: &str| {
        json!({"invite_id": share_id, "did": did, "target": target, "accepted_at": 1}).to_string()
    };
    let exclusive = |user: &str| {
        json!({
            "invite_id": "x1", "user_id": user, "issuer": {"kind": "user", "user_id": "alice"},
            "channel": {"kind": "email"}, "return_path": "/", "state": "active",
            "credential": {"version": 1, "digest": "d", "issued_at": 1, "expires_at": 2, "state": "active"},
            "created_at": 1, "updated_at": 1,
        })
        .to_string()
    };
    let identity =
        |user: &str| json!({"user_id": user, "created_at": 1, "last_issued_at": 1}).to_string();
    let cases: Vec<(String, String, Vec<String>)> = vec![
        (
            format!("{USER_INVITE_PREFIX}/inv1"),
            invite("inv1", "pending"),
            vec![invite("inv2", "pending"), invite("inv1", "used"), json!({"invite_id": "inv1"}).to_string()],
        ),
        (
            format!("{USER_INVITE_RECEIPTS_PREFIX}/inv1"),
            json!("bob").to_string(),
            vec!["bob".to_string(), json!("../bob").to_string()],
        ),
        (
            "services/control_panel/system_invite_issuers".to_string(),
            json!(["alice"]).to_string(),
            vec![json!([""]).to_string(), json!({"alice": true}).to_string()],
        ),
        (
            did_binding_key(did),
            binding(did, "bob"),
            vec![binding("did:web:carol.example.com", "bob"), binding(did, "../bob")],
        ),
        (
            "users/bob/federation_app_consents".to_string(),
            json!({consented.clone(): consent}).to_string(),
            vec![
                json!({app: consent}).to_string(),
                json!({consented.clone(): {"granted_at": 1}}).to_string(),
            ],
        ),
        (
            resource_share_key(&share_id),
            share(&share_id),
            vec![share(&format!("inv-{}", "b".repeat(32))), json!({"invite_id": share_id}).to_string()],
        ),
        (
            resource_share_acceptance_key(&share_id, did),
            acceptance(did),
            vec![acceptance("did:web:carol.example.com"), json!({"invite_id": share_id, "did": did}).to_string()],
        ),
        (
            resource_share_pending_key(&share_id, did),
            acceptance(did),
            vec![acceptance("did:web:carol.example.com")],
        ),
        (
            format!("{RESOURCE_SHARE_CALLBACKS_PREFIX}/{share_id}"),
            json!("secret").to_string(),
            vec!["secret".to_string(), json!("").to_string()],
        ),
        (
            format!("{RESOURCE_SHARE_REQUESTS_PREFIX}/digest"),
            json!({"invite_id": share_id, "digest": "d"}).to_string(),
            vec![
                json!({"invite_id": "inv1", "digest": "d"}).to_string(),
                json!({"invite_id": share_id, "digest": ""}).to_string(),
            ],
        ),
        (
            format!("{RESOURCE_SHARE_RECIPIENTS_PREFIX}/{share_id}"),
            json!({"source_id": "google", "email": "bob@example.com"}).to_string(),
            vec![json!({"source_id": "google", "email": "bob@example.com", "name": "bob"}).to_string()],
        ),
        (
            format!("{EXCLUSIVE_INVITE_PREFIX}/x1"),
            exclusive("bob"),
            vec![exclusive("../bob"), json!({"invite_id": "x1", "user_id": "bob"}).to_string()],
        ),
        (
            format!("{APP_LOGIN_PREFIX}/{app}"),
            json!({"enabled": true, "updated_by": "alice", "updated_at": 1}).to_string(),
            vec![json!({"enabled": "bob"}).to_string(), json!("on").to_string()],
        ),
        (
            format!("{APP_IDENTITIES_PREFIX}/{app}/digest"),
            identity("bob"),
            vec![identity("../bob"), json!({"user_id": "bob"}).to_string()],
        ),
    ];
    for (key, valid, invalid) in cases {
        for failure in check_record("sso-config", &[], &key, &valid, &invalid) {
            assert!(!failure.reason.contains("bob"), "{failure}");
        }
    }
}

#[test]
fn installation_and_node_records_are_read_as_their_writers_store_them() {
    use serde_json::json;
    let plan = install_plan_fixture::plan();
    let id = plan.app_instance_id.clone();
    let execution = InstallPlanExecutionRecord::new(plan.clone());
    let execution_key = execution.key.storage_key();
    let execution = serde_json::to_string(&execution).unwrap();

    let mut shortcut = SchedulerShortcutMutationPlan {
        schema_version: INSTALL_PLAN_EXECUTION_SCHEMA_VERSION,
        task_id: "shortcut-1".into(),
        shortcut_hostname: "notes".into(),
        target_app_instance_id: Some(id.clone()),
        plan_fingerprint: String::new(),
    };
    shortcut.plan_fingerprint = shortcut.expected_fingerprint();
    let shortcut_key = shortcut.storage_key();
    let shortcut = serde_json::to_string(&SchedulerShortcutMutationRecord {
        schema_version: INSTALL_PLAN_EXECUTION_SCHEMA_VERSION,
        plan: shortcut,
        state: SchedulerShortcutMutationState::Claimed,
        settings_revision: None,
        error: None,
        claimed_at: 1,
        updated_at: 1,
    })
    .unwrap();

    let install_settings = boot_template("system/install_settings");
    let policy =
        serde_json::to_string(&AppAvailabilityPolicy::owner_default(id.clone())).unwrap();
    let audit = json!({
        "schema_version": APP_AVAILABILITY_SCHEMA_VERSION, "app_instance_id": id,
        "updated_by": "alice", "updated_at": 1, "old_revision": 0, "new_revision": 1,
        "group_rule_count": 0, "user_rule_count": 0, "guest_allowed": false,
    })
    .to_string();
    let removal = serde_json::to_string(&AppRemovalRequest {
        task_id: "uninstall-1".into(),
        data_disposition: AppDataDisposition::Retain,
        requested_at: 1,
    })
    .unwrap();
    let report = serde_json::to_string(&AppNodeRemovalReport {
        app_instance_id: id.clone(),
        node_id: "ood1".into(),
        task_id: "uninstall-1".into(),
        data_disposition: AppDataDisposition::Delete,
        deleted_paths: vec!["data/home/alice/.local/share/notes".into()],
        kept_paths: Vec::new(),
        removed_volumes: Vec::new(),
        removed_packages: Vec::new(),
        removed_images: Vec::new(),
        errors: Vec::new(),
        completed_at: 1,
    })
    .unwrap();
    let gateway = boot_template("services/gateway/settings");
    let desired = json!({
        "schema": EXT_TOOLS_DESIRED_SCHEMA, "app_id": "", "version": "1.0.0", "pikg_digest": "sha256:00",
        "seed": true, "enabled": true, "platforms": ["linux-amd64"], "by": "alice", "at_ms": 1,
    })
    .to_string();
    let node = json!({
        "node_id": "ood1", "node_did": "did:web:ood1.zone.example.org", "kernel": {}, "apps": {},
        "frame_services": {}, "state": "running",
    })
    .to_string();
    let directory = aiws_node_directory_id("did:web:ood1.zone.example.org", "ws_demo", true);
    let node_settings = json!({"executor": {
        "owner_agents": {"enabled": true, "workdir_roots": ["/home/alice"]},
        "aiws_dirs": {&directory: {
            "schema":"aiws.directory/1",
            "root":format!("/home/alice/.buckyos-aiws/{directory}"),
            "run_as":{"uid":1001,"gid":1001}
        }}
    }}).to_string();
    let runtime = serde_json::to_string(&ModelRuntimeSettings::default()).unwrap();
    let cases: Vec<(String, String, Vec<String>)> = vec![
        (
            execution_key,
            execution.clone(),
            vec![
                edited(&execution, "/schema_version", Some(json!(0))),
                edited(&execution, "/legacy", Some(json!(true))),
                edited(&execution, "/key/task_id", Some(json!("install-2"))),
            ],
        ),
        (
            shortcut_key,
            shortcut.clone(),
            vec![
                edited(&shortcut, "/plan/plan_fingerprint", Some(json!("stale"))),
                edited(&shortcut, "/schema_version", Some(json!(2))),
            ],
        ),
        (
            "system/install_settings".to_string(),
            install_settings.clone(),
            vec![
                edited(&install_settings, "/agent_templates/jarvis.buckyos.bns.did/schema_version", Some(json!(2))),
                edited(&install_settings, "/legacy", Some(json!(true))),
            ],
        ),
        (
            app_availability_policy_key(&id),
            policy.clone(),
            vec![
                edited(&policy, "/schema_version", Some(json!(0))),
                edited(&policy, "/app_instance_id", Some(json!("files.example.com@alice"))),
            ],
        ),
        (
            app_availability_audit_key(&id, 1),
            audit.clone(),
            vec![edited(&audit, "/schema_version", None), edited(&audit, "/new_revision", Some(json!(2)))],
        ),
        (
            app_removal_request_key("alice", id.app_id()),
            removal.clone(),
            vec![
                edited(&removal, "/legacy", Some(json!(true))),
                edited(&removal, "/data_disposition", Some(json!("keep"))),
            ],
        ),
        (
            app_removal_report_key(&id, "ood1"),
            report.clone(),
            vec![edited(&report, "/node_id", Some(json!("ood2"))), edited(&report, "/completed_at", None)],
        ),
        (
            "services/gateway/settings".to_string(),
            gateway.clone(),
            vec![
                edited(&gateway, "/schema", None),
                edited(&gateway, "/schema", Some(json!("buckyos.gateway.settings.v0"))),
            ],
        ),
        (
            ext_tools_desired_key("ext-core"),
            desired.clone(),
            vec![edited(&desired, "/schema", None), edited(&desired, "/legacy", Some(json!(true)))],
        ),
        (
            "nodes/ood1/config".to_string(),
            node.clone(),
            vec![edited(&node, "/node_id", Some(json!("ood2"))), edited(&node, "/state", None)],
        ),
        (
            "nodes/ood1/settings".to_string(),
            node_settings.clone(),
            vec![
                edited(&node_settings, "/executor/owner_agents/enabled", None),
                edited(&node_settings, "/executor/legacy", Some(json!(true))),
                edited(&node_settings, &format!("/executor/aiws_dirs/{directory}/schema"), Some(json!("aiws.directory/2"))),
                edited(&node_settings, &format!("/executor/aiws_dirs/{directory}/root"), None),
            ],
        ),
        (
            "nodes/ood1/model_runtime/settings".to_string(),
            runtime.clone(),
            vec![
                edited(&runtime, "/schema", Some(json!("buckyos.model_runtime.settings/0"))),
                edited(&runtime, "/legacy", Some(json!(true))),
            ],
        ),
    ];
    for (key, valid, invalid) in cases {
        check_record("application-config", &[], &key, &valid, &invalid);
    }
}

/// `system/install_settings` as ver0 seeded it.
pub(crate) const VER0_INSTALL_SETTINGS: &str = r#"{
  "pre_install_apps": {
    "text-editor.buckyos.bns.did": {
      "schema_version": 1,
      "pikg_path": "data/cache/text-editor.buckyos.bns.did-0.1.0.pikg",
      "install_plan": {},
      "desktop_shortcut": {"name": "Text Editor"}
    },
    "buckyos-systest.buckyos.bns.did": {
      "schema_version": 1,
      "pikg_path": "data/cache/buckyos-systest.buckyos.bns.did-0.5.2.pikg",
      "install_plan": {}
    }
  },
  "agent_templates": {
    "jarvis.buckyos.bns.did": {
      "schema_version": 1,
      "pikg_path": "data/cache/jarvis.buckyos.bns.did-0.7.0.pikg"
    }
  }
}"#;

#[test]
fn ver0_install_settings_move_to_the_fixed_package_names_once() {
    use serde_json::{json, Value};

    const KEY: &str = "system/install_settings";
    const REVISION: &str = "__meta/revision/system/install_settings";
    const AIWORKSPACE: &str = "services/aiworkspace/settings";
    let ver0: Value = serde_json::from_str(VER0_INSTALL_SETTINGS).unwrap();
    let current: Value = serde_json::from_str(&boot_template(KEY)).unwrap();

    let (mut custom, mut custom_expected) = (ver0.clone(), current.clone());
    for settings in [&mut custom, &mut custom_expected] {
        let apps = &mut settings["pre_install_apps"];
        apps["text-editor.buckyos.bns.did"]["desktop_shortcut"]["name"] = "Notes".into();
        apps["text-editor.buckyos.bns.did"]["install_plan"] = json!({"target": {"os": "linux", "arch": "amd64"}});
        apps["buckyos-systest.buckyos.bns.did"]["pikg_path"] = "data/cache/buckyos-systest.buckyos.bns.did-0.5.1.pikg".into();
        apps["other.example.did"] = json!({
            "schema_version": 1, "install_plan": {},
            "pikg_path": "data/cache/text-editor.buckyos.bns.did-0.1.0.pikg"
        });
    }

    for (settings, expected, aiworkspace) in [
        (&ver0, &current, false),
        (&ver0, &current, true),
        (&custom, &custom_expected, false),
    ] {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("local/system_config");
        let db = current_system_config(&path);
        db.insert(KEY, settings.to_string().as_bytes()).unwrap();
        db.insert(REVISION, b"3").unwrap();
        if aiworkspace {
            let v1 = json!({"schema": AIWORKSPACE_SETTINGS_V1, "max_asset_bytes": 32 << 20});
            db.insert(AIWORKSPACE, v1.to_string().as_bytes()).unwrap();
        }
        db.flush().unwrap();
        drop(db);

        let store = crate::transaction::Store::open(&root, &root.join("security")).unwrap();
        let work = store.work().unwrap();
        let changes = run(&root, work.path()).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].target, path);
        store.apply(&changes, work.path(), "test").unwrap();

        let snapshot = SledStore::open_existing(&path).unwrap().snapshot().unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&snapshot[KEY.as_bytes()]).unwrap(), *expected);
        assert_eq!(snapshot[REVISION.as_bytes()], b"4");
        if aiworkspace {
            let raw = std::str::from_utf8(&snapshot[AIWORKSPACE.as_bytes()]).unwrap();
            assert_eq!(
                AiWorkspaceSettings::parse(raw).unwrap().max_asset_bytes,
                AiWorkspaceSettings::default().max_asset_bytes
            );
        }
        assert!(run(&root, store.work().unwrap().path()).unwrap().is_empty());
    }
}

#[test]
fn aiworkspace_migrates_only_the_old_default_upload_limit_once() {
    use serde_json::json;

    const KEY: &str = "services/aiworkspace/settings";
    const REVISION: &str = "__meta/revision/services/aiworkspace/settings";
    let default = AiWorkspaceSettings::default().max_asset_bytes;
    assert!(default > 32 << 20);
    for (limit, expected) in [(32 << 20, default), (8 << 20, 8 << 20), (64 << 20, 64 << 20), (0, 0)] {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("local/system_config");
        let mut settings = json!({
            "schema": "buckyos.aiworkspace.settings.v1",
            "max_asset_bytes": limit,
            "max_media_bytes": 123456789,
            "quota_bytes": 987654321,
            "wish": {"analyze_model": "my-model"}
        });
        let original = settings.to_string();
        assert!(AiWorkspaceSettings::parse(&original).is_err());
        let db = current_system_config(&path);
        db.insert(KEY, original.as_bytes()).unwrap();
        db.insert(REVISION, b"7").unwrap();
        db.insert("unrelated", b"unchanged").unwrap();
        db.flush().unwrap();
        drop(db);

        let store = crate::transaction::Store::open(&root, &root.join("security")).unwrap();
        let work = store.work().unwrap();
        let changes = run(&root, work.path()).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].target, path);
        let db = sled::open(&path).unwrap();
        assert_eq!(db.get(KEY).unwrap().unwrap().as_ref(), original.as_bytes());
        drop(db);
        store.apply(&changes, work.path(), "test").unwrap();

        let snapshot = SledStore::open_existing(&path).unwrap().snapshot().unwrap();
        let raw = std::str::from_utf8(&snapshot[KEY.as_bytes()]).unwrap();
        assert_eq!(AiWorkspaceSettings::parse(raw).unwrap().max_asset_bytes, expected);
        settings["schema"] = AIWORKSPACE_SETTINGS_SCHEMA.into();
        settings["max_asset_bytes"] = expected.into();
        assert_eq!(serde_json::from_str::<serde_json::Value>(raw).unwrap(), settings);
        assert_eq!(snapshot[REVISION.as_bytes()], b"8");
        assert_eq!(snapshot["unrelated".as_bytes()], b"unchanged");
        assert!(run(&root, store.work().unwrap().path()).unwrap().is_empty());
    }
}

#[test]
fn aiworkspace_keeps_an_explicit_32_mib_limit_after_upgrade_and_rejects_invalid_v1() {
    use serde_json::json;

    let current = json!({"schema": AIWORKSPACE_SETTINGS_SCHEMA, "max_asset_bytes": 32 << 20});
    let invalid = json!({"schema": "buckyos.aiworkspace.settings.v1", "max_asset_bytes": "33554432"});
    check_record(
        "service-settings",
        &[],
        "services/aiworkspace/settings",
        &current.to_string(),
        &[invalid.to_string()],
    );
}

#[test]
fn service_settings_are_read_as_their_services_seed_them() {
    use serde_json::json;
    for (key, settings) in [
        ("services/aiworkspace/settings", serde_json::to_string(&AiWorkspaceSettings::default())),
        ("services/nfs-server/settings", serde_json::to_string(&NfsServerSettings::default())),
        ("services/homestation/settings", serde_json::to_string(&HomeStationSettings::default())),
        ("services/msg-center/settings", serde_json::to_string(&MsgCenterSettings::default())),
        ("services/local-models/settings", serde_json::to_string(&LocalModelsSettings::default())),
    ] {
        let settings = settings.unwrap();
        let invalid = [
            edited(&settings, "/schema", None),
            edited(&settings, "/schema", Some(json!("buckyos.settings.v0"))),
            edited(&settings, "/legacy", Some(json!(true))),
        ];
        check_record("service-settings", &[], key, &settings, &invalid);
    }
    let quota = serde_json::to_string(&StagingQuota::default()).unwrap();
    check_record(
        "service-settings",
        &[],
        "services/control_panel/settings/pikg_staging",
        &quota,
        &[
            edited(&quota, "/principal_quota_bytes", Some(json!(0))),
            edited(&quota, "/legacy", Some(json!(true))),
        ],
    );
}

#[test]
fn local_driver_metadata_is_read_as_aicc_loads_it() {
    let root = tempdir().unwrap();
    let local = root.path().join("etc/aicc/driver_metadata/local");
    fs::create_dir_all(local.join("models")).unwrap();
    assert!(run(root.path(), tempdir().unwrap().path()).unwrap().is_empty());
    let provider = local.join("providers/vendor.json");
    fs::create_dir_all(provider.parent().unwrap()).unwrap();
    fs::write(&provider, br#"{"schema_version":1}"#).unwrap();
    let failure = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(failure.unsupported && failure.module == "service-settings", "{failure}");
    assert_eq!(fs::read(&provider).unwrap(), br#"{"schema_version":1}"#);
}

#[test]
fn feed_stores_are_read_as_config_feed_keeps_them() {
    for store in [
        "data/aicc/config_feed/aicc",
        "data/aicc/config_feed/aicc.v2",
        "data/var/local-models/config_feed/local-models",
        "data/var/local-models/config_feed/local-models.v3",
        "data/var/control-panel/config_feed/local-models",
    ] {
        let root = tempdir().unwrap();
        let dir = root.path().join(store);
        fs::create_dir_all(dir.join("merged")).unwrap();
        fs::write(dir.join("sources.json"), b"{}").unwrap();
        assert!(run(root.path(), tempdir().unwrap().path()).unwrap().is_empty());
        fs::write(dir.join("sources.json"), br#"{"sources":[]}"#).unwrap();
        let failure = run(root.path(), tempdir().unwrap().path()).unwrap_err();
        assert!(failure.unsupported && failure.module == "config-feed", "{failure}");
        fs::write(dir.join("sources.json"), b"{}").unwrap();
        fs::write(dir.join("merged/state.json"), br#"{"format":"buckyos.config-feed.state.v0"}"#).unwrap();
        let failure = run(root.path(), tempdir().unwrap().path()).unwrap_err();
        assert!(failure.unsupported && failure.module == "config-feed", "{failure}");
    }
}

#[test]
fn agent_records_are_read_as_control_panel_writes_them() {
    use name_lib::{generate_ed25519_key_pair, AgentDocument, DID};
    use serde_json::json;
    let owner = "alice";
    let did = DID::new("web", "agent.example.com");
    let agent_id = AgentId::from_agent_did(&did).unwrap();
    let (private_key, jwk) = generate_ed25519_key_pair();
    let (other_key, _) = generate_ed25519_key_pair();
    let doc = AgentDocument::new(
        did.clone(),
        DID::new("web", "alice.example.com"),
        serde_json::from_value(jwk).unwrap(),
    );
    let (object_id, _) =
        ndn_lib::build_named_object_by_json("agentdoc", &serde_json::to_value(&doc).unwrap());
    let target: AppInstanceId = format!("{agent_id}@{owner}").parse().unwrap();
    let spec = AgentSpec {
        schema_version: AGENT_SPEC_SCHEMA_VERSION,
        agent_id: agent_id.clone(),
        agent_did: did.clone(),
        agent_doc: doc,
        agent_doc_object_id: object_id.clone(),
        permission_mode: AgentPermissionMode::ReadWrite,
        binding: AgentServiceBinding {
            schema_version: AGENT_SPEC_SCHEMA_VERSION,
            agent_did: did.clone(),
            agent_doc_object_id: object_id.clone(),
            target_app_instance_id: target.clone(),
            service_name: "www".into(),
            generation: 1,
        },
        generation: 1,
    };
    let record = AgentInstallRecord {
        schema_version: AGENT_SPEC_SCHEMA_VERSION,
        agent_id: agent_id.clone(),
        agent_doc_object_id: object_id.clone(),
        target_app_instance_id: target,
        service_name: "www".into(),
        generation: 1,
        state: AgentInstallState::Ready,
        step: AgentCreateStep::Done,
        last_error: None,
        idempotency_key: "create-1".into(),
        request_fingerprint: "fingerprint".into(),
        pending_spec: None,
        runtime_task_id: None,
        tunnel_state: AgentTunnelState::None,
        template_id: "jarvis".into(),
        template_source: AgentTemplateSource::Bundled,
        template_app_did: DID::new("web", "jarvis.example.com"),
        template_app_doc_object_id: object_id.clone(),
        template_version: "0.7.0".into(),
        created_at: 1,
        updated_at: 1,
    };
    let context = vec![
        (agent_spec_key(owner, &agent_id), serde_json::to_string(&spec).unwrap()),
        (
            agent_install_record_key(owner, &agent_id),
            serde_json::to_string(&record).unwrap(),
        ),
    ];
    let agent = |leaf: &str| format!("users/{owner}/agents/{agent_id}/{leaf}");
    let settings = serde_json::to_string(&AgentSettings::default()).unwrap();
    let template = |app: &str| {
        json!({
            "app_did": DID::new("web", app), "app_doc_object_id": object_id, "version": "0.7.0",
            "digest": "sha256:00", "bucket_key": "jarvis", "bucket_version": 1, "installed_at": 1,
        })
        .to_string()
    };
    let executor_id = "123e4567-e89b-12d3-a456-426614174000";
    let executor = |id: &str| {
        json!({
            "device": {
                "executor_id": id, "name": "laptop", "owner_user_id": owner, "enabled": true,
                "generation": 1, "profiles": {}, "limits": ExecutorLimits::default(), "created_at_ms": 1,
            },
            "credential_sha256": "0".repeat(64),
        })
        .to_string()
    };
    let slot = json!({"owner_user_id": owner, "agent_id": agent_id.as_str(), "acquired_at": 1}).to_string();
    let cases: Vec<(String, String, Vec<String>)> = vec![
        (
            agent("settings"),
            settings.clone(),
            vec![edited(&settings, "/schema_version", None), edited(&settings, "/legacy", Some(json!(true)))],
        ),
        (
            agent("profile"),
            json!({"display_name": "Agent"}).to_string(),
            vec![json!({"display_name": 1}).to_string()],
        ),
        (agent("key"), private_key.clone(), vec![other_key, "device key".to_string()]),
        (
            user_main_agent_key(owner),
            json!({"agent_id": agent_id.as_str()}).to_string(),
            vec![
                json!({"agent_id": "Agent Example"}).to_string(),
                json!({"agent_id": agent_id.as_str(), "explicit": true}).to_string(),
            ],
        ),
        (
            format!("users/{owner}/agent_templates/jarvis.example.com"),
            template("jarvis.example.com"),
            vec![
                template("other.example.com"),
                edited(&template("jarvis.example.com"), "/legacy", Some(json!(true))),
            ],
        ),
        (
            agent_name_reservation_key(&agent_id),
            json!({"owner_user_id": owner}).to_string(),
            vec![
                json!({"owner_user_id": "bob"}).to_string(),
                json!({"owner_user_id": owner, "agent_did": did}).to_string(),
            ],
        ),
        (
            format!("{AGENT_EXECUTOR_RECORDS_KEY}/{executor_id}"),
            executor(executor_id),
            vec![
                executor("123e4567-e89b-12d3-a456-426614174001"),
                edited(&executor(executor_id), "/device/legacy", Some(json!(true))),
            ],
        ),
        (
            AGENT_SLOT_KEY.to_string(),
            slot.clone(),
            vec![
                edited(&slot, "/agent_id", Some(json!("other.example.com"))),
                edited(&slot, "/acquired_at", None),
            ],
        ),
    ];
    for (key, valid, invalid) in cases {
        check_record("agent-config", &context, &key, &valid, &invalid);
    }
    // Without the spec the key is checked on its own.
    check_record(
        "agent-config",
        &context[1..],
        &agent("key"),
        &private_key,
        &["device key".to_string()],
    );
}

#[test]
fn owner_resource_records_are_read_as_control_panel_writes_them() {
    use buckyos_api::owner_resource::*;
    use serde_json::json;
    let digest = "a".repeat(64);
    let other = "b".repeat(64);
    let binding =
        |slot: &str| serde_json::to_string(&ResourceBinding::new(slot, "default", 1)).unwrap();
    let alias =
        |name: &str| serde_json::to_string(&ObjectAliasRecord::new(name, "disabled", 1)).unwrap();
    let operation = serde_json::to_string(&OwnerOperation::new(
        ResourceBinding::new("todo", "default", 1),
        "record-1".into(),
        "key-1".into(),
        "input-1".into(),
    ))
    .unwrap();
    let share = serde_json::to_string(&OwnerShareRecord::new("alice", true)).unwrap();
    let cases: Vec<(String, String, Vec<String>)> = vec![
        (
            "users/alice/resource_bindings/todo".to_string(),
            binding("todo"),
            vec![binding("calendar"), edited(&binding("todo"), "/schema_version", None)],
        ),
        (
            "users/alice/object_aliases/notes.inbox".to_string(),
            alias("notes.inbox"),
            vec![
                alias("notes.archive"),
                edited(&alias("notes.inbox"), "/schema_version", Some(json!(2))),
            ],
        ),
        (
            format!("services/control_panel/owner_records/bindings/{digest}"),
            binding("todo"),
            vec![
                edited(&binding("todo"), "/mode", Some(json!("shared"))),
                edited(&binding("todo"), "/legacy", Some(json!(true))),
            ],
        ),
        (
            "services/control_panel/owner_records/binding_graph".to_string(),
            json!({digest.clone(): other.clone()}).to_string(),
            vec![
                json!({"alice/todo": other.clone()}).to_string(),
                json!([[digest.clone(), other.clone()]]).to_string(),
            ],
        ),
        (
            format!("services/control_panel/owner_operations/{digest}"),
            operation.clone(),
            vec![
                edited(&operation, "/record_id", None),
                edited(&operation, "/schema_version", Some(json!(0))),
            ],
        ),
        (
            format!("services/control_panel/owner_shares/{digest}"),
            share.clone(),
            vec![edited(&share, "/legacy", Some(json!(true)))],
        ),
    ];
    for (key, valid, invalid) in cases {
        check_record("owner-resources", &[], &key, &valid, &invalid);
    }
    // Records are keyed by the digest of their subject.
    let root = tempdir().unwrap();
    set_config(root.path(), "services/control_panel/owner_shares/alice", share.as_bytes());
    let failure = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(failure.unsupported && failure.module == "owner-resources", "{failure}");
}

/// The executor records of a ver0 Zone with a declared runtime `baseline` (dropped in ba8842760).
pub(crate) fn ver0_executor_records() -> Vec<(String, serde_json::Value)> {
    use serde_json::json;
    let profile = json!({
        "workdir_roots": ["/home/alice"], "principals": ["did:web:jarvis.zone.example.org"],
        "ops": ["open_stream", "describe", "read"], "baseline": "extended"
    });
    vec![
        (
            "nodes/ood1/settings".into(),
            json!({"executor": {
                "enabled": true, "profiles": {"dev": profile},
                "owner_agents": {"enabled": true, "workdir_roots": ["/home/alice"], "computer": "observe", "baseline": "standard"}
            }}),
        ),
        (
            "nodes/ood1/config".into(),
            json!({
                "node_id": "ood1", "node_did": "did:web:ood1.zone.example.org", "kernel": {}, "apps": {},
                "frame_services": {}, "state": "running",
                "executor": {"enabled": true, "revision": "sha256:00", "generation": 3, "auth_valid_until_ms": 1,
                             "profiles": {"dev": profile, "agent-0123456789ab": profile}}
            }),
        ),
        (
            "services/control_panel/agent_executors/5f0c2b9e-7a1d-4c53-9d0e-0b6a3c1f2e44".into(),
            json!({
                "device": {
                    "executor_id": "5f0c2b9e-7a1d-4c53-9d0e-0b6a3c1f2e44", "name": "friend-pc", "owner_user_id": "alice",
                    "enabled": true, "expires_at_ms": null, "generation": 1, "created_at_ms": 1,
                    "limits": ExecutorLimits::default(), "profiles": {"main": profile}
                },
                "credential_sha256": "sha"
            }),
        ),
    ]
}

/// `value` without any `baseline` field.
pub(crate) fn without_baselines(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => map
            .iter()
            .filter(|(k, _)| *k != "baseline")
            .map(|(k, v)| (k.clone(), without_baselines(v)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        other => other.clone(),
    }
}

#[test]
fn ver0_executor_baselines_are_dropped_with_the_other_system_config_changes_once() {
    use serde_json::{json, Value};

    let records = ver0_executor_records();
    for (key, value) in &records {
        assert!(serde_json::to_string(value).unwrap().contains("baseline"));
        let accepted = match key.split('/').next().unwrap() {
            "nodes" if key.ends_with("settings") => serde_json::from_value::<NodeSettings>(value.clone()).is_ok(),
            "nodes" => serde_json::from_value::<NodeConfig>(value.clone()).is_ok(),
            _ => serde_json::from_value::<AgentExecutorRecord>(value.clone()).is_ok(),
        };
        assert!(!accepted, "{key}: this release no longer reads a baseline");
    }
    for others in [false, true] {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("local/system_config");
        let db = current_system_config(&path);
        for (key, value) in &records {
            db.insert(key.as_str(), value.to_string().as_bytes()).unwrap();
        }
        db.insert("system/agent_slot_unrelated", b"kept").unwrap();
        if others {
            db.insert("system/install_settings", VER0_INSTALL_SETTINGS.as_bytes()).unwrap();
            let v1 = json!({"schema": AIWORKSPACE_SETTINGS_V1, "max_asset_bytes": 32 << 20});
            db.insert("services/aiworkspace/settings", v1.to_string().as_bytes()).unwrap();
        }
        db.flush().unwrap();
        drop(db);

        let store = crate::transaction::Store::open(&root, &root.join("security")).unwrap();
        let work = store.work().unwrap();
        let changes = run(&root, work.path()).unwrap();
        assert_eq!(changes.len(), 1, "one write of the store: {changes:?}");
        assert_eq!(changes[0].target, path);
        store.apply(&changes, work.path(), "test").unwrap();

        let snapshot = SledStore::open_existing(&path).unwrap().snapshot().unwrap();
        for (key, value) in &records {
            let restored: Value = serde_json::from_slice(&snapshot[key.as_bytes()]).unwrap();
            assert_eq!(restored, without_baselines(value), "{key}");
        }
        assert_eq!(snapshot[b"system/agent_slot_unrelated".as_slice()], b"kept");
        if others {
            let settings: Value = serde_json::from_slice(&snapshot[b"system/install_settings".as_slice()]).unwrap();
            assert_eq!(settings, serde_json::from_str::<Value>(&boot_template("system/install_settings")).unwrap());
            let raw = std::str::from_utf8(&snapshot[b"services/aiworkspace/settings".as_slice()]).unwrap();
            assert!(AiWorkspaceSettings::parse(raw).is_ok());
        }
        assert!(run(&root, store.work().unwrap().path()).unwrap().is_empty(), "nothing is left to change");
    }
}

/// A 1.0 Workspace folder as ver0 wrote it: a table with a formula cell and an ordinary one.
pub(crate) fn ver0_workspace(dir: &Path, id: &str) {
    use aiworkspace_store::schema::{DOC_DDL, LOCAL_DDL};
    fs::create_dir_all(dir).unwrap();
    let doc = Connection::open(dir.join("doc.sqlite")).unwrap();
    doc.execute_batch(DOC_DDL).unwrap();
    for (name, value) in [("workspace_id", id), ("format_version", "1.0"), ("storage_schema_version", "7")] {
        doc.execute("INSERT INTO workspace_meta VALUES (?1,?2)", [name, value]).unwrap();
    }
    doc.execute(
        "INSERT INTO entities (entity_id,type_id,schema_version,payload_json,created_seq,meta_rev,content_rev,life_rev) VALUES ('budget','buckyos.table-source',1,'{}',1,1,1,1)",
        [],
    )
    .unwrap();
    let formula = r#"{"title":"门票","price":"30.00","n":2,"total":{"$formula":{"lang":"aiws","version":"1","expr":"price * n"}}}"#;
    doc.execute(
        "INSERT INTO table_records (source_id,record_id,values_json,revs_json,meta_json,created_seq,rev) VALUES ('budget','r1',?1,'{}','{}',1,1)",
        [formula],
    )
    .unwrap();
    let local = Connection::open(dir.join("local.sqlite")).unwrap();
    local.execute_batch(LOCAL_DDL).unwrap();
    local.pragma_update(None, "user_version", 1).unwrap();
}

/// `format_version` and the first record's values of the Workspace document at `path`.
pub(crate) fn workspace_state(path: &Path) -> (String, serde_json::Value) {
    let db = Connection::open(path).unwrap();
    let version = db
        .query_row("SELECT value FROM workspace_meta WHERE key='format_version'", [], |r| r.get(0))
        .unwrap();
    let values: String = db
        .query_row("SELECT values_json FROM table_records WHERE record_id='r1'", [], |r| r.get(0))
        .unwrap();
    (version, serde_json::from_str(&values).unwrap())
}

#[test]
fn aiworkspace_v2_disarms_device_releases_in_live_and_deleted_workspaces() {
    use aiworkspace_store::schema::{LOCAL_SCHEMA_VERSION, MACRO_DDL};
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = root.join("data/aiworkspace");
    let folders = [data.join("workspaces/ws_active"), data.join("trash/ws_deleted-1765000000000")];
    for (folder, id) in folders.iter().zip(["ws_active", "ws_deleted"]) {
        ver0_workspace(folder, id);
        let local = Connection::open(folder.join("local.sqlite")).unwrap();
        local.execute_batch(MACRO_DDL).unwrap();
        local.execute_batch(r#"
            PRAGMA user_version=2;
            INSERT INTO macro_releases VALUES
              ('a','wish',1,'open','digest','{}','alice','now',NULL,NULL,NULL,NULL),
              ('b','wish',2,'ready','digest','{}','alice','now',NULL,NULL,NULL,NULL),
              ('c','wish',0,'trial','digest','{}','alice','now',NULL,NULL,NULL,NULL);
            INSERT INTO macro_schedules VALUES ('wish','a',60,'{}','on',NULL,1,NULL,'alice','now');
            INSERT INTO runs(run_id,program,principal,idem_key,state,params_json,result_json,created_at,updated_at) VALUES
              ('r','wish','alice','key','running','{"release_id":"a"}','{"exec":{"claim_hash":"token","tokens":{"x":"token"}}}','now','now'),
              ('q','wish','alice','other','queued','{"release_id":"b"}',NULL,'now','now'),
              ('v3','wish','alice','ordinary','running','{}',NULL,'now','now');
            INSERT INTO run_steps VALUES ('r','step',1,1,'exec','dev','old','op','{}','{}','started',NULL,'now',NULL);
        "#).unwrap();
    }
    let store = crate::transaction::Store::open(&root, &root.join("security")).unwrap();
    let work = store.work().unwrap();
    let changes = run(&root, work.path()).unwrap();
    store.apply(&changes, work.path(), "test").unwrap();
    for folder in folders {
        let local = Connection::open(folder.join("local.sqlite")).unwrap();
        let count = |sql| local.query_row(sql, [], |r| r.get::<_, u32>(0)).unwrap();
        assert_eq!(count("PRAGMA user_version"), LOCAL_SCHEMA_VERSION);
        assert_eq!(count("SELECT COUNT(*) FROM macro_releases WHERE state='stopped'"), 3);
        assert_eq!(count("SELECT COUNT(*) FROM macro_grants"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM macro_schedules WHERE state='off'"), 1);
        assert_eq!(count(r#"SELECT COUNT(*) FROM runs WHERE state='interrupted' AND result_json NOT LIKE '%"token"%' AND json_extract(result_json,'$.error.sub_code')='LEGACY_RELEASE'"#), 2);
        assert_eq!(count("SELECT COUNT(*) FROM runs WHERE run_id='v3' AND state='running'"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM run_steps WHERE op_id='op' AND state='unknown'"), 1);
        assert_eq!(workspace_state(&folder.join("doc.sqlite")).1["title"], "门票");
    }
    assert!(run(&root, store.work().unwrap().path()).unwrap().is_empty());
}

#[test]
fn trash_holds_workspaces_of_its_own_category_converted_like_the_ones_in_use() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let trash = root.join("data/aiworkspace/trash");
    let deleted = trash.join("ws_2611abcd-1765000000000");
    let replaced = trash.join("restore_abcdefghijklmnopqrstuvwxyz");
    let ignored = trash.join("not-a-trash-entry");
    ver0_workspace(&deleted, "ws_2611abcd");
    ver0_workspace(&replaced, "ws_other");
    fs::create_dir_all(&ignored).unwrap();
    fs::write(ignored.join("doc.sqlite"), b"never opened").unwrap();
    assert_eq!(aiworkspace_store::trash_entry("restore_abcdefghijklmnopqrstuvwxyz"), Some(aiworkspace_store::TrashEntry::Replaced));

    let store = crate::transaction::Store::open(&root, &root.join("security")).unwrap();
    let work = store.work().unwrap();
    let changes = run(&root, work.path()).unwrap();
    let mut targets: Vec<_> = changes.iter().map(|c| c.target.clone()).collect();
    targets.sort();
    assert_eq!(targets, vec![replaced.join("doc.sqlite"), replaced.join("local.sqlite"), deleted.join("doc.sqlite"), deleted.join("local.sqlite")]);
    assert_eq!(workspace_state(&deleted.join("doc.sqlite")).0, "1.0", "the folder is not changed before apply");
    store.apply(&changes, work.path(), "test").unwrap();
    for folder in [&deleted, &replaced] {
        let (version, values) = workspace_state(&folder.join("doc.sqlite"));
        assert_eq!(version, "1.5");
        assert_eq!(values, serde_json::json!({"title": "门票", "price": "30.00", "n": 2}), "the formula cell is empty");
    }
    assert!(run(&root, store.work().unwrap().path()).unwrap().is_empty(), "a current folder is not changed");

    // the trash folder must hold the Workspace its name says, and be readable
    let moved = trash.join("ws_moved-1765000000001");
    fs::rename(&deleted, &moved).unwrap();
    let err = run(&root, tempdir().unwrap().path()).unwrap_err();
    assert!(err.unsupported && err.module == "aiworkspace-trash" && err.reason.contains("identity"), "{err}");
    fs::rename(&moved, &deleted).unwrap();
    fs::remove_file(replaced.join("local.sqlite")).unwrap();
    let err = run(&root, tempdir().unwrap().path()).unwrap_err();
    assert!(err.unsupported && err.module == "aiworkspace-trash" && err.area == replaced.display().to_string(), "{err}");
}

#[test]
fn a_converted_trash_folder_releases_its_objects_when_it_expires() {
    use aiworkspace_store::objects::ObjectStore;
    use aiworkspace_store::Service;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::Arc;

    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = root.join("data/aiworkspace");
    let objects = ObjectStore::embedded(
        &dir.path().join("objects"),
        buckyos_api::aiworkspace_bucket_decls(),
        Some(buckyos_api::AIWORKSPACE_STORAGE_QUOTA_MIB),
    )
    .unwrap();
    let clock = Arc::new(AtomicI64::new(1_791_100_800_000));
    let service = || {
        let c = clock.clone();
        Service::open_with_clock(&data, objects.clone(), Arc::new(move || c.load(Ordering::SeqCst))).unwrap()
    };
    let alice = aiworkspace_store::Caller::user("alice");
    let svc = service();
    let id = svc.create_workspace(&alice, "旧工作区", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let key = {
        let h = svc.workspace(&id).unwrap();
        let mut ws = h.lock().unwrap();
        let staged = ws.stage_asset(&alice, b"a picture").unwrap();
        let oid = staged["object_id"].as_str().unwrap().to_string();
        let ops = serde_json::json!([{ "op": "entity.create", "entity_id": "pic", "type_id": "buckyos.asset-ref",
            "parent_id": "data", "order_key": "p", "name": "pic", "payload": { "object_id": oid } }]);
        let commit = serde_json::json!({ "protocol_version": "1.0", "workspace_id": id, "epoch": ws.epoch,
            "idempotency_key": "pic", "operations": ops });
        let r = ws.commit(&commit, &alice, &Default::default());
        assert_eq!(r["status"], "accepted", "{r}");
        format!("{id}/{oid}")
    };
    let bucket = aiworkspace_store::objects::bucket_id("alice", "assets").unwrap();
    assert!(objects.binding(&bucket, &key).unwrap().is_some());
    svc.delete_workspace(&alice, &id).unwrap();
    drop(svc);
    // as ver0 left it: a 1.0 document the service no longer opens
    let folder = fs::read_dir(data.join("trash")).unwrap().next().unwrap().unwrap().path();
    Connection::open(folder.join("doc.sqlite"))
        .unwrap()
        .execute("UPDATE workspace_meta SET value='1.0' WHERE key='format_version'", [])
        .unwrap();
    let store = crate::transaction::Store::open(&root, &root.join("security")).unwrap();
    let work = store.work().unwrap();
    let changes = run(&root, work.path()).unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    store.apply(&changes, work.path(), "test").unwrap();

    clock.fetch_add(aiworkspace_store::service::TRASH_RETENTION_MS + 1, Ordering::SeqCst);
    let swept = service().sweep().unwrap();
    assert_eq!(swept["trash_dropped"], 1, "{swept}");
    assert!(!folder.exists());
    assert!(objects.binding(&bucket, &key).unwrap().is_none(), "the folder's objects are released");
}

#[test]
fn resolver_cache_entries_are_read_as_the_resolver_answers_them() {
    use serde_json::json;
    let jwt = |claims: serde_json::Value| {
        let (key, _) = name_lib::generate_ed25519_key_pair();
        let key = jsonwebtoken::EncodingKey::from_ed_pem(key.as_bytes()).unwrap();
        jsonwebtoken::encode(&jsonwebtoken::Header::new(jsonwebtoken::Algorithm::EdDSA), &claims, &key).unwrap()
    };
    let group = "resolver/cache/did:web:team.zone.example.org/did";
    let app = "resolver/cache/did:bns:notes.alice/app";
    let doc = jwt(json!({"id": "did:web:team.zone.example.org", "iat": 100, "exp": 200}));
    let state = json!({"document_status": "active", "doc_type": "group", "authority_seq": 3, "document_version": 100,
        "effective_owner": "did:bns:alice", "updated_by": "msg-center", "updated_at": 1}).to_string();
    let context = vec![(format!("{group}/doc"), doc.clone())];
    let invalid = [
        json!({"document_status": "published"}).to_string(),
        json!({"doc_type": "group"}).to_string(),
        json!({"document_status": "migrated", "doc_type": "group"}).to_string(),
        "not json".to_string(),
    ];
    check_record("resolver-cache", &context, &format!("{group}/state"), &state, &invalid);
    // a `did` slot that points at the slot of its type carries no document; a typed slot always does when active
    let pointer = json!({"document_status": "active", "doc_type": "app"}).to_string();
    check_record("resolver-cache", &[], "resolver/cache/did:bns:notes.alice/did/state", &pointer, &[]);
    let active = json!({"document_status": "active"}).to_string();
    let context = vec![(format!("{app}/doc"), jwt(json!({"name": "notes"})))];
    let failures = check_record("resolver-cache", &context, &format!("{app}/state"), &json!({"document_status": "revoked"}).to_string(), &[active]);
    assert!(failures[0].reason.contains("iat"), "{}", failures[0]);
    check_record("resolver-cache", &[], &format!("{app}/metadata"), "free text", &[]);
    for key in ["resolver/cache/did:bns:x/app/extra", "resolver/cache/did:bns:x", "resolver/cache/did:bns:x/app/state/more"] {
        let root = tempdir().unwrap();
        set_config(root.path(), key, b"{}");
        let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
        assert!(err.unsupported && err.module == "resolver-cache", "{key}: {err}");
    }
}

#[test]
fn desktop_sessions_need_the_format_the_desktop_reads() {
    use serde_json::json;
    let layout = json!({"v": 1, "reset": 0, "desktop": [{"id": "files", "type": "app", "page": 0, "x": 0, "y": 1}]}).to_string();
    let invalid = [
        json!({"v": 2, "reset": 0}).to_string(),
        json!({"reset": 0}).to_string(),
        "null".to_string(),
        "not json".to_string(),
    ];
    check_record("desktop-sessions", &[], "users/alice/desktop/pc/layout", &layout, &invalid);
    check_record("desktop-sessions", &[], "users/alice/desktop/phone/taskbar", &json!({"v": 1, "pinned": true}).to_string(), &invalid);
    check_record("desktop-sessions", &[], "users/alice/desktop/pad/appearance", &json!({"v": 1, "iconSize": "large"}).to_string(), &invalid);
    // What ver0 wrote for the whole account has no format, nor has a session made through the API.
    for key in ["users/alice/desktop/default/appearance", "users/alice/desktop/default/client_home", "users/alice/desktop/pc/_meta", "users/alice/desktop/4f1c/layout"] {
        check_record("desktop-sessions", &[], key, &json!({"wallpaper": null}).to_string(), &[]);
    }
}

#[test]
fn intent_handlers_are_app_pages() {
    use serde_json::json;
    let handler = json!({"schema_version": 1, "app": "notes", "path": "/save"}).to_string();
    let invalid = [
        json!({"schema_version": 2, "app": "notes", "path": "/save"}).to_string(),
        json!({"schema_version": 1, "app": "notes", "path": "//elsewhere"}).to_string(),
        json!({"schema_version": 1, "app": "notes", "path": "/save", "extra": 1}).to_string(),
    ];
    check_record("invoke-handlers", &[], "users/alice/invoke/file.saveas", &handler, &invalid);
    check_record("invoke-handlers", &[], "system/invoke/app.install", &handler, &invalid);
    let root = tempdir().unwrap();
    set_config(root.path(), "system/invoke/app.install/extra", handler.as_bytes());
    let err = run(root.path(), tempdir().unwrap().path()).unwrap_err();
    assert!(err.unsupported && err.module == "invoke-handlers", "{err}");
}

#[test]
fn terminal_layouts_require_the_current_schema_and_a_real_selected_tab() {
    use buckyos_api::terminal_layout::{Layout, PREFIX};
    let key = format!("{PREFIX}{}", "0".repeat(64));
    let mut layout = Layout::default();
    let valid = serde_json::to_string(&layout).unwrap();
    layout.schema_version = 2;
    let future = serde_json::to_string(&layout).unwrap();
    layout.schema_version = 1;
    layout.selected = Some(uuid::Uuid::new_v4().to_string());
    check_record("terminal-layouts", &[], &key, &valid, &[
        future, serde_json::to_string(&layout).unwrap(), "{}".into(),
    ]);
}
