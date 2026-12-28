use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

#[test]
fn restricted_sessions_reach_only_their_opened_methods() {
    let limited = SessionCeiling::for_user_type(UserType::Limited);
    let external = SessionCeiling::external();
    let deny = |method: &str, ceiling: &SessionCeiling, is_external: bool, cp: bool| {
        restricted_method_access(method, ceiling, is_external, cp)
            .err()
            .map(|denial| denial.reason)
    };
    for method in [
        "auth.current_identity",
        "auth.invite.set_password",
        PREPARE_APP_LAUNCH_METHOD,
        "ui.locale.get",
        "user.get",
        "user.profile.get",
        "user.profile.set",
        "user.preferences.get",
        "user.update",
        "user.change_password",
        "apps.list",
        "apps.availability.check",
        "desktop.api",
    ] {
        assert_eq!(deny(method, &limited, false, true), None, "{method}");
    }
    for method in [
        "user.list",
        "user.create",
        "user.update_contact",
        "user.exclusive_invite.create",
        "sso.settings.get",
        "agent.create",
        "apps.details",
        "system.overview",
        "auth.federation.describe",
        "future.method",
    ] {
        assert_eq!(
            deny(method, &limited, false, true),
            Some(DenyReason::SessionKindNotAllowed),
            "{method}"
        );
    }
    // A Limited session that lost `account_self` exceeds its ceiling.
    let narrowed = SessionCeiling::restricted([SessionScope::MsgGroup]);
    assert_eq!(
        deny("user.profile.get", &narrowed, false, true),
        Some(DenyReason::SessionCeilingExceeded)
    );
    // External: current identity, authenticated invitation acceptance and scoped Workspace handoff.
    assert_eq!(deny("auth.current_identity", &external, true, true), None);
    assert_eq!(deny("user.invite.accept", &external, true, true), None);
    assert!(!ControlPanelServer::is_public_rpc_method(
        "user.invite.accept"
    ));
    assert_eq!(deny(PREPARE_APP_LAUNCH_METHOD, &external, true, true), None);
    assert_eq!(
        deny(PREPARE_APP_LAUNCH_METHOD, &narrowed, true, true),
        Some(DenyReason::SessionCeilingExceeded)
    );
    assert_eq!(
        deny(PREPARE_APP_LAUNCH_METHOD, &external, true, false),
        Some(DenyReason::SessionKindNotAllowed)
    );
    for method in ["user.get", "desktop.api", "apps.list"] {
        assert_eq!(
            deny(method, &external, true, true),
            Some(DenyReason::SessionKindNotAllowed),
            "{method}"
        );
    }
    // A restricted session that targets anything but the Zone root is refused.
    assert_eq!(
        deny("auth.current_identity", &limited, false, false),
        Some(DenyReason::SessionKindNotAllowed)
    );
    // Unrestricted sessions keep the methods' own checks.
    let open = SessionCeiling::unrestricted();
    assert_eq!(deny("user.create", &open, false, false), None);
}

#[test]
fn restricted_callers_cannot_name_another_account() {
    let mut principal = RpcAuthPrincipal {
        username: "carol".to_string(),
        owner_user_id: "carol".to_string(),
        authenticated_app_id: "control-panel".to_string(),
        user_type: UserType::Limited,
        owner_did: String::new(),
        is_user_session: true,
        is_control_panel_session: true,
        principal_kind: buckyos_api::TokenPrincipalKind::User,
        agent_permission_mode: None,
        session: PrincipalSession {
            ceiling: SessionCeiling::for_user_type(UserType::Limited),
            ..Default::default()
        },
    };
    let other = RPCRequest::new("user.profile.get", json!({"user_id": "alice"}));
    let own = RPCRequest::new("user.profile.get", json!({"user_id": "carol"}));
    let implicit = RPCRequest::new("user.profile.get", json!({}));
    let error =
        ControlPanelServer::require_restricted_self_target(&principal, &other).unwrap_err();
    assert_eq!(
        AccessDenial::from_rpc_error(&error).map(|denial| denial.reason),
        Some(DenyReason::SessionKindNotAllowed)
    );
    assert!(ControlPanelServer::require_restricted_self_target(&principal, &own).is_ok());
    assert!(ControlPanelServer::require_restricted_self_target(&principal, &implicit).is_ok());
    principal.session = PrincipalSession::default();
    principal.user_type = UserType::Admin;
    assert!(ControlPanelServer::require_restricted_self_target(&principal, &other).is_ok());
}

#[test]
fn refresh_keeps_its_body_shape_and_reports_a_missing_identity() {
    let identity = CurrentIdentity::Anonymous;
    let (status, body) = ControlPanelServer::sso_refresh_body("session", Ok(identity.clone()));
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(
        body,
        json!({"session_token": "session", "identity": identity})
    );
    let (status, body) = ControlPanelServer::sso_refresh_body(
        "session",
        Err(AccessDenial::new(DenyReason::AccountState).into_rpc_error()),
    );
    assert_eq!(status, http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], "access_denied");
    assert_eq!(body["data"]["reason"], "account_state");
    assert!(body.get("session_token").is_none());
}

#[test]
fn held_session_subjects_are_read_without_verification() {
    let jwt = |sub: &str| {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"EdDSA","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD.encode(json!({ "sub": sub, "exp": 1 }).to_string());
        format!("{header}.{payload}.signature")
    };
    let req = request(
        Some(&format!(
            "buckyos_session_token={}; buckyos_refresh_token={}; other=x",
            jwt("alice"),
            jwt("mallory")
        )),
        true,
    );
    assert_eq!(
        ControlPanelServer::sso_cookie_subjects(&req),
        vec!["alice".to_string(), "mallory".to_string()]
    );
    let req = request(Some("buckyos_session_token=garbage"), true);
    assert!(ControlPanelServer::sso_cookie_subjects(&req).is_empty());
    assert!(ControlPanelServer::sso_cookie_subjects(&request(None, true)).is_empty());
}

