use super::*;
use ndn_lib::NamedObject;
use std::str::FromStr;

fn sample_target() -> InstallTarget {
    InstallTarget {
        node_did: None,
        node_id: Some("ood1".to_string()),
        os: "linux".to_string(),
        arch: "x86_64".to_string(),
        kernel_version: None,
        runtime_version: None,
        capabilities: BTreeMap::new(),
    }
}

#[test]
fn install_readiness_serializes_to_protocol_strings() {
    assert_eq!(
        serde_json::to_string(&InstallReadiness::OfflineReady).unwrap(),
        "\"OFFLINE_READY\""
    );
    assert_eq!(
        serde_json::to_string(&InstallReadiness::TrustResolutionRequired).unwrap(),
        "\"TRUST_RESOLUTION_REQUIRED\""
    );
    assert_eq!(
        serde_json::to_string(&InstallErrorCode::IdentityRevoked).unwrap(),
        "\"IDENTITY_REVOKED\""
    );
    assert_eq!(
        serde_json::to_string(&InstallPolicy::LocalDeveloper).unwrap(),
        "\"LOCAL_DEVELOPER\""
    );
}

#[test]
fn install_params_reject_unknown_fields_and_default_auto_start() {
    let params: InstallParams = serde_json::from_value(json!({})).unwrap();
    assert!(params.auto_start);
    assert!(params.permissions.is_empty());
    let params: InstallParams = serde_json::from_value(json!({
        "permissions": [{
            "scope_path": "user/home",
            "required": true,
            "actions": ["read"],
            "exp": null
        }]
    }))
    .unwrap();
    assert_eq!(params.permissions[0].scope_path, "user/home");
    assert!(serde_json::from_value::<InstallParams>(json!({
        "sub_hostname": "legacy"
    }))
    .is_err());
}

#[test]
fn missing_expired_unknown_have_distinct_codes() {
    let did = DID::new("bns", "demo.tester");
    let missing = InstallError::from_document_status(
        InstallStage::Resolve,
        DocumentStatus::Missing,
        &did,
    );
    let expired = InstallError::from_document_status(
        InstallStage::Resolve,
        DocumentStatus::Expired,
        &did,
    );
    let unknown = InstallError::from_document_status(
        InstallStage::Resolve,
        DocumentStatus::Unknown,
        &did,
    );
    let revoked = InstallError::from_document_status(
        InstallStage::Resolve,
        DocumentStatus::Revoked,
        &did,
    );

    assert_eq!(missing.code, InstallErrorCode::IdentityNotPublished);
    assert_eq!(expired.code, InstallErrorCode::IdentityExpired);
    assert_eq!(unknown.code, InstallErrorCode::TrustResolutionRequired);
    assert_eq!(revoked.code, InstallErrorCode::IdentityRevoked);
    assert!(!missing.retryable);
    assert!(unknown.retryable);
    assert!(!revoked.retryable);

    let codes = [missing.code, expired.code, unknown.code, revoked.code];
    let unique: std::collections::BTreeSet<String> = codes
        .iter()
        .map(|code| serde_json::to_string(code).unwrap())
        .collect();
    assert_eq!(
        unique.len(),
        4,
        "Missing/Expired/Unknown/Revoked 不得共享错误码"
    );
}

#[test]
fn readiness_compose_priority_matches_protocol() {
    // Trust Ready + Content Missing => CONTENT_DOWNLOAD_REQUIRED
    let readiness = PlanReadiness::compose(
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::NotReady,
        ReadinessState::Ready,
        ReadinessState::Ready,
        DocumentStatus::Active,
    );
    assert_eq!(readiness.install, InstallReadiness::ContentDownloadRequired);

    // Content Ready + Trust Missing => TRUST_RESOLUTION_REQUIRED
    let readiness = PlanReadiness::compose(
        ReadinessState::Ready,
        ReadinessState::NotReady,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        DocumentStatus::Unknown,
    );
    assert_eq!(readiness.install, InstallReadiness::TrustResolutionRequired);

    // Revoked 压倒一切。
    let readiness = PlanReadiness::compose(
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        DocumentStatus::Revoked,
    );
    assert_eq!(readiness.install, InstallReadiness::IdentityRevoked);

    // 全 ready => OFFLINE_READY
    let readiness = PlanReadiness::compose(
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        DocumentStatus::Active,
    );
    assert_eq!(readiness.install, InstallReadiness::OfflineReady);

    // 目标不支持。
    let readiness = PlanReadiness::compose(
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::Ready,
        ReadinessState::NotReady,
        ReadinessState::Ready,
        DocumentStatus::Active,
    );
    assert_eq!(readiness.install, InstallReadiness::UnsupportedTarget);
}

