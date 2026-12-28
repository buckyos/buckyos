use super::*;
use buckyos_api::AppId;
use ndn_lib::NamedObject;

#[tokio::test]
async fn staging_object_requires_original_caller_token() {
    let source = ObjId::new_by_raw("cyfile".into(), vec![1; 32]);
    assert!(ControlPanelServer::authorize_staging_source(None, &source).await.is_err());
    assert!(ControlPanelServer::authorize_staging_source(Some(" "), &source).await.is_err());
}

#[test]
fn uninstalled_specs_can_be_inspected_and_submitted_as_fresh_install() {
    let owner = name_lib::DID::new("bns", "alice");
    let app_doc = AppDoc::builder(AppType::Web, "notes", "0.1.2", "alice", &owner)
        .web_pkg(
            SubPkgDesc::new("all.web.notes.alice.bns.did#0.1.2")
                .package_meta_object_id(ObjId::new_by_raw("pkg".into(), vec![1; 32])),
        )
        .build()
        .unwrap();
    let app_instance_id =
        AppInstanceId::new(AppId::from_app_did(app_doc.app_did()).unwrap(), "alice").unwrap();
    let object_id = app_doc.gen_obj_id().0;
    let mut spec = AppServiceSpec {
        app_instance_id: app_instance_id.clone(),
        app_did: app_doc.app_did().clone(),
        deployment: buckyos_api::DeploymentIdentity {
            app_instance_id: app_instance_id.clone(),
            task_id: "install-1".into(),
            app_doc_object_id: object_id.clone(),
            spec_generation: 1,
            pikg_digest: Some("digest-1".into()),
        },
        app_doc,
        app_name: "notes".into(),
        app_host_name: "notes".into(),
        app_index: 11,
        owner_user_id: "alice".into(),
        permission: Vec::new(),
        selected_components: Vec::new(),
        packages: Vec::new(),
        enable: true,
        expected_instance_count: 1,
        state: ServiceState::New,
        spec_config: buckyos_api::ServiceSpecConfig::default(),
        model: None,
    };
    let key = buckyos_api::user_app_spec_key("alice", spec.app_id());
    for state in [
        ServiceState::New,
        ServiceState::Running,
        ServiceState::Stopped,
        ServiceState::Stopping,
        ServiceState::Restarting,
        ServiceState::Updating,
        ServiceState::Deleted,
    ] {
        spec.state = state;
        let installed = parse_installed_spec(
            &key,
            &serde_json::to_string(&spec).unwrap(),
            &app_instance_id,
            &spec.app_did,
            "alice",
        )
        .unwrap();
        let action = decide_app_submit_action(
            Some(buckyos_api::InstallPlanUse::FreshInstall),
            installed
                .as_ref()
                .map(|spec| &spec.deployment.app_doc_object_id),
            &object_id,
            Some(1),
            Some(1),
        );
        if spec.state == ServiceState::Deleted {
            assert!(installed.is_none());
            assert_eq!(action.unwrap(), AppSubmitAction::FreshInstall);
        } else {
            assert!(installed.is_some());
            assert_eq!(
                action.unwrap_err().code,
                buckyos_api::InstallErrorCode::PlanNotApplicable
            );
        }
    }
    assert!(parse_installed_spec(
        &key,
        &serde_json::to_string(&spec).unwrap(),
        &app_instance_id,
        &spec.app_did,
        "bob"
    )
    .is_err());
    assert!(
        parse_installed_spec(&key, "{}", &app_instance_id, &spec.app_did, "alice").is_err()
    );
}

fn device_principal() -> RpcAuthPrincipal {
    RpcAuthPrincipal {
        username: "ood1".to_string(),
        owner_user_id: "devtest".to_string(),
        authenticated_app_id: "control-panel".to_string(),
        user_type: crate::UserType::Root,
        owner_did: "did:bns:devtest".to_string(),
        is_user_session: false,
        is_control_panel_session: false,
        principal_kind: buckyos_api::TokenPrincipalKind::Device,
        agent_permission_mode: None,
        session: crate::PrincipalSession::default(),
    }
}