#[test]
fn zone_root_origin_only_trusts_the_zone_host() {
    let req = |origin: Option<&str>| {
        let mut params = json!({});
        if let Some(origin) = origin {
            params[crate::REQ_ORIGIN_PARAM] = json!(origin);
        }
        RPCRequest::new("auth.did.begin", params)
    };
    assert_eq!(
        ControlPanelServer::zone_root_origin(
            &req(Some("http://test.buckyos.io:3180")),
            "test.buckyos.io"
        ),
        "http://test.buckyos.io:3180"
    );
    for origin in [
        None,
        Some("https://evil.example"),
        Some("https://files.test.buckyos.io"),
    ] {
        assert_eq!(
            ControlPanelServer::zone_root_origin(&req(origin), "test.buckyos.io"),
            "https://test.buckyos.io"
        );
    }
}

use buckyos_api::{BuckyOSRuntimeType, ZoneConfig};
use buckyos_kit::BuckyOSMachineConfig;
use name_lib::{ZoneDocument, DID};

fn sso_runtime(hostname: &str) -> BuckyOSRuntime {
    let mut runtime = BuckyOSRuntime::new(
        CONTROL_PANEL_SERVICE_UNIQUE_ID,
        None,
        BuckyOSRuntimeType::KernelService,
    );
    let machine_config = BuckyOSMachineConfig::default();
    runtime.web3_bridges = machine_config.web3_bridge;
    runtime.force_https = machine_config.force_https;
    runtime.zone_id = DID::new("bns", "wugren021");
    let public_key = serde_json::from_value(json!({
        "kty": "OKP",
        "crv": "Ed25519",
        "x": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    }))
    .unwrap();
    let mut document = ZoneDocument::new(
        runtime.zone_id.clone(),
        DID::new("bns", "wugren021"),
        public_key,
    );
    document.hostname = hostname.to_string();
    runtime.zone_config = Some(ZoneConfig::from_zone_document(&document, None).unwrap());
    runtime
}

fn resolve_sso_test_target(
    runtime: &BuckyOSRuntime,
    redirect_url: &str,
) -> Result<ResolvedSsoAuthTarget, RPCErrors> {
    let zone_host = ControlPanelServer::sso_zone_host(runtime)?;
    let (url, app_key, is_root) = ControlPanelServer::parse_sso_redirect_url(
        redirect_url,
        &zone_host,
        !runtime.force_https,
        runtime.node_gateway_port,
    )?;
    ControlPanelServer::resolve_sso_auth_target_from_gateway_info(
        &url,
        &app_key,
        is_root,
        &gateway_info(),
    )
}

fn request(cookie: Option<&str>, secure: bool) -> http::Request<BoxBody<Bytes, ServerError>> {
    let mut builder = http::Request::builder()
        .uri("/sso_refresh")
        .header(HOST, "files.example.test");
    if let Some(cookie) = cookie {
        builder = builder.header(http::header::COOKIE, cookie);
    }
    if secure {
        builder = builder.header("X-Forwarded-Proto", "https");
    }
    builder
        .body(ControlPanelServer::boxed_http_body(Vec::new()))
        .unwrap()
}

fn token_with_exp(exp: u64) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"EdDSA","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(json!({ "exp": exp }).to_string());
    format!("{}.{}.signature", header, payload)
}

#[test]
fn login_requester_uses_route_identity_on_custom_domains() {
    let runtime = sso_runtime("streetycat-ood.cc.cd");
    let root = resolve_sso_test_target(&runtime, "https://streetycat-ood.cc.cd/").unwrap();
    assert_eq!(root.auth_target, AuthTarget::system("control-panel".parse().unwrap()));
    let app = resolve_sso_test_target(&runtime, "https://files.streetycat-ood.cc.cd/").unwrap();
    assert_eq!(app.auth_target, AuthTarget::app("filebrowser@alice".parse().unwrap()));
    assert!(resolve_sso_test_target(&runtime, "https://unknown.streetycat-ood.cc.cd/").is_err());
    assert!(ControlPanelServer::is_public_rpc_method("auth.describe_target"));
}

#[test]
fn developer_mode_is_read_without_a_session_and_changed_only_with_one() {
    assert!(ControlPanelServer::is_public_rpc_method("system.dev_mode.get"));
    for method in ["system.dev_mode.set", "system.buckyos_info.get", "system.overview"] {
        assert!(!ControlPanelServer::is_public_rpc_method(method), "{method}");
    }
}

fn gateway_info() -> Value {
    json!({
        "app_info": {
            "_": {"service_id": "control-panel"},
            "sys": {"service_id": "control-panel"},
            "files": {
                "app_id": "filebrowser",
                "app_instance_id": "filebrowser@alice",
                "app_owner_user_id": "alice"
            },
            "aiws": {"service_id": "aiworkspace", "selector": {"ood1": {"port": 4120, "weight": 1}}}
        }
    })
}