#[test]
fn plan_fingerprint_is_stable_and_sensitive() {
    let app_doc = crate::generate_scheduler_service_doc();
    let (obj_id, _) = app_doc.gen_obj_id();
    let target = sample_target();
    let app = AppDocumentRef {
        did: DID::new("bns", "demo.tester"),
        object_id: obj_id.clone(),
        show_name: "Demo".to_string(),
        version: "1.0.0".to_string(),
    };
    let mut resolution = DidResolutionSnapshot {
        app_did: app.did.clone(),
        doc_type: AppDocType,
        app_doc_object_id: Some(obj_id),
        local_authority_app_doc_object_id: None,
        resolver_id: Some("test".to_string()),
        document_status: DocumentStatus::Active,
        document_version: Some(3),
        authority_seq: Some(3),
        effective_owner: Some(DID::new("bns", "tester")),
        expected_owner: Some(DID::new("bns", "tester")),
        evidence: Some(DidEvidenceLevel::Anchored),
        verification_status: Some(DidVerificationStatus::Passed),
        cache_status: Some(DidCacheStatus::ZoneHit),
        doc_hash: None,
        warnings: vec![],
        migration_target: None,
        resolved_at: Some(1),
    };
    let params = InstallParams {
        selected_components: vec!["full".to_string()],
        ..Default::default()
    };
    let config = ServiceSpecConfig::default();
    let packages = vec![SelectedPackage {
        sub_pkg_name: "full".to_string(),
        pkg_id: "demo#1.0.0".to_string(),
        package_meta_id: Some(ObjId::new_by_raw("pkg".to_string(), vec![2u8; 32])),
        docker_image_name: None,
        docker_image_digest: None,
        required: true,
    }];
    let app_instance_id = AppInstanceId::from_app_did(&app.did, "tester").unwrap();
    let task_id = "install:demo".to_string();
    let source_identity = InstallSourceIdentity::Catalog {
        app_doc_object_id: app.object_id.clone(),
    };
    let contents = Vec::new();

    let fp1 = InstallPlan::compute_fingerprint(
        InstallPlanUse::FreshInstall,
        &task_id,
        &app_instance_id,
        "tester",
        &source_identity,
        &app,
        &app_doc,
        &resolution,
        &target,
        &params,
        &config,
        &packages,
        &contents,
    );
    let fp2 = InstallPlan::compute_fingerprint(
        InstallPlanUse::FreshInstall,
        &task_id,
        &app_instance_id,
        "tester",
        &source_identity,
        &app,
        &app_doc,
        &resolution,
        &target,
        &params,
        &config,
        &packages,
        &contents,
    );
    assert_eq!(fp1, fp2, "同输入 fingerprint 必须稳定");

    let mut permission_params = params.clone();
    permission_params.permissions.push(PermissionItem {
        scope_path: "wan".to_string(),
        required: false,
        actions: vec![],
        exp: None,
    });
    let permission_fp = InstallPlan::compute_fingerprint(
        InstallPlanUse::FreshInstall,
        &task_id,
        &app_instance_id,
        "tester",
        &source_identity,
        &app,
        &app_doc,
        &resolution,
        &target,
        &permission_params,
        &config,
        &packages,
        &contents,
    );
    assert_ne!(fp1, permission_fp, "权限选择必须进入 fingerprint");

    // document_version 变化 => fingerprint 变化。
    resolution.document_version = Some(4);
    let fp3 = InstallPlan::compute_fingerprint(
        InstallPlanUse::FreshInstall,
        &task_id,
        &app_instance_id,
        "tester",
        &source_identity,
        &app,
        &app_doc,
        &resolution,
        &target,
        &params,
        &config,
        &packages,
        &contents,
    );
    assert_ne!(fp1, fp3);
    resolution.document_version = Some(3);

    // target 变化 => fingerprint 变化。
    let mut other_target = sample_target();
    other_target.arch = "aarch64".to_string();
    let fp4 = InstallPlan::compute_fingerprint(
        InstallPlanUse::FreshInstall,
        &task_id,
        &app_instance_id,
        "tester",
        &source_identity,
        &app,
        &app_doc,
        &resolution,
        &other_target,
        &params,
        &config,
        &packages,
        &contents,
    );
    assert_ne!(fp1, fp4);

    resolution.verification_status = Some(DidVerificationStatus::Failed);
    let fp5 = InstallPlan::compute_fingerprint(
        InstallPlanUse::FreshInstall,
        &task_id,
        &app_instance_id,
        "tester",
        &source_identity,
        &app,
        &app_doc,
        &resolution,
        &target,
        &params,
        &config,
        &packages,
        &contents,
    );
    assert_ne!(fp1, fp5, "trust evidence changes must invalidate approval");
}

