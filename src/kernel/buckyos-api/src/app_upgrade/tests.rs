use super::*;

struct Root(PathBuf);

impl Root {
    fn new() -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("upgrade-{:032x}", rand::random::<u128>()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn spec(version: u32) -> AppServiceSpec {
    let mut fixture: Value = serde_json::from_str(include_str!(
        "../../../scheduler/src/testdata/no_model_rounds.golden.json"
    ))
    .unwrap();
    let mut s: AppServiceSpec = serde_json::from_value(
        fixture[0]["written"]["users/alice/apps/notes.alice.bns.did/spec"].take(),
    )
    .unwrap();
    let doc = &mut s.app_doc;
    doc.pkg_list.script = doc.pkg_list.amd64_docker_image.take();
    doc.version = format!("{version}.0.0");
    doc.service_config_tips.rdb_instances = serde_json::from_value(json!({"library":{
        "backend":"sqlite","version":version,"connection":"sqlite:$partdata/custom/library.db"
    }}))
    .unwrap();
    s.spec_config.rdb_instances = doc
        .service_config_tips
        .rdb_instances
        .iter()
        .map(|(n, d)| (n.clone(), d.to_config()))
        .collect();
    s.deployment.task_id = format!("task-{version}");
    s.deployment.spec_generation = version.into();
    if version > 1 {
        doc.schema_version = 2;
        doc.service_config_tips.rdb_upgrade = Some(AppRdbUpgrade {
            mode: AppUpgradeMode::Offline,
            resources: vec![AppRdbUpgradeResource {
                name: "library".into(),
                partition: U,
                target: version,
                readable: (1..version).collect(),
                steps: (1..version)
                    .map(|v| AppRdbStep {
                        from: v,
                        to: v + 1,
                        id: format!("step-{v}"),
                        digest: format!("sha256:{v:064x}"),
                    })
                    .collect(),
            }],
        });
    }
    s
}

fn inspect(
    root: &Path,
    old: Option<&AppServiceSpec>,
    s: &AppServiceSpec,
) -> Result<Option<AppUpgradePlan>, String> {
    inspect_app_upgrade(
        root,
        &s.app_instance_id,
        old,
        &s.app_doc,
        &s.spec_config.rdb_instances,
    )
}

fn config(s: &AppServiceSpec) -> AppServiceInstanceConfig {
    AppServiceInstanceConfig::new("node", s).unwrap()
}

fn legacy(root: &Path, s: &AppServiceSpec) -> PathBuf {
    let p = resolve_app_rdb(
        root,
        s.app_id().as_str(),
        "alice",
        &s.spec_config.rdb_instances,
        "library",
        Some(U),
    )
    .unwrap()
    .path;
    create(&p, 1);
    p
}

fn create(path: &Path, v: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    Connection::open(path)
        .unwrap()
        .execute_batch(&format!("CREATE TABLE t(x); PRAGMA user_version={v};"))
        .unwrap();
}

#[test]
fn inspect_real_data_and_confirm_stable_sources() {
    let root = Root::new();
    let r = &root.0;
    let one = spec(1);
    let mut three = spec(3);
    let path = legacy(r, &one);
    assert!(inspect(r, Some(&one), &one).unwrap().is_none());
    let plan = inspect(r, Some(&one), &three).unwrap().unwrap();
    assert_eq!(plan.resources[0].steps.len(), 2);
    assert!(!app_upgrade_catalog_path(r, &one.app_instance_id)
        .unwrap()
        .exists());
    Connection::open(&path)
        .unwrap()
        .execute("INSERT INTO t VALUES(zeroblob(800000))", [])
        .unwrap();
    let after = inspect(r, Some(&one), &three).unwrap().unwrap();
    assert_eq!(plan.fingerprint_material(), after.fingerprint_material());
    assert!(after.required_bytes > plan.required_bytes);
    assert!(check_space(r, &one.app_instance_id, u64::MAX).is_err());
    three
        .app_doc
        .service_config_tips
        .rdb_upgrade
        .as_mut()
        .unwrap()
        .resources[0]
        .steps
        .remove(0);
    assert!(inspect(r, Some(&one), &three).is_err());
    let mut plain = spec(2);
    plain.app_doc.service_config_tips.rdb_upgrade = None;
    plain.app_doc.schema_version = 1;
    assert!(inspect(r, Some(&one), &plain).is_err());
    Connection::open(&path)
        .unwrap()
        .execute_batch("PRAGMA user_version=0")
        .unwrap();
    assert!(inspect(r, Some(&one), &three)
        .unwrap_err()
        .contains("unknown_database"));
    let mut config = one.spec_config.rdb_instances.clone();
    config.get_mut("library").unwrap().connection =
        "sqlite:$partdata/.BUCKYOS-RDB/catalog.sqlite".into();
    assert!(app_rdb_paths(r, one.app_id().as_str(), "alice", &config).is_err());
}

#[test]
fn failed_prepare_retry_and_lost_commit_response() {
    let root = Root::new();
    let r = &root.0;
    let one = spec(1);
    let mut two = spec(2);
    let id = &one.app_instance_id;
    let original = legacy(r, &one);
    two.spec_config.rdb_upgrade = inspect(r, Some(&one), &two).unwrap();
    let first = config(&two);
    begin_app_upgrade(r, &first).unwrap();
    let status = read_app_upgrade_status(r, id).unwrap().unwrap();
    let abandoned = status.targets[0].copy_id.clone();
    let source = status.sources[0].copy_id.clone();
    assert_eq!(
        app_upgrade_rdb(r, &first, "library", None, Some(&source), Some("task-2"))
            .unwrap()
            .0
            .path,
        original
    );
    assert!(app_upgrade_rdb(r, &first, "library", None, None, None).is_err());
    assert!(app_upgrade_rdb(r, &config(&one), "library", None, None, None).is_err());
    let abandoned_file =
        app_upgrade_rdb(r, &first, "library", None, Some(&abandoned), Some("task-2"))
            .unwrap()
            .0
            .path;
    create(&abandoned_file, 2);
    cancel_app_upgrade(r, &first.deployment).unwrap();
    assert!(begin_app_upgrade(r, &first).is_err());
    assert_eq!(
        app_upgrade_rdb(r, &config(&one), "library", None, None, None)
            .unwrap()
            .0
            .path,
        original
    );
    Connection::open(&original)
        .unwrap()
        .execute("INSERT INTO t VALUES(42)", [])
        .unwrap();
    two.deployment.task_id = "retry".into();
    two.spec_config.rdb_upgrade = inspect(r, Some(&one), &two).unwrap();
    let retry = config(&two);
    begin_app_upgrade(r, &retry).unwrap();
    let status = read_app_upgrade_status(r, id).unwrap().unwrap();
    assert_ne!(status.targets[0].copy_id, abandoned);
    let path = app_upgrade_rdb(
        r,
        &retry,
        "library",
        None,
        Some(&status.targets[0].copy_id),
        Some("retry"),
    )
    .unwrap()
    .0
    .path;
    create(&path, 2);
    let ready = || app_upgrade_call(r, &retry, "upgrade.ready", json!({"taskId":"retry"}));
    assert!(ready().is_err());
    let release = || {
        app_upgrade_call(
            r,
            &retry,
            "upgrade.release",
            json!({"taskId":"retry","copyIds":[source]}),
        )
    };
    release().unwrap();
    begin_app_upgrade(r, &retry).unwrap();
    assert_eq!(ready().unwrap()["phase"], "serving");
    Connection::open(&path)
        .unwrap()
        .execute("INSERT INTO t VALUES(73)", [])
        .unwrap();
    assert!(cancel_app_upgrade(r, &retry.deployment).is_err());
    fail_app_upgrade(r, &retry, "post-commit").unwrap();
    begin_app_upgrade(r, &retry).unwrap();
    ready().unwrap();
    release().unwrap();
    assert_eq!(
        app_upgrade_rdb(r, &retry, "library", None, None, None)
            .unwrap()
            .0
            .path,
        path
    );
    assert!(inspect(r, Some(&two), &one).is_err());
    assert!(original.exists() && abandoned_file.exists());
    collect_app_upgrade_copies(r, &retry).unwrap();
    assert!(original.exists() && abandoned_file.exists());
    change(r, id, false, |cat| {
        for entry in cat
            .copies
            .values_mut()
            .filter(|entry| entry.retain_until.is_some())
        {
            entry.retain_until = Some(1);
        }
        Ok(())
    })
    .unwrap();
    assert!(collect_app_upgrade_copies(r, &first).is_err());
    assert!(original.exists() && abandoned_file.exists());
    collect_app_upgrade_copies(r, &retry).unwrap();
    assert!(!original.exists() && !abandoned_file.exists() && path.exists());
    let reinstall = inspect(r, None, &two).unwrap().unwrap();
    assert_eq!(reinstall.reason, "reinstall");
    assert_eq!(reinstall.required_bytes, 0);
    let mut updated = two.clone();
    updated.deployment.task_id = "code-only".into();
    updated.spec_config.rdb_upgrade = Some(reinstall);
    let next = config(&updated);
    begin_app_upgrade(r, &next).unwrap();
    let reused = read_app_upgrade_status(r, id).unwrap().unwrap();
    assert_eq!(reused.targets, status.targets);
    assert!(
        app_upgrade_rdb(
            r,
            &next,
            "library",
            None,
            Some(&reused.targets[0].copy_id),
            Some("code-only")
        )
        .unwrap()
        .1
    );
    app_upgrade_call(r, &next, "upgrade.ready", json!({"taskId":"code-only"})).unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row("SELECT x FROM t", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        73
    );
    drop(db);
    fs::remove_file(path).unwrap();
    assert!(begin_app_upgrade(r, &next).is_err());
    assert!(inspect(r, Some(&updated), &two).is_err());
}

#[test]
fn interrupted_publication_can_fail_without_allocating_a_target() {
    let root = Root::new();
    let r = &root.0;
    let one = spec(1);
    let mut two = spec(2);
    let path = legacy(r, &one);
    two.spec_config.rdb_upgrade = inspect(r, Some(&one), &two).unwrap();
    let cfg = config(&two);
    fail_app_upgrade(r, &cfg, "download_failed").unwrap();
    let s = read_app_upgrade_status(r, &one.app_instance_id)
        .unwrap()
        .unwrap();
    assert_eq!(s.phase, "failed");
    assert!(begin_app_upgrade(r, &cfg).is_err());
    assert_eq!(
        app_upgrade_rdb(r, &config(&one), "library", None, None, None)
            .unwrap()
            .0
            .path,
        path
    );
}

#[test]
fn a_late_first_write_at_the_old_connection_requires_a_fresh_plan() {
    let root = Root::new();
    let r = &root.0;
    let one = spec(1);
    let mut two = spec(2);
    let template = "sqlite:$partdata/new/library.db";
    two.spec_config
        .rdb_instances
        .get_mut("library")
        .unwrap()
        .connection = template.into();
    two.app_doc
        .service_config_tips
        .rdb_instances
        .get_mut("library")
        .unwrap()
        .connection = Some(template.into());
    two.spec_config.rdb_upgrade = inspect(r, Some(&one), &two).unwrap();
    let old = legacy(r, &one);
    let cfg = config(&two);
    assert_eq!(begin_app_upgrade(r, &cfg), Err(STALE));
    fail_app_upgrade(r, &cfg, "reinspect").unwrap();
    assert_eq!(
        app_upgrade_rdb(r, &config(&one), "library", None, None, None)
            .unwrap()
            .0
            .path,
        old
    );
    let actual = inspect(r, Some(&one), &two).unwrap().unwrap();
    assert_eq!(actual.resources[0].sources[0].version, 1);
    assert_ne!(
        actual.fingerprint_material(),
        two.spec_config.rdb_upgrade.unwrap().fingerprint_material()
    );
}

#[test]
fn full_disk_and_missing_catalog_never_create_a_new_writer() {
    let root = Root::new();
    let r = &root.0;
    let one = spec(1);
    let mut two = spec(2);
    let id = &one.app_instance_id;
    let path = legacy(r, &one);
    two.spec_config.rdb_upgrade = inspect(r, Some(&one), &two).unwrap();
    let cfg = config(&two);
    begin_app_upgrade(r, &cfg).unwrap();
    let state = read_app_upgrade_status(r, id).unwrap().unwrap();
    let key = &state.targets[0].copy_id;
    let db_path = app_upgrade_rdb(r, &cfg, "library", None, Some(key), Some(&state.task_id))
        .unwrap()
        .0
        .path;
    create(&db_path, 2);
    record_app_upgrade_open(r, &cfg, key).unwrap();
    let db = Connection::open(&db_path).unwrap();
    db.execute_batch("INSERT INTO t VALUES (1); PRAGMA max_page_count=2")
        .unwrap();
    let err = db
        .execute("INSERT INTO t VALUES(zeroblob(100000))", [])
        .unwrap_err();
    assert_eq!(err.sqlite_error_code(), Some(rusqlite::ErrorCode::DiskFull));
    drop(db);
    begin_app_upgrade(r, &cfg).unwrap();
    let state = read_app_upgrade_status(r, id).unwrap().unwrap();
    assert_eq!(state.reason, "resume");
    assert_eq!(state.sources.len(), 1);
    assert_eq!(state.targets[0].copy_id, *key);
    assert!(app_upgrade_rdb(r, &cfg, "library", None, None, None).is_err());
    let original = fs::read(&db_path).unwrap();
    fs::remove_file(&db_path).unwrap();
    assert_eq!(begin_app_upgrade(r, &cfg), Err(MISSING));
    fs::write(&db_path, &original).unwrap();
    let catalog = app_upgrade_catalog_path(r, id).unwrap();
    fs::remove_file(&catalog).unwrap();
    assert_eq!(begin_app_upgrade(r, &cfg), Err(INVALID));
    assert_eq!(fail_app_upgrade(r, &cfg, "lost"), Err(INVALID));
    assert!(!catalog.exists());
    fs::write(&catalog, []).unwrap();
    assert_eq!(begin_app_upgrade(r, &cfg), Err(INVALID));
    assert!(path.exists());
    assert_eq!(fs::read(db_path).unwrap(), original);
}

#[test]
fn takeover_preserves_sources_and_refreshes_only_observed_progress() {
    let root = Root::new();
    let r = &root.0;
    let one = spec(1);
    let mut two = spec(2);
    legacy(r, &one);
    two.app_doc
        .service_config_tips
        .rdb_upgrade
        .as_mut()
        .unwrap()
        .mode = AppUpgradeMode::Progressive;
    two.spec_config.rdb_upgrade = inspect(r, Some(&one), &two).unwrap();
    let cfg = config(&two);
    let id = &one.app_instance_id;
    begin_app_upgrade(r, &cfg).unwrap();
    let s = read_app_upgrade_status(r, id).unwrap().unwrap();
    let path = app_upgrade_rdb(
        r,
        &cfg,
        "library",
        None,
        Some(&s.targets[0].copy_id),
        Some(&s.task_id),
    )
    .unwrap()
    .0
    .path;
    create(&path, 2);
    app_upgrade_call(r, &cfg, "upgrade.ready", json!({"taskId":s.task_id})).unwrap();
    assert!(inspect(r, Some(&two), &spec(2)).is_err());
    let mut changed = two.clone();
    changed
        .app_doc
        .service_config_tips
        .rdb_upgrade
        .as_mut()
        .unwrap()
        .resources[0]
        .steps[0]
        .id = "other".into();
    assert!(inspect(r, Some(&two), &changed).is_err());
    let mut three = spec(3);
    three.spec_config.rdb_upgrade = inspect(r, Some(&two), &three).unwrap();
    app_upgrade_call(
        r,
        &cfg,
        "upgrade.progress",
        json!({"taskId":s.task_id,"progress":{"done":17}}),
    )
    .unwrap();
    let updated = inspect(r, Some(&two), &three).unwrap().unwrap();
    assert_eq!(
        updated.fingerprint_material(),
        three
            .spec_config
            .rdb_upgrade
            .as_ref()
            .unwrap()
            .fingerprint_material()
    );
    begin_app_upgrade(r, &config(&three)).unwrap();
    let status = read_app_upgrade_status(r, id).unwrap().unwrap();
    assert_eq!(status.inherited_task.unwrap().progress["done"], 17);
    assert_eq!(
        status.sources.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![2, 1]
    );
    assert!(app_upgrade_call(r, &cfg, "upgrade.ready", json!({"taskId":s.task_id})).is_err());
    cancel_app_upgrade(r, &three.deployment).unwrap();
    begin_app_upgrade(r, &cfg).unwrap();
    let old = app_upgrade_call(r, &cfg, "upgrade.status", json!({})).unwrap();
    assert_eq!(old["sources"], json!(s.sources));
    assert_eq!(old["phase"], "serving");
}