#[test]
fn workspace_hosts_fold_onto_the_aiws_service_route() {
    let (url, key, root) = ControlPanelServer::parse_sso_redirect_url(
        "https://aiws-pxmyr26jfiyascwlkxwfy5nfn2.example.test/orders/overview?id=sf1",
        "example.test",
        false,
        3180,
    )
    .unwrap();
    assert_eq!(key, "aiws");
    assert!(!root);
    let resolved = ControlPanelServer::resolve_sso_auth_target_from_gateway_info(&url, &key, root, &gateway_info()).unwrap();
    assert_eq!(resolved.auth_target, AuthTarget::system("aiworkspace".parse().unwrap()));
    assert_eq!(resolved.canonical_origin, "https://aiws-pxmyr26jfiyascwlkxwfy5nfn2.example.test");
    // `aiws` itself and look-alikes are ordinary app keys (hosts are case-insensitive: `aiws-AB` is `aiws-ab`)
    for host in ["aiws.example.test", "aiws-.example.test", "aiws-a_b.example.test", "xaiws-1.example.test"] {
        let parsed = ControlPanelServer::parse_sso_redirect_url(&format!("https://{host}/"), "example.test", false, 3180);
        assert!(parsed.as_ref().map(|(_, key, _)| key != "aiws" || host == "aiws.example.test").unwrap_or(true), "{host}: {parsed:?}");
    }
    assert_eq!(ControlPanelServer::parse_sso_redirect_url("https://aiws-AB1.example.test/", "example.test", false, 3180).unwrap().1, "aiws");
}

#[test]
fn app_launch_targets_are_the_requested_app_or_a_delegable_service() {
    let aiws = resolved(AuthTarget::system("aiworkspace".parse().unwrap()), "https://aiws-x1.example.test", "https://aiws-x1.example.test/w/s?id=1");
    let files = resolved(AuthTarget::app("filebrowser@alice".parse().unwrap()), "https://files.example.test", "https://files.example.test/");
    let params = |app: Option<&str>, service: Option<&str>| PrepareAppLaunchParams {
        app_instance_id: app.map(str::to_string),
        service_id: service.map(str::to_string),
        redirect_url: String::new(),
    };
    assert!(ControlPanelServer::resolve_app_launch_target(&params(None, Some("aiworkspace")), Ok(aiws.clone())).unwrap().is_some());
    assert!(ControlPanelServer::resolve_app_launch_target(&params(Some("filebrowser@alice"), None), Ok(files.clone())).unwrap().is_some());
    // the wrong kind, a non-delegable service, nothing asked, or a route that does not resolve
    assert!(ControlPanelServer::resolve_app_launch_target(&params(Some("filebrowser@alice"), None), Ok(aiws.clone())).unwrap().is_none());
    assert!(ControlPanelServer::resolve_app_launch_target(&params(None, Some("aiworkspace")), Ok(files.clone())).unwrap().is_none());
    // the Desktop on `sys.<zone>`, from a session signed in on the Zone root
    assert!(ControlPanelServer::resolve_app_launch_target(&params(None, Some("control-panel")), Ok(resolved(AuthTarget::system("control-panel".parse().unwrap()), "https://sys.example.test", "https://sys.example.test/app/ai-center"))).unwrap().is_some());
    assert!(ControlPanelServer::resolve_app_launch_target(&params(None, Some("system-config")), Ok(resolved(AuthTarget::system("system-config".parse().unwrap()), "https://example.test", "https://example.test/"))).unwrap().is_none());
    assert!(ControlPanelServer::resolve_app_launch_target(&params(None, None), Ok(aiws.clone())).unwrap().is_none());
    assert!(ControlPanelServer::resolve_app_launch_target(&params(None, Some("aiworkspace")), Err(RPCErrors::ParseRequestError("x".into()))).unwrap().is_none());
}

fn resolved(target: AuthTarget, origin: &str, redirect_url: &str) -> ResolvedSsoAuthTarget {
    ResolvedSsoAuthTarget {
        auth_target: target,
        canonical_origin: origin.to_string(),
        canonical_redirect_url: redirect_url.to_string(),
    }
}

fn pending(target: AuthTarget, origin: &str, redirect_url: &str) -> PendingSsoLogin {
    PendingSsoLogin {
        session_token: "session".to_string(),
        refresh_token: "refresh".to_string(),
        auth_target: target,
        canonical_origin: origin.to_string(),
        canonical_redirect_url: redirect_url.to_string(),
        created_at: 1,
    }
}

fn user_token(target: &AuthTarget) -> RPCSessionToken {
    let mut token = RPCSessionToken {
        token_type: ::kRPC::RPCSessionTokenType::JWT,
        token: None,
        aud: None,
        exp: Some(u64::MAX),
        iss: Some(buckyos_api::VERIFY_HUB_TOKEN_ISSUER.to_string()),
        jti: Some("1".to_string()),
        sub: Some("alice".to_string()),
        appid: None,
        sudo: false,
        extra: std::collections::HashMap::new(),
    };
    buckyos_api::bind_token_principal_kind(&mut token, TokenPrincipalKind::User);
    buckyos_api::bind_token_target(&mut token, target, TokenUse::Session).unwrap();
    token
}

fn delegated_pair(user: &str, target: &AuthTarget) -> TokenPair {
    let token = |token_use| {
        let mut token = RPCSessionToken {
            token_type: ::kRPC::RPCSessionTokenType::Normal,
            token: None,
            aud: None,
            exp: Some(buckyos_get_unix_timestamp() + 600),
            iss: Some(buckyos_api::VERIFY_HUB_TOKEN_ISSUER.to_string()),
            jti: Some("1".to_string()),
            sub: Some(user.to_string()),
            appid: None,
            sudo: false,
            extra: std::collections::HashMap::new(),
        };
        buckyos_api::bind_token_principal_kind(&mut token, TokenPrincipalKind::User);
        buckyos_api::bind_token_target(&mut token, target, token_use).unwrap();
        token
    };
    TokenPair {
        session_token: serde_json::to_string(&token(TokenUse::Session)).unwrap(),
        refresh_token: serde_json::to_string(&token(TokenUse::Refresh)).unwrap(),
    }
}