#[test]
fn app_instance_id_is_owner_scoped() {
    let did = DID::new("bns", "demo.tester");
    let alice = AppInstanceId::from_app_did(&did, "alice").unwrap();
    let bob = AppInstanceId::from_app_did(&did, "bob").unwrap();
    assert_ne!(alice, bob);
    assert_eq!(AppInstanceId::from_str(&alice.to_string()).unwrap(), alice);
}

#[test]
fn transaction_state_stage_bookkeeping() {
    let mut state = InstallTransactionState::default();
    state.stage = Some(InstallStage::Resolve);
    state.mark_stage_completed(InstallStage::Resolve);
    state.mark_stage_completed(InstallStage::Inspect);
    assert!(state.is_stage_completed(InstallStage::Resolve));
    assert_eq!(state.stage, Some(InstallStage::Acquire));
    assert_eq!(state.stage_revision, 2);

    // 从 Inspect 失效：Resolve 保留，Inspect 及之后作废。
    state.plan = None;
    state.invalidate_from(InstallStage::Inspect);
    assert!(state.is_stage_completed(InstallStage::Resolve));
    assert!(!state.is_stage_completed(InstallStage::Inspect));
    assert_eq!(state.stage, Some(InstallStage::Inspect));
}

#[test]
fn full_patch_of_a_state_invalidated_to_resolve_round_trips() {
    let mut state = InstallTransactionState::default();
    state.mark_stage_completed(InstallStage::Resolve);
    state.invalidate_from(InstallStage::Resolve);
    assert!(state.completed_stages.is_empty());
    let patch = state.to_full_patch();
    assert_eq!(patch["completed_stages"], json!([]));
    assert_eq!(patch["resolution"], Value::Null);
    let back: InstallTransactionState = serde_json::from_value(patch).unwrap();
    assert_eq!(back, state);
}

#[test]
fn preinstall_config_accepts_seed_and_rejects_legacy_or_unknown_fields() {
    let value = json!({
        "pre_install_apps": {
            "demo.example.web.did": {
                "schema_version": 1,
                "pikg_path": "data/cache/demo.example.web.did-1.0.0.pikg",
                "install_plan": {}
            }
        }
    });
    let settings: SystemInstallSettings = serde_json::from_value(value).unwrap();
    settings
        .pre_install_apps
        .get("demo.example.web.did")
        .unwrap()
        .validate()
        .unwrap();
    assert_eq!(
        settings.pre_install_apps["demo.example.web.did"].desktop_shortcut,
        None
    );

    let with_shortcut: SystemInstallSettings = serde_json::from_value(json!({
        "pre_install_apps": {
            "demo.example.web.did": {
                "schema_version": 1,
                "pikg_path": "data/cache/demo.example.web.did-1.0.0.pikg",
                "install_plan": {},
                "desktop_shortcut": {"name": "Demo"}
            }
        }
    }))
    .unwrap();
    assert_eq!(
        with_shortcut.pre_install_apps["demo.example.web.did"].desktop_shortcut,
        Some(PreInstallDesktopShortcut {
            name: "Demo".to_string()
        })
    );

    for invalid in [
        json!({
            "pre_install_apps": {
                "demo.example.web.did": {
                    "schema_version": 1,
                    "pikg_path": "data/cache/demo.pikg",
                    "install_plan": {},
                    "app_doc": {}
                }
            }
        }),
        json!({
            "pre_install_apps": {
                "demo.example.web.did": {
                    "app_doc": {},
                    "service_config": {}
                }
            }
        }),
    ] {
        assert!(serde_json::from_value::<SystemInstallSettings>(invalid).is_err());
    }
}