#[test]
fn device_install_defaults_to_device_owner() {
    let principal = device_principal();
    let request = RPCRequest::new("apps.submit", json!({}));
    assert_eq!(
        ControlPanelServer::resolve_target_user_id(&request, &principal),
        "devtest"
    );

    let explicit = RPCRequest::new("apps.submit", json!({ "owner_user_id": "alice" }));
    assert_eq!(
        ControlPanelServer::resolve_target_user_id(&explicit, &principal),
        "alice"
    );

    assert_eq!(
        ControlPanelServer::requested_app_owner(
            &request,
            &principal,
            "filebrowser.buckyos.bns.did@ood1"
        ),
        "ood1"
    );
}

#[test]
fn submitted_plan_use_selects_fresh_install_or_upgrade() {
    let installed = ObjId::new_by_raw("appdoc".to_string(), vec![1; 32]);
    let target = ObjId::new_by_raw("appdoc".to_string(), vec![2; 32]);

    assert_eq!(
        decide_app_submit_action(
            Some(buckyos_api::InstallPlanUse::FreshInstall),
            None,
            &target,
            None,
            Some(2),
        )
        .unwrap(),
        AppSubmitAction::FreshInstall
    );
    assert_eq!(
        decide_app_submit_action(
            Some(buckyos_api::InstallPlanUse::Upgrade),
            Some(&installed),
            &target,
            Some(1),
            Some(2),
        )
        .unwrap(),
        AppSubmitAction::Upgrade
    );
    assert_eq!(
        decide_app_submit_action(
            Some(buckyos_api::InstallPlanUse::FreshInstall),
            Some(&installed),
            &target,
            Some(1),
            Some(2),
        )
        .unwrap_err()
        .code,
        buckyos_api::InstallErrorCode::PlanNotApplicable
    );
    assert_eq!(
        decide_app_submit_action(
            Some(buckyos_api::InstallPlanUse::Upgrade),
            None,
            &target,
            None,
            Some(2),
        )
        .unwrap_err()
        .code,
        buckyos_api::InstallErrorCode::PlanNotApplicable
    );
}

#[test]
fn implicit_submit_preserves_satisfied_and_downgrade_guards() {
    let installed = ObjId::new_by_raw("appdoc".to_string(), vec![1; 32]);
    let target = ObjId::new_by_raw("appdoc".to_string(), vec![2; 32]);

    assert_eq!(
        decide_app_submit_action(None, None, &target, None, Some(2))
            .unwrap_err()
            .code,
        buckyos_api::InstallErrorCode::PlanRequired
    );
    assert_eq!(
        decide_app_submit_action(None, Some(&installed), &installed, Some(1), Some(1),)
            .unwrap(),
        AppSubmitAction::Satisfied
    );
    assert_eq!(
        decide_app_submit_action(None, Some(&installed), &target, Some(2), Some(1))
            .unwrap_err()
            .code,
        buckyos_api::InstallErrorCode::DowngradeNotAllowed
    );
}