#[test]
fn app_launch_requires_the_exact_instance_route_of_this_zone() {
    let runtime = sso_runtime("wugren021.web3.buckyos.ai");
    let launch = |instance: &str, url: &str| {
        ControlPanelServer::resolve_app_launch_target(
            &PrepareAppLaunchParams {
                app_instance_id: Some(instance.to_string()),
                service_id: None,
                redirect_url: url.to_string(),
            },
            resolve_sso_test_target(&runtime, url),
        )
    };
    let resolved = launch(
        "filebrowser@alice",
        "https://files.wugren021.web3.buckyos.ai/doc/1?x=1#bfp=frame",
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        resolved.auth_target,
        AuthTarget::app("filebrowser@alice".parse().unwrap())
    );
    for (instance, url) in [
        (
            "filebrowser@bob",
            "https://files.wugren021.web3.buckyos.ai/",
        ),
        ("filebrowser@alice", "https://wugren021.web3.buckyos.ai/"),
        (
            "filebrowser@alice",
            "https://sys.wugren021.web3.buckyos.ai/",
        ),
        (
            "filebrowser@alice",
            "https://unknown.wugren021.web3.buckyos.ai/",
        ),
        ("filebrowser@alice", "https://files.outside.example/"),
        (
            "filebrowser@alice",
            "http://files.wugren021.web3.buckyos.ai/",
        ),
        (
            "filebrowser@alice",
            "https://user:pw@files.wugren021.web3.buckyos.ai/",
        ),
        (
            "filebrowser@alice",
            "https://files.wugren021.web3.buckyos.ai:8443/",
        ),
        (
            "Filebrowser@alice",
            "https://files.wugren021.web3.buckyos.ai/",
        ),
    ] {
        assert!(
            launch(instance, url).unwrap().is_none(),
            "{instance} {url} must be an invalid target"
        );
    }
    assert!(matches!(
        ControlPanelServer::resolve_app_launch_target(
            &PrepareAppLaunchParams {
                app_instance_id: Some("filebrowser@alice".to_string()),
                service_id: None,
                redirect_url: String::new(),
            },
            Err(RPCErrors::ReasonError(
                "gateway info unreadable".to_string()
            )),
        ),
        Err(RPCErrors::ReasonError(_))
    ));
}

#[test]
fn callback_url_carries_the_full_canonical_redirect() {
    let runtime = sso_runtime("wugren021.web3.buckyos.ai");
    let resolved = resolve_sso_test_target(
        &runtime,
        "https://files.wugren021.web3.buckyos.ai/doc/a b?q=1&r=%2F#bfp=frame-nonce",
    )
    .unwrap();
    let callback_url = ControlPanelServer::sso_callback_url(&resolved, 4242).unwrap();
    let parsed = url::Url::parse(&callback_url).unwrap();
    assert_eq!(
        parsed.origin().ascii_serialization(),
        resolved.canonical_origin
    );
    assert_eq!(parsed.path(), "/sso_callback");
    assert!(parsed.fragment().is_none());

    let req = http::Request::builder()
        .uri(format!("{}?{}", parsed.path(), parsed.query().unwrap()))
        .header(HOST, "files.wugren021.web3.buckyos.ai")
        .body(ControlPanelServer::boxed_http_body(Vec::new()))
        .unwrap();
    assert_eq!(
        ControlPanelServer::http_query_param(&req, "nonce").as_deref(),
        Some("4242")
    );
    let redirect_url = ControlPanelServer::http_query_param(&req, "redirect_url").unwrap();
    assert_eq!(redirect_url, resolved.canonical_redirect_url);
    assert!(redirect_url.ends_with("#bfp=frame-nonce"));
    let callback = resolve_sso_test_target(&runtime, &redirect_url).unwrap();
    let expected = pending(
        resolved.auth_target.clone(),
        &resolved.canonical_origin,
        &resolved.canonical_redirect_url,
    );
    ControlPanelServer::validate_sso_callback_binding(&callback, &callback, &expected).unwrap();
}

#[test]
fn app_launch_result_status_is_the_wire_discriminant() {
    for (result, expected) in [
        (
            AppLaunchResult::Ready {
                callback_url: "https://files.example.test/sso_callback?nonce=1".to_string(),
            },
            json!({"status": "ready", "callback_url": "https://files.example.test/sso_callback?nonce=1"}),
        ),
        (AppLaunchResult::Starting, json!({"status": "starting"})),
        (
            AppLaunchResult::NotRunning {
                state: AppDeploymentState::StartFailed,
            },
            json!({"status": "not_running", "state": "start_failed"}),
        ),
        (
            AppLaunchResult::SourceSessionInactive,
            json!({"status": "source_session_inactive"}),
        ),
        (
            AppLaunchResult::AccessDenied,
            json!({"status": "access_denied"}),
        ),
        (
            AppLaunchResult::InvalidTarget,
            json!({"status": "invalid_target"}),
        ),
    ] {
        assert_eq!(json!(result), expected);
    }
    let response = ControlPanelServer::app_launch_source_inactive_response(9);
    assert_eq!(response.seq, 9);
    assert!(matches!(
        response.result,
        RPCResult::Success(value) if value == json!({"status": "source_session_inactive"})
    ));
}