#[test]
fn preinstall_path_rejects_absolute_traversal_and_non_cache_paths() {
    for invalid in [
        "",
        "/data/cache/demo.pikg",
        "data/cache/../demo.pikg",
        "data\\cache\\demo.pikg",
        "etc/demo.pikg",
        "data/cache/demo.zip",
    ] {
        assert!(validate_preinstall_pikg_path(invalid).is_err(), "{invalid}");
    }
    assert!(validate_preinstall_pikg_path("data/cache/demo.pikg").is_ok());
}

#[test]
fn staging_handle_parse_rejects_paths() {
    assert!(StagingHandle::parse("/tmp/x.pikg").is_err());
    assert!(StagingHandle::parse("../x.pikg").is_err());
    assert!(StagingHandle::parse("").is_err());
    assert!(StagingHandle::parse("pikg:sha256:zz").is_err());

    let handle = StagingHandle::parse("pikg-stage-0123456789abcdef0123456789abcdef").unwrap();
    assert_eq!(
        handle.as_str(),
        "pikg-stage-0123456789abcdef0123456789abcdef"
    );
    assert!(StagingHandle::parse("pikg-stage-0123456789abcdef").is_err());
}

#[test]
fn trust_ready_rules() {
    let did = DID::new("bns", "demo.tester");
    let mut snapshot = DidResolutionSnapshot {
        app_did: did,
        doc_type: AppDocType,
        app_doc_object_id: Some(ObjId::new_by_raw("appdoc".to_string(), vec![1u8; 32])),
        local_authority_app_doc_object_id: None,
        resolver_id: None,
        document_status: DocumentStatus::Active,
        document_version: Some(1),
        authority_seq: None,
        effective_owner: None,
        expected_owner: Some(DID::new("bns", "tester")),
        evidence: Some(DidEvidenceLevel::Anchored),
        verification_status: Some(DidVerificationStatus::Passed),
        cache_status: Some(DidCacheStatus::ZoneHit),
        doc_hash: None,
        warnings: vec![],
        migration_target: None,
        resolved_at: None,
    };
    assert!(snapshot.is_trust_ready(InstallPolicy::Normal));

    // NeedProof 且验证未通过 => 不 ready。
    snapshot.evidence = Some(DidEvidenceLevel::NeedProof);
    snapshot.verification_status = Some(DidVerificationStatus::NotAttempted);
    assert!(!snapshot.is_trust_ready(InstallPolicy::Normal));
    snapshot.verification_status = Some(DidVerificationStatus::Passed);
    assert!(snapshot.is_trust_ready(InstallPolicy::Normal));

    // ObservedFallback 公开模式拒绝。
    snapshot.cache_status = Some(DidCacheStatus::ObservedFallback);
    assert!(!snapshot.is_trust_ready(InstallPolicy::Normal));
    assert!(!snapshot.is_trust_ready(InstallPolicy::StrictPublic));
    assert!(snapshot.is_trust_ready(InstallPolicy::LocalDeveloper));

    // Revoked 永不 ready。
    snapshot.cache_status = Some(DidCacheStatus::ZoneHit);
    snapshot.document_status = DocumentStatus::Revoked;
    assert!(!snapshot.is_trust_ready(InstallPolicy::LocalDeveloper));
}