#[test]
fn internal_intent_and_idempotency_bind_immutable_inputs() {
    let app_id = buckyos_api::AppId::parse("demo.buckyos.bns.did").unwrap();
    let seed = buckyos_api::PreInstallPlanSeed::default();
    let pre = InternalInstall::Preinstall;
    let first =
        ControlPanelServer::internal_intent_id(pre, "alice", &app_id, "digest-a", &seed)
            .unwrap();
    let replay =
        ControlPanelServer::internal_intent_id(pre, "alice", &app_id, "digest-a", &seed)
            .unwrap();
    let changed =
        ControlPanelServer::internal_intent_id(pre, "alice", &app_id, "digest-b", &seed)
            .unwrap();
    assert_eq!(first, replay);
    assert_ne!(first, changed);
    assert_eq!(first.len(), 34);
    assert!(first.starts_with("t-"));
    assert!(first[2..].bytes().all(|byte| byte.is_ascii_hexdigit()
        && (!byte.is_ascii_alphabetic() || byte.is_ascii_lowercase())));

    let first_key = ControlPanelServer::internal_idempotency_key(
        pre, "alice", &app_id, "digest-a", "plan-a",
    );
    let changed_key = ControlPanelServer::internal_idempotency_key(
        pre, "alice", &app_id, "digest-a", "plan-b",
    );
    assert_ne!(first_key, changed_key);

    let old_agent = ObjId::new_by_raw("agentdoc".to_string(), vec![1; 32]);
    let new_agent = ObjId::new_by_raw("agentdoc".to_string(), vec![2; 32]);
    let old_runtime = InternalInstall::AgentRuntime {
        agent_doc_object_id: &old_agent,
        supersedes: None,
    };
    let new_runtime = InternalInstall::AgentRuntime {
        agent_doc_object_id: &new_agent,
        supersedes: None,
    };
    let retried_runtime = InternalInstall::AgentRuntime {
        agent_doc_object_id: &old_agent,
        supersedes: Some("t-failed"),
    };
    assert_ne!(
        ControlPanelServer::internal_intent_id(
            old_runtime,
            "alice",
            &app_id,
            "digest-a",
            &seed
        )
        .unwrap(),
        ControlPanelServer::internal_intent_id(
            retried_runtime,
            "alice",
            &app_id,
            "digest-a",
            &seed
        )
        .unwrap()
    );
    assert_ne!(
        ControlPanelServer::internal_intent_id(
            old_runtime,
            "alice",
            &app_id,
            "digest-a",
            &seed
        )
        .unwrap(),
        ControlPanelServer::internal_intent_id(
            new_runtime,
            "alice",
            &app_id,
            "digest-a",
            &seed
        )
        .unwrap()
    );
    assert_ne!(
        ControlPanelServer::internal_idempotency_key(
            old_runtime,
            "alice",
            &app_id,
            "digest-a",
            "plan-a"
        ),
        ControlPanelServer::internal_idempotency_key(
            new_runtime,
            "alice",
            &app_id,
            "digest-a",
            "plan-a"
        )
    );
    assert_ne!(
        first_key,
        ControlPanelServer::internal_idempotency_key(
            old_runtime,
            "alice",
            &app_id,
            "digest-a",
            "plan-a"
        )
    );

    let retry = ControlPanelServer::internal_retry_idempotency_key("task-a", "plan-a");
    let retry_replay = ControlPanelServer::internal_retry_idempotency_key("task-a", "plan-a");
    let next_retry = ControlPanelServer::internal_retry_idempotency_key("task-b", "plan-a");
    assert_eq!(retry, retry_replay);
    assert_ne!(retry, next_retry);
}

#[test]
fn agent_pikg_submit_registers_template_unless_it_is_the_agent_runtime() {
    assert_eq!(
        app_submit_route(AppType::Agent, AppSubmitOrigin::Rpc),
        AppSubmitRoute::RegisterAgentTemplate
    );
    assert_eq!(
        app_submit_route(AppType::Agent, AppSubmitOrigin::AgentRuntime),
        AppSubmitRoute::Install
    );
    assert_eq!(
        app_submit_route(AppType::Agent, AppSubmitOrigin::Preinstall),
        AppSubmitRoute::Reject
    );
    assert_eq!(
        app_submit_route(AppType::Web, AppSubmitOrigin::Rpc),
        AppSubmitRoute::Install
    );
    assert_eq!(
        app_submit_route(AppType::AppService, AppSubmitOrigin::Preinstall),
        AppSubmitRoute::Install
    );
    assert_eq!(
        app_submit_route(AppType::Aiws, AppSubmitOrigin::Rpc),
        AppSubmitRoute::RegisterAiwsPackage
    );
    assert_eq!(
        app_submit_route(AppType::Aiws, AppSubmitOrigin::Preinstall),
        AppSubmitRoute::Reject
    );
    assert_eq!(
        app_submit_route(AppType::Aiws, AppSubmitOrigin::AgentRuntime),
        AppSubmitRoute::Reject
    );
    assert_eq!(
        app_submit_route(AppType::Web, AppSubmitOrigin::AgentRuntime),
        AppSubmitRoute::Reject
    );
    for origin in [AppSubmitOrigin::Rpc, AppSubmitOrigin::Preinstall, AppSubmitOrigin::AgentRuntime] {
        assert_eq!(app_submit_route(AppType::ExtTools, origin), AppSubmitRoute::RejectExtTools);
        assert_eq!(app_submit_route(AppType::AgentSkills, origin), AppSubmitRoute::RejectAgentSkills);
    }
    for origin in [AppSubmitOrigin::Rollback, AppSubmitOrigin::Reconfigure] {
        assert_eq!(app_submit_route(AppType::Web, origin), AppSubmitRoute::Install);
        assert_eq!(app_submit_route(AppType::AppService, origin), AppSubmitRoute::Install);
        assert_eq!(app_submit_route(AppType::Agent, origin), AppSubmitRoute::Reject);
        assert_eq!(app_submit_route(AppType::Aiws, origin), AppSubmitRoute::Reject);
    }
}