#[test]
fn app_web_route_is_where_the_gateway_of_this_node_sends_the_host() {
    let info = json!({
        "node_info": {"this_node_id": "ood1"},
        "app_info": {
            "files": {"app_id": "filebrowser", "app_instance_id": "filebrowser@alice", "app_owner_user_id": "alice", "node_id": "ood1", "port": 10081},
            "notes": {"app_id": "notes", "app_instance_id": "notes@alice", "app_owner_user_id": "alice", "node_id": "node2", "port": 10082},
            "editor": {"app_id": "editor", "app_instance_id": "editor@alice", "app_owner_user_id": "alice", "dir_pkg_id": "all.web.editor"},
            "odd": {"app_id": "odd", "app_instance_id": "odd@alice", "app_owner_user_id": "alice", "node_id": "ood1", "port": 70000}
        }
    });
    let route = |key: &str| AppWebRoute::from_gateway_info(&info, key);
    assert_eq!(route("files"), AppWebRoute::Local(10081));
    assert_eq!(route("notes"), AppWebRoute::Remote);
    assert_eq!(route("editor"), AppWebRoute::Gateway);
    assert_eq!(route("odd"), AppWebRoute::Remote);
    assert_eq!(route("gomoku"), AppWebRoute::Missing);
    assert_eq!(
        AppWebRoute::from_gateway_info(&json!({"app_info": info["app_info"].clone()}), "files"),
        AppWebRoute::Remote
    );
}

#[test]
fn a_launch_waits_while_the_app_starts_and_stops_waiting_when_it_cannot() {
    use AppDeploymentState::*;
    for route in [
        AppWebRoute::Gateway,
        AppWebRoute::Local(10081),
        AppWebRoute::Remote,
        AppWebRoute::Missing,
    ] {
        for state in [DeployFailed, StartFailed, Stopped] {
            assert_eq!(
                route.waiting(state),
                Some(AppLaunchResult::NotRunning { state }),
                "{route:?} {state:?}"
            );
        }
        for state in [ConfigPublished, Deployed, Unknown] {
            assert_eq!(
                route.waiting(state),
                Some(AppLaunchResult::Starting),
                "{route:?} {state:?}"
            );
        }
    }
    // a running container whose service on this node does not answer yet is still starting
    assert_eq!(
        AppWebRoute::Local(10081).waiting(Running),
        Some(AppLaunchResult::Starting)
    );
    assert_eq!(
        AppWebRoute::Missing.waiting(Running),
        Some(AppLaunchResult::Starting)
    );
    assert_eq!(AppWebRoute::Remote.waiting(Running), None);
    assert_eq!(AppWebRoute::Gateway.waiting(Running), None);
}

#[test]
fn a_static_app_is_ready_once_the_gateways_left_the_previous_deployment() {
    use crate::app_servcie_mgr::static_web_serving;
    use AppDeploymentState::*;
    let now = 1_000;
    let deployment = |generation: u64| buckyos_api::DeploymentIdentity {
        app_instance_id: "editor.alice.bns.did@alice".parse().unwrap(),
        task_id: format!("task-{generation}"),
        app_doc_object_id: ndn_lib::ObjId::new_by_raw("appdoc".into(), vec![generation as u8; 32]),
        spec_generation: generation,
        pikg_digest: None,
    };
    let evidence = |node_id: &str, generation: u64, expires_at: u64| {
        buckyos_api::StaticWebDeploymentEvidence {
            deployment: deployment(generation),
            node_id: node_id.to_string(),
            content_id: "pkg".to_string(),
            gateway_config_generation: "g".to_string(),
            materialized_at: 900,
            gateway_ready_at: 900,
            observed_at: 900,
            expires_at,
            deployment_error: None,
        }
    };
    let state = |items: &[buckyos_api::StaticWebDeploymentEvidence]| {
        static_web_serving(&deployment(2), "ood1", items, now)
    };
    let (fresh, expired) = (now + 60, now);
    assert_eq!(state(&[]), ConfigPublished);
    assert_eq!(state(&[evidence("ood1", 1, fresh)]), ConfigPublished);
    assert_eq!(state(&[evidence("ood1", 1, expired)]), ConfigPublished);
    assert_eq!(state(&[evidence("ood1", 2, fresh)]), Running);
    assert_eq!(state(&[evidence("ood1", 2, expired)]), Running);
    assert_eq!(state(&[evidence("node2", 2, fresh)]), ConfigPublished);
    assert_eq!(
        state(&[evidence("ood1", 2, fresh), evidence("node2", 1, fresh)]),
        ConfigPublished
    );
    assert_eq!(
        state(&[evidence("ood1", 2, fresh), evidence("node", 1, expired)]),
        Running
    );
    let mut failed = evidence("ood1", 2, fresh);
    failed.deployment_error = Some(buckyos_api::DeploymentError {
        code: "static_web_materialization_failed".to_string(),
        message: "no package".to_string(),
        detail: None,
    });
    assert_eq!(state(&[failed]), DeployFailed);
}

#[tokio::test]
async fn only_an_http_answer_makes_the_app_port_ready() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = |answer: Option<&'static [u8]>| async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    match answer {
                        Some(answer) => {
                            let mut request = [0u8; 1024];
                            let _ = stream.read(&mut request).await;
                            if answer.is_empty() {
                                tokio::time::sleep(APP_WEB_PROBE_TIMEOUT * 2).await;
                            }
                            let _ = stream.write_all(answer).await;
                        }
                        None => drop(stream),
                    }
                });
            }
        });
        port
    };
    let answering = listener(Some(
        b"HTTP/1.1 302 Found\r\nLocation: /login\r\nContent-Length: 0\r\n\r\n",
    ))
    .await;
    assert!(ControlPanelServer::app_web_port_answers(answering).await);
    // a service still working on the request: the Gateway would wait for it as well
    let busy = listener(Some(b"")).await;
    assert!(ControlPanelServer::app_web_port_answers(busy).await);
    // what a port forwarder does while the service behind it does not listen yet
    let forwarder = listener(None).await;
    assert!(!ControlPanelServer::app_web_port_answers(forwarder).await);
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert!(!ControlPanelServer::app_web_port_answers(closed).await);
}