#[test]
fn local_developer_authority_is_scoped_to_pikg_sources() {
    let mut snapshot = DidResolutionSnapshot {
        app_did: DID::new("bns", "demo.tester"),
        doc_type: AppDocType,
        app_doc_object_id: None,
        local_authority_app_doc_object_id: None,
        resolver_id: None,
        document_status: DocumentStatus::Missing,
        document_version: None,
        authority_seq: None,
        effective_owner: None,
        expected_owner: Some(DID::new("bns", "tester")),
        evidence: None,
        verification_status: None,
        cache_status: None,
        doc_hash: None,
        warnings: vec![],
        migration_target: None,
        resolved_at: None,
    };
    let pikg = InstallSourceIdentity::Pikg {
        app_doc_object_id: ObjId::new_by_raw("appdoc".to_string(), vec![1u8; 32]),
        pikg_digest: "sha256:test".to_string(),
    };
    let catalog = InstallSourceIdentity::Catalog {
        app_doc_object_id: ObjId::new_by_raw("appdoc".to_string(), vec![1u8; 32]),
    };

    snapshot.evidence = Some(DidEvidenceLevel::LocalDeveloperAuthority);
    snapshot.local_authority_app_doc_object_id = match &pikg {
        InstallSourceIdentity::Pikg {
            app_doc_object_id, ..
        } => Some(app_doc_object_id.clone()),
        InstallSourceIdentity::Catalog { .. } => None,
    };
    assert!(snapshot.is_trust_ready_for_source(InstallPolicy::LocalDeveloper, &pikg));
    // Q7: under NORMAL the package stands in only for an App DID that resolved Missing.
    assert!(snapshot.is_trust_ready_for_source(InstallPolicy::Normal, &pikg));
    assert!(!snapshot.is_trust_ready_for_source(InstallPolicy::StrictPublic, &pikg));
    assert!(!snapshot.is_trust_ready_for_source(InstallPolicy::Normal, &catalog));
    for status in [DocumentStatus::Unknown, DocumentStatus::Expired] {
        snapshot.document_status = status;
        assert!(!snapshot.is_trust_ready_for_source(InstallPolicy::Normal, &pikg), "{status:?}");
        assert!(snapshot.is_trust_ready_for_source(InstallPolicy::LocalDeveloper, &pikg), "{status:?}");
    }
    snapshot.document_status = DocumentStatus::Missing;
    assert!(!snapshot.is_trust_ready_for_source(InstallPolicy::LocalDeveloper, &catalog));
    let mismatched_pikg = InstallSourceIdentity::Pikg {
        app_doc_object_id: ObjId::new_by_raw("appdoc".to_string(), vec![2u8; 32]),
        pikg_digest: "sha256:other".to_string(),
    };
    assert!(
        !snapshot.is_trust_ready_for_source(InstallPolicy::LocalDeveloper, &mismatched_pikg)
    );

    snapshot.document_status = DocumentStatus::Revoked;
    assert!(!snapshot.is_trust_ready_for_source(InstallPolicy::LocalDeveloper, &pikg));
    snapshot.document_status = DocumentStatus::Migrated;
    assert!(!snapshot.is_trust_ready_for_source(InstallPolicy::LocalDeveloper, &pikg));
}

#[test]
fn a_staging_quota_written_wrong_is_an_error() {
    let quota = StagingQuota::parse(r#"{"principal_quota_bytes":1024,"zone_quota_bytes":2048}"#).unwrap();
    assert_eq!(quota.principal_quota_bytes, 1024);
    for raw in [
        r#"{"principal_quota_bytes":1024}"#,
        r#"{"principal_quota_bytes":0,"zone_quota_bytes":2048}"#,
        r#"{"principal_quota_bytes":1024,"zone_quota_bytes":2048,"zone_quota":4096}"#,
        "8GiB",
    ] {
        let error = StagingQuota::parse(raw).unwrap_err();
        assert!(error.contains(PIKG_STAGING_SETTINGS_KEY), "{error}");
    }
}
