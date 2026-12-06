use super::*;

#[test]
fn executor_serde_roundtrip() {
    let app = TaskExecutor::App {
        target_id: Some("t1".into()),
        app_id: "app".into(),
        app_instance_id: Some("i1".into()),
    };
    let json = serde_json::to_value(&app).unwrap();
    assert_eq!(json["kind"], "App");
    let back: TaskExecutor = serde_json::from_value(json).unwrap();
    assert_eq!(back, app);

    let unbound_json = serde_json::to_value(TaskExecutor::Unbound).unwrap();
    assert_eq!(unbound_json["kind"], "Unbound");
}

#[test]
fn error_code_roundtrip() {
    let err = task_mgr_error(TASK_ERR_REVISION_CONFLICT, "expected 3, found 5");
    assert_eq!(task_mgr_error_code(&err), Some(TASK_ERR_REVISION_CONFLICT));

    let denied = task_mgr_error(TASK_ERR_PERMISSION_DENIED, "no Control action");
    assert!(matches!(denied, RPCErrors::NoPermission(_)));
    assert_eq!(
        task_mgr_error_code(&denied),
        Some(TASK_ERR_PERMISSION_DENIED)
    );

    let unrelated = RPCErrors::ReasonError("task_not_found_elsewhere: x".into());
    assert_eq!(task_mgr_error_code(&unrelated), None);

    // As the kRPC client returns a server's error.
    let over_krpc = |e: RPCErrors| RPCErrors::ReasonError(format!("rpc call error: {e}"));
    let missing = over_krpc(task_mgr_error(TASK_ERR_NOT_FOUND, "work-981e"));
    assert_eq!(task_mgr_error_code(&missing), Some(TASK_ERR_NOT_FOUND));
    let denied = over_krpc(task_mgr_error(TASK_ERR_PERMISSION_DENIED, "no Control action"));
    assert_eq!(
        task_mgr_error_code(&denied),
        Some(TASK_ERR_PERMISSION_DENIED)
    );
    let first = over_krpc(task_mgr_error(
        TASK_ERR_REVISION_CONFLICT,
        "retry after task_not_found",
    ));
    assert_eq!(
        task_mgr_error_code(&first),
        Some(TASK_ERR_REVISION_CONFLICT)
    );
}

#[test]
fn digest_is_key_order_insensitive() {
    let a = json!({"b": 1, "a": {"y": 2, "x": [1, 2]}});
    let b = json!({"a": {"x": [1, 2], "y": 2}, "b": 1});
    assert_eq!(compute_task_input_digest(&a), compute_task_input_digest(&b));
    assert_ne!(
        compute_task_input_digest(&a),
        compute_task_input_digest(&json!({"a": {"x": [2, 1], "y": 2}, "b": 1}))
    );
}

#[test]
fn builtin_catalog_covers_every_task_data_type() {
    let schemas = builtin_task_schemas();
    let registered: std::collections::HashSet<&str> = schemas
        .iter()
        .map(|schema| schema.schema_id.as_str())
        .collect();
    for kind in crate::TaskDataType::ALL {
        let schema_id = task_schema_id_for(*kind);
        assert!(
            registered.contains(schema_id),
            "task data type {} maps to schema {} which is not in the built-in catalog",
            kind,
            schema_id
        );
    }
}

#[test]
fn builtin_catalog_has_no_duplicate_ids() {
    let schemas = builtin_task_schemas();
    let unique: std::collections::HashSet<(&String, u32)> = schemas
        .iter()
        .map(|schema| (&schema.schema_id, schema.schema_version))
        .collect();
    assert_eq!(
        unique.len(),
        schemas.len(),
        "duplicate built-in schema revision"
    );
    for schema in &schemas {
        assert!(
            !schema.allowed_executor_kinds.is_empty(),
            "{} has no allowed executor kind",
            schema.schema_id
        );
        assert!(
            schema.schema_id.contains("/v"),
            "{} is missing its major version suffix",
            schema.schema_id
        );
    }
}

#[test]
fn download_notify_revision_is_the_latest_and_marked() {
    let schemas = builtin_task_schemas();
    let downloads: Vec<&TaskSchemaDefinition> = schemas
        .iter()
        .filter(|schema| schema.schema_id == DOWNLOAD_TASK_SCHEMA_ID)
        .collect();
    let latest = downloads
        .iter()
        .max_by_key(|schema| schema.schema_version)
        .unwrap();
    assert_eq!(latest.schema_version, DOWNLOAD_TASK_SCHEMA_NOTIFY_VERSION);
    assert_eq!(latest.system_notify(), Some(TaskSystemNotify::Progress));
    assert!(latest.user_creatable);
    let first = downloads
        .iter()
        .find(|schema| schema.schema_version == 1)
        .unwrap();
    assert_eq!(first.system_notify(), None);
    assert_eq!(
        serde_json::to_value(TaskSystemNotify::Completion).unwrap(),
        json!("completion")
    );
}

#[test]
fn control_profile_serde() {
    let profile = TaskControlProfile {
        pause: ControlAvailability::Available,
        resume: ControlAvailability::Unavailable {
            reason: Some("not yet started".into()),
        },
        cancel: CancelCapability::Safe,
        updated_at: 42,
    };
    let json = serde_json::to_value(&profile).unwrap();
    assert_eq!(json["pause"]["kind"], "Available");
    assert_eq!(json["cancel"]["kind"], "Safe");
    let back: TaskControlProfile = serde_json::from_value(json).unwrap();
    assert_eq!(back, profile);
}