#[test]
fn app_launch_params_do_not_accept_caller_supplied_identity() {
    assert!(serde_json::from_value::<PrepareAppLaunchParams>(json!({
        "app_instance_id": "filebrowser@alice",
        "redirect_url": "https://files.example.test/"
    }))
    .is_ok());
    for (key, value) in [
        ("username", json!("bob")),
        ("source_appid", json!("filebrowser")),
        (
            "target",
            json!({"kind": "system", "service_id": "control-panel"}),
        ),
    ] {
        let mut params = json!({
            "app_instance_id": "filebrowser@alice",
            "redirect_url": "https://files.example.test/"
        });
        params[key] = value;
        assert!(serde_json::from_value::<PrepareAppLaunchParams>(params).is_err());
    }
}

#[test]
fn delegated_pair_must_be_the_launching_users_session_of_the_target() {
    let target = AuthTarget::app("filebrowser@bob".parse().unwrap());
    let valid = delegated_pair("alice", &target);
    ControlPanelServer::validate_delegated_token_pair(&valid, "alice", &target).unwrap();

    assert!(ControlPanelServer::validate_delegated_token_pair(&valid, "bob", &target).is_err());
    assert!(ControlPanelServer::validate_delegated_token_pair(
        &valid,
        "alice",
        &AuthTarget::app("filebrowser@alice".parse().unwrap()),
    )
    .is_err());
    let swapped = TokenPair {
        session_token: valid.refresh_token.clone(),
        refresh_token: valid.session_token.clone(),
    };
    assert!(
        ControlPanelServer::validate_delegated_token_pair(&swapped, "alice", &target).is_err()
    );

    let mutate = |field: &str, f: &dyn Fn(&mut RPCSessionToken)| {
        let mut session = RPCSessionToken::from_string(&valid.session_token).unwrap();
        f(&mut session);
        let pair = TokenPair {
            session_token: serde_json::to_string(&session).unwrap(),
            refresh_token: valid.refresh_token.clone(),
        };
        assert!(
            ControlPanelServer::validate_delegated_token_pair(&pair, "alice", &target).is_err(),
            "{field}"
        );
    };
    mutate("sudo", &|token| token.sudo = true);
    mutate("expired", &|token| token.exp = Some(1));
    mutate("app principal", &|token| {
        buckyos_api::bind_token_principal_kind(token, TokenPrincipalKind::App)
    });
}

#[test]
fn zone_root_resolves_to_control_panel_system_target() {
    let (url, app_key, is_root) = ControlPanelServer::parse_sso_redirect_url(
        "https://example.test/desktop?tab=apps#installed",
        "example.test",
        false,
        3180,
    )
    .unwrap();
    let resolved = ControlPanelServer::resolve_sso_auth_target_from_gateway_info(
        &url,
        &app_key,
        is_root,
        &gateway_info(),
    )
    .unwrap();
    assert_eq!(
        resolved.auth_target,
        AuthTarget::system("control-panel".parse().unwrap())
    );
    assert_eq!(resolved.canonical_origin, "https://example.test");
}

#[test]
fn published_hostname_drives_login_callback_and_refresh_routes() {
    for hostname in ["wugren021.web3.buckyos.ai", "zone.custom.example"] {
        let mut runtime = sso_runtime(hostname);
        for bridge in ["bns.buckyos.ai", "web3.buckyos.ai"] {
            runtime
                .web3_bridges
                .insert("bns".to_string(), bridge.to_string());
            assert_eq!(
                ControlPanelServer::sso_zone_host(&runtime).unwrap(),
                hostname
            );
            for (host, target) in [
                (
                    hostname.to_string(),
                    AuthTarget::system("control-panel".parse().unwrap()),
                ),
                (
                    format!("files.{hostname}"),
                    AuthTarget::app("filebrowser@alice".parse().unwrap()),
                ),
                (
                    format!("files-{hostname}"),
                    AuthTarget::app("filebrowser@alice".parse().unwrap()),
                ),
            ] {
                let redirect_url = format!("https://{host}/folder?tab=recent#files");
                let login = resolve_sso_test_target(&runtime, &redirect_url).unwrap();
                assert_eq!(login.auth_target, target);
                let expected = pending(target.clone(), &login.canonical_origin, &redirect_url);
                let callback = resolve_sso_test_target(&runtime, &redirect_url).unwrap();
                let mut req = request(None, true);
                req.headers_mut().insert(HOST, host.parse().unwrap());
                let origin = ControlPanelServer::request_origin(
                    &req,
                    !runtime.force_https,
                    runtime.node_gateway_port,
                )
                .unwrap();
                let route = resolve_sso_test_target(&runtime, &format!("{origin}/")).unwrap();
                ControlPanelServer::validate_sso_callback_binding(&callback, &route, &expected)
                    .unwrap();
                ControlPanelServer::validate_sso_refresh_route(&route, &target).unwrap();
                assert!(ControlPanelServer::validate_sso_refresh_route(
                    &route,
                    &AuthTarget::app("filebrowser@bob".parse().unwrap()),
                )
                .is_err());
            }
        }
    }
}

#[test]
fn published_hostname_does_not_authorize_other_hosts_or_unknown_apps() {
    let runtime = sso_runtime("wugren021.web3.buckyos.ai");
    for redirect_url in [
        "https://outside.example/",
        "https://wugren021.bns.buckyos.ai/",
        "https://wugren021.web3.buckyos.ai.evil.example/",
        "https://evilwugren021.web3.buckyos.ai/",
        "https://unknown.wugren021.web3.buckyos.ai/",
        "https://unknown-wugren021.web3.buckyos.ai/",
    ] {
        assert!(
            resolve_sso_test_target(&runtime, redirect_url).is_err(),
            "{redirect_url}"
        );
    }
    let custom = sso_runtime("zone.custom.example");
    assert!(resolve_sso_test_target(&custom, "https://wugren021.web3.buckyos.ai/").is_err());
}

#[test]
fn sso_requires_a_readable_zone_document_with_a_published_hostname() {
    let mut runtime = sso_runtime("wugren021.web3.buckyos.ai");
    runtime.zone_config = None;
    assert!(matches!(
        ControlPanelServer::sso_zone_host(&runtime),
        Err(RPCErrors::ReasonError(_))
    ));
    runtime.zone_config = Some(ZoneConfig::new("invalid document".to_string()));
    assert!(matches!(
        ControlPanelServer::sso_zone_host(&runtime),
        Err(RPCErrors::ReasonError(_))
    ));
    for hostname in ["", "   ", "."] {
        assert!(matches!(
            ControlPanelServer::sso_zone_host(&sso_runtime(hostname)),
            Err(RPCErrors::ReasonError(_))
        ));
    }
    assert_eq!(
        ControlPanelServer::sso_zone_host(&sso_runtime(" WUGREN021.web3.buckyos.ai. "))
            .unwrap(),
        "wugren021.web3.buckyos.ai"
    );
}

#[test]
fn app_route_resolves_to_exact_instance() {
    let (url, app_key, is_root) = ControlPanelServer::parse_sso_redirect_url(
        "https://files.example.test/path",
        "example.test",
        false,
        3180,
    )
    .unwrap();
    let resolved = ControlPanelServer::resolve_sso_auth_target_from_gateway_info(
        &url,
        &app_key,
        is_root,
        &gateway_info(),
    )
    .unwrap();
    assert_eq!(
        resolved.auth_target,
        AuthTarget::app("filebrowser@alice".parse().unwrap())
    );
}

#[test]
fn redirect_url_validation_fails_closed() {
    for redirect_url in [
        "http://example.test/",
        "https://user:password@example.test/",
        "https://example.test:8443/",
        "https://outside.test/",
    ] {
        assert!(ControlPanelServer::parse_sso_redirect_url(
            redirect_url,
            "example.test",
            false,
            3180,
        )
        .is_err());
    }
    assert!(ControlPanelServer::parse_sso_redirect_url(
        "http://files.example.test:3180/",
        "example.test",
        true,
        3180,
    )
    .is_ok());
}

#[test]
fn gateway_route_identity_invariants_are_strict() {
    let url = url::Url::parse("https://files.example.test/").unwrap();
    for entry in [
        json!({"service_id": "control-panel", "app_id": "filebrowser", "app_instance_id": "filebrowser@alice", "app_owner_user_id": "alice"}),
        json!({"app_id": "filebrowser", "app_instance_id": "filebrowser@alice"}),
        json!({"app_id": "filebrowser", "app_instance_id": "filebrowser@bob", "app_owner_user_id": "alice"}),
        json!({}),
    ] {
        let info = json!({"app_info": {"files": entry}});
        assert!(
            ControlPanelServer::resolve_sso_auth_target_from_gateway_info(
                &url, "files", false, &info,
            )
            .is_err()
        );
    }
    // `sys.<zone>` is the Desktop's other origin; `www.<zone>` also routes to control-panel but gets no token.
    let sys_url = url::Url::parse("https://sys.example.test/app/ai-center").unwrap();
    let sys = ControlPanelServer::resolve_sso_auth_target_from_gateway_info(
        &sys_url,
        "sys",
        false,
        &gateway_info(),
    )
    .unwrap();
    assert_eq!(sys.auth_target, AuthTarget::system("control-panel".parse().unwrap()));
    assert_eq!(sys.canonical_origin, "https://sys.example.test");
    let mut info = gateway_info();
    info["app_info"]["www"] = json!({"service_id": "control-panel"});
    let www_url = url::Url::parse("https://www.example.test/").unwrap();
    assert!(
        ControlPanelServer::resolve_sso_auth_target_from_gateway_info(&www_url, "www", false, &info)
            .is_err()
    );
}

#[test]
fn callback_binding_requires_exact_target_origin_and_redirect() {
    let app_a = AuthTarget::app("filebrowser@alice".parse().unwrap());
    let app_b = AuthTarget::app("filebrowser@bob".parse().unwrap());
    let expected = pending(
        app_a.clone(),
        "https://files.example.test",
        "https://files.example.test/folder?tab=recent",
    );
    let callback = resolved(
        app_a.clone(),
        "https://files.example.test",
        "https://files.example.test/folder?tab=recent",
    );
    let request = resolved(
        app_a.clone(),
        "https://files.example.test",
        "https://files.example.test/",
    );
    assert!(
        ControlPanelServer::validate_sso_callback_binding(&callback, &request, &expected)
            .is_ok()
    );

    for (changed_callback, changed_request) in [
        (
            resolved(
                app_b,
                "https://files.example.test",
                "https://files.example.test/folder?tab=recent",
            ),
            request.clone(),
        ),
        (
            resolved(
                app_a.clone(),
                "https://files-alt.example.test",
                "https://files-alt.example.test/folder?tab=recent",
            ),
            request.clone(),
        ),
        (
            callback.clone(),
            resolved(
                app_a.clone(),
                "https://files-alt.example.test",
                "https://files-alt.example.test/",
            ),
        ),
        (
            resolved(
                app_a,
                "https://files.example.test",
                "https://files.example.test/other",
            ),
            request.clone(),
        ),
    ] {
        assert!(ControlPanelServer::validate_sso_callback_binding(
            &changed_callback,
            &changed_request,
            &expected,
        )
        .is_err());
    }
}

#[test]
fn refresh_route_requires_exact_target_kind_and_app_instance() {
    let app_alice = AuthTarget::app("control-panel@alice".parse().unwrap());
    let route = resolved(
        app_alice.clone(),
        "https://app.example.test",
        "https://app.example.test/",
    );
    assert!(ControlPanelServer::validate_sso_refresh_route(&route, &app_alice).is_ok());
    assert!(ControlPanelServer::validate_sso_refresh_route(
        &route,
        &AuthTarget::app("control-panel@bob".parse().unwrap()),
    )
    .is_err());
    assert!(ControlPanelServer::validate_sso_refresh_route(
        &route,
        &AuthTarget::system("control-panel".parse().unwrap()),
    )
    .is_err());
}

#[test]
fn control_panel_session_requires_user_system_target() {
    let system = user_token(&AuthTarget::system("control-panel".parse().unwrap()));
    assert!(is_control_panel_user_session(&system).unwrap());

    let app = user_token(&AuthTarget::app("control-panel@alice".parse().unwrap()));
    assert!(!is_control_panel_user_session(&app).unwrap());

    let cli = user_token(&AuthTarget::system("buckycli".parse().unwrap()));
    assert!(!is_control_panel_user_session(&cli).unwrap());

    let mut legacy = system;
    legacy.extra.remove(buckyos_api::TOKEN_TARGET_KIND_CLAIM);
    legacy.extra.insert(
        buckyos_api::APP_INSTANCE_ID_CLAIM.to_string(),
        Value::String("control-panel@system".to_string()),
    );
    assert!(is_control_panel_user_session(&legacy).is_err());
}

#[test]
fn device_principal_kind_is_distinct_from_user() {
    let mut extra = std::collections::HashMap::new();
    extra.insert(
        buckyos_api::TOKEN_PRINCIPAL_KIND_CLAIM.to_string(),
        Value::String(buckyos_api::TOKEN_PRINCIPAL_KIND_DEVICE.to_string()),
    );
    let token = RPCSessionToken {
        token_type: ::kRPC::RPCSessionTokenType::Normal,
        token: None,
        aud: None,
        exp: None,
        iss: Some("verify-hub".to_string()),
        jti: Some("1".to_string()),
        sub: Some("ood1".to_string()),
        appid: Some("buckycli".to_string()),
        sudo: false,
        extra,
    };

    assert_eq!(
        buckyos_api::token_principal_kind(&token).unwrap(),
        TokenPrincipalKind::Device
    );
    assert_ne!(
        buckyos_api::token_principal_kind(&token).unwrap(),
        TokenPrincipalKind::User
    );
}

#[test]
fn refresh_cookie_is_distinct_and_host_only() {
    let req = request(None, true);
    let header = ControlPanelServer::build_refresh_cookie_header(
        &req,
        Some("current-refresh-token"),
        Some(300),
    );

    assert_eq!(
        header,
        "buckyos_refresh_token=current-refresh-token; Path=/; SameSite=Lax; Max-Age=300; HttpOnly; Secure"
    );
    assert!(!header.contains(GATEWAY_SSO_SESSION_COOKIE));
    assert!(!header.contains("Domain="));
}

#[test]
fn refresh_cookie_extraction_ignores_duplicate_session_cookies() {
    let req = request(
        Some(
            "buckyos_session_token=stale-parent-refresh; buckyos_session_token=current-app-session; buckyos_refresh_token=current-app-refresh",
        ),
        true,
    );

    assert_eq!(
        ControlPanelServer::extract_http_cookie(&req, GATEWAY_SSO_REFRESH_COOKIE).as_deref(),
        Some("current-app-refresh")
    );
}

#[test]
fn sso_cookie_headers_include_gateway_session_and_isolated_refresh() {
    let req = request(None, true);
    let exp = buckyos_get_unix_timestamp() + 300;
    let session_token = token_with_exp(exp);
    let refresh_token = token_with_exp(exp);
    let headers = ControlPanelServer::build_sso_cookie_headers(
        &req,
        session_token.as_str(),
        refresh_token.as_str(),
    )
    .unwrap();

    assert_eq!(headers.len(), 2);
    assert!(
        headers[0].starts_with(format!("buckyos_session_token={};", session_token).as_str())
    );
    assert!(
        headers[1].starts_with(format!("buckyos_refresh_token={};", refresh_token).as_str())
    );
    assert!(headers[1].contains("HttpOnly"));
    assert!(headers.iter().all(|header| !header.contains("Domain=")));
}

#[test]
fn clear_auth_cookies_clears_both_host_only_cookies() {
    let req = request(None, true);
    let headers = ControlPanelServer::build_clear_auth_cookie_headers(&req);

    assert_eq!(headers.len(), 2);
    assert_eq!(
        headers[0],
        "buckyos_session_token=; Path=/; SameSite=Lax; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Secure"
    );
    assert_eq!(
        headers[1],
        "buckyos_refresh_token=; Path=/; SameSite=Lax; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly; Secure"
    );
    assert!(headers.iter().all(|header| !header.contains("Domain=")));
}
