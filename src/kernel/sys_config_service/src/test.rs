use serde_json::json;

use super::*;
use buckyos_api::{
    bind_token_ceiling, bind_token_external, bind_token_principal_kind, bind_token_target,
    AuthTarget, SessionCeiling, SystemServiceId, TokenPrincipalKind, UserType,
    VERIFY_HUB_TOKEN_ISSUER,
};

fn test_session_token(sub: Option<&str>, appid: Option<&str>) -> RPCSessionToken {
    let mut token = RPCSessionToken {
        sub: sub.map(|value| value.to_string()),
        appid: appid.map(|value| value.to_string()),
        exp: None,
        token_type: RPCSessionTokenType::Normal,
        token: None,
        iss: Some(VERIFY_HUB_TOKEN_ISSUER.to_string()),
        jti: None,
        aud: None,
        sudo: false,
        extra: HashMap::new(),
    };
    if let Some(appid) = appid.filter(|value| !value.is_empty()) {
        bind_token_principal_kind(&mut token, TokenPrincipalKind::User);
        bind_token_target(
            &mut token,
            &AuthTarget::system(SystemServiceId::parse(appid).unwrap()),
            TokenUse::Session,
        )
        .unwrap();
    }
    token
}

#[test]
fn require_session_identity_rejects_missing_or_blank_fields() {
    let missing_userid = test_session_token(None, Some("test"));
    assert!(matches!(
        require_session_identity(&missing_userid),
        Err(RPCErrors::ParseRequestError(message)) if message == "Missing userid"
    ));

    let blank_userid = test_session_token(Some("  "), Some("test"));
    assert!(matches!(
        require_session_identity(&blank_userid),
        Err(RPCErrors::ParseRequestError(message)) if message == "Missing userid"
    ));

    let missing_appid = test_session_token(Some("alice"), None);
    assert!(require_session_identity(&missing_appid).is_err());

    let blank_appid = test_session_token(Some("alice"), Some(""));
    assert!(require_session_identity(&blank_appid).is_err());

    let valid = test_session_token(Some("alice"), Some("control-panel"));
    assert_eq!(
        require_session_identity(&valid).unwrap(),
        ("alice", "system:control-panel".to_string())
    );
}

#[test]
fn buckyos_dev_config_runtime_writes_require_sudo() {
    let mut token = test_session_token(Some("alice"), Some("control-panel"));
    let direct_write = json!({
        "key": BUCKYOS_DEV_CONFIG_KEY,
        "value": "{}",
    });
    assert!(require_sudo_for_protected_write("sys_config_get", &direct_write, &token).is_ok());
    assert!(require_sudo_for_protected_write("sys_config_set", &direct_write, &token).is_err());
    assert!(require_sudo_for_protected_write(
        "sys_config_set",
        &json!({"key": "system/other", "value": "{}"}),
        &token,
    )
    .is_ok());

    let tx_write = json!({
        "actions": {
            "obj://config/system/buckyos_dev_config": {
                "action": "update",
                "value": "{}",
            }
        }
    });
    assert!(require_sudo_for_protected_write("sys_config_exec_tx", &tx_write, &token).is_err());

    token.sudo = true;
    assert!(require_sudo_for_protected_write("sys_config_set", &direct_write, &token).is_ok());
    assert!(require_sudo_for_protected_write("sys_config_exec_tx", &tx_write, &token).is_ok());
}

#[test]
fn bootstrap_assertion_is_explicit_and_read_only_except_for_own_device() {
    let mut assertion = RPCSessionToken {
        sub: Some("kernel".to_string()),
        appid: Some(NODE_DAEMON_SERVICE_ID.to_string()),
        exp: Some(buckyos_get_unix_timestamp() + 900),
        token_type: RPCSessionTokenType::Normal,
        token: None,
        iss: Some("ood1".to_string()),
        jti: Some("boot-1".to_string()),
        aud: Some(SYSTEM_CONFIG_BOOTSTRAP_AUDIENCE.to_string()),
        sudo: false,
        extra: HashMap::new(),
    };
    assert!(validate_system_config_bootstrap_assertion(&assertion, "ood1").is_ok());

    for method in [
        "sys_config_create",
        "sys_config_get",
        "sys_config_set",
        "sys_config_set_by_json_path",
        "sys_config_exec_tx",
        "sys_config_delete",
        "sys_config_append",
        "sys_config_list",
        "dump_configs_for_scheduler",
        "sys_refresh_trust_keys",
    ] {
        assert!(bootstrap_request_allowed_during_boot(
            method,
            NODE_DAEMON_SERVICE_ID,
        ));
    }
    assert!(!bootstrap_request_allowed_during_boot(
        "dump_configs_for_scheduler",
        "scheduler",
    ));

    for params in [
        json!({"key": "boot/config"}),
        json!({"key": "devices"}),
        json!({"key": "devices/ood2/info"}),
    ] {
        assert!(bootstrap_request_allowed_after_boot(
            "sys_config_get",
            &params,
            "ood1",
            NODE_DAEMON_SERVICE_ID,
        ));
    }
    assert!(bootstrap_request_allowed_after_boot(
        "sys_config_set",
        &json!({"key": "devices/ood1/doc"}),
        "ood1",
        NODE_DAEMON_SERVICE_ID,
    ));
    assert!(!bootstrap_request_allowed_after_boot(
        "sys_config_set",
        &json!({"key": "devices/ood2/doc"}),
        "ood1",
        NODE_DAEMON_SERVICE_ID,
    ));
    assert!(bootstrap_request_allowed_after_boot(
        "sys_config_get",
        &json!({"key": "users/alice/settings"}),
        "ood1",
        "verify-hub",
    ));
    assert!(!bootstrap_request_allowed_after_boot(
        "sys_config_exec_tx",
        &json!({"actions": {}}),
        "ood1",
        NODE_DAEMON_SERVICE_ID,
    ));
    assert!(!bootstrap_request_allowed_after_boot(
        "dump_configs_for_scheduler",
        &json!({}),
        "ood1",
        NODE_DAEMON_SERVICE_ID,
    ));
    assert!(!bootstrap_request_allowed_after_boot(
        "sys_config_set",
        &json!({"key": "devices/ood1/info"}),
        "ood1",
        "verify-hub",
    ));

    assertion.aud = None;
    assert!(validate_system_config_bootstrap_assertion(&assertion, "ood1").is_err());
    assertion.aud = Some(SYSTEM_CONFIG_BOOTSTRAP_AUDIENCE.to_string());
    assertion.sub = Some("ood1".to_string());
    assert!(validate_system_config_bootstrap_assertion(&assertion, "ood1").is_ok());
    assertion.appid = Some("verify-hub".to_string());
    assert!(validate_system_config_bootstrap_assertion(&assertion, "ood1").is_ok());
    assertion.extra.insert(
        "target_kind".to_string(),
        Value::String("system".to_string()),
    );
    assert!(validate_system_config_bootstrap_assertion(&assertion, "ood1").is_err());
    assertion.extra.clear();
    assert!(validate_system_config_bootstrap_assertion(&assertion, "ood2").is_err());
}

fn restricted_token(sub: &str, ceiling: &SessionCeiling) -> RPCSessionToken {
    let mut token = test_session_token(Some(sub), Some("control-panel"));
    bind_token_ceiling(&mut token, ceiling);
    token
}

fn denial_reason(result: Result<()>) -> DenyReason {
    let error = result.expect_err("request should be denied");
    AccessDenial::from_rpc_error(&error)
        .expect("denial carries its reason")
        .reason
}

#[test]
fn restricted_sessions_reach_only_their_own_account_self_keys() {
    let limited = restricted_token("carol", &SessionCeiling::for_user_type(UserType::Limited));
    let key = |key: &str| json!({ "key": key, "value": "{}", "json_path": "/name" });
    for (method, target) in [
        ("sys_config_get", "users/carol/settings"),
        ("sys_config_get", "users/carol/profile"),
        ("sys_config_get", "obj://config/users/carol/profile"),
        ("sys_config_set", "users/carol/profile"),
        ("sys_config_set_by_json_path", "users/carol/profile"),
    ] {
        assert!(
            authorize_restricted_session(method, &key(target), &limited).is_ok(),
            "{method} {target}"
        );
    }
    for (method, target) in [
        ("sys_config_get", "users/carol/doc"),
        ("sys_config_get", "users/alice/profile"),
        ("sys_config_get", "users/carol/../alice/profile"),
        ("sys_config_get", "system/rbac/policy"),
        ("sys_config_set", "users/carol/settings"),
        ("sys_config_set", "users/carol/doc"),
        ("sys_config_create", "users/carol/profile"),
        ("sys_config_append", "users/carol/profile"),
        ("sys_config_delete", "users/carol/profile"),
        ("sys_config_list", "users/carol"),
        ("dump_configs_for_scheduler", "users"),
        ("sys_refresh_trust_keys", "users/carol/profile"),
    ] {
        assert_eq!(
            denial_reason(authorize_restricted_session(method, &key(target), &limited)),
            DenyReason::SessionKindNotAllowed,
            "{method} {target}"
        );
    }
    let tx = json!({ "actions": { "users/carol/profile": { "action": "update", "value": "{}" } } });
    assert_eq!(
        denial_reason(authorize_restricted_session("sys_config_exec_tx", &tx, &limited)),
        DenyReason::SessionKindNotAllowed
    );

    let narrowed = restricted_token("carol", &SessionCeiling::restricted([SessionScope::MsgGroup]));
    assert_eq!(
        denial_reason(authorize_restricted_session(
            "sys_config_get",
            &key("users/carol/settings"),
            &narrowed
        )),
        DenyReason::SessionCeilingExceeded
    );

    let mut external = restricted_token("did:bns:alice", &SessionCeiling::external());
    bind_token_external(&mut external);
    for (method, target) in [
        ("sys_config_get", "users/did:bns:alice/settings"),
        ("sys_config_get", "users/did:bns:alice/profile"),
        ("sys_config_set", "users/did:bns:alice/profile"),
        ("sys_config_list", "users"),
    ] {
        assert_eq!(
            denial_reason(authorize_restricted_session(method, &key(target), &external)),
            DenyReason::SessionKindNotAllowed,
            "{method} {target}"
        );
    }

    let user = test_session_token(Some("bob"), Some("control-panel"));
    assert!(authorize_restricted_session("sys_config_list", &key("users"), &user).is_ok());
    assert!(authorize_restricted_session("sys_config_exec_tx", &tx, &user).is_ok());
}

fn principal_token(sub: &str, kind: TokenPrincipalKind) -> RPCSessionToken {
    let mut token = test_session_token(Some(sub), Some("control-panel"));
    bind_token_principal_kind(&mut token, kind);
    token
}

async fn identity_store() -> (tempfile::TempDir, SledStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = SledStore::open(dir.path()).unwrap();
    for (key, value) in [
        ("users/bob/doc", json!({ "id": "did:bns:bob", "name": "bob" })),
        ("users/bob/profile", json!({ "did": "did:bns:bob", "name": "Bob" })),
        ("users/bob/settings", json!({ "user_id": "bob", "type": "user" })),
        ("users/carol/doc", json!({ "id": "did:bns:carol" })),
        ("users/carol/profile", json!({ "did": "did:bns:carol" })),
        ("users/carol/settings", json!({ "user_id": "carol", "type": "limited" })),
        ("users/alice/settings", json!({ "user_id": "alice", "type": "admin" })),
        ("users/eve/profile", json!({ "did": "did:bns:eve" })),
    ] {
        store.set(key.to_string(), value.to_string()).await.unwrap();
    }
    store
        .set(
            "system/rbac/policy".to_string(),
            "g, dave, admin\ng, su_dave, su_admin".to_string(),
        )
        .await
        .unwrap();
    (dir, store)
}

#[tokio::test]
async fn profile_writes_keep_the_did_bound_by_the_account_doc() {
    let (_dir, store) = identity_store().await;
    let store: &dyn KVStoreProvider = &store;
    let bob = principal_token("bob", TokenPrincipalKind::User);
    let mut sudo_bob = bob.clone();
    sudo_bob.sudo = true;
    let profile = |did: &str| json!({ "did": did, "name": "x" }).to_string();
    let path = |path: &str, value: Value| {
        KVAction::SetByJsonPath(HashMap::from([(path.to_string(), Some(value))]))
    };
    let guard = |token: &RPCSessionToken, user: &str, key: &str, action: KVAction| {
        let token = token.clone();
        let user = user.to_string();
        let key = key.to_string();
        async move { guard_profile_write(store, &token, &user, &key, &action).await }
    };

    for action in [
        KVAction::Update(profile("did:bns:bob")),
        KVAction::Create(profile("did:bns:bob")),
        path("/name", json!("Bobby")),
        path("/did", json!("did:bns:bob")),
    ] {
        assert!(guard(&bob, "bob", "users/bob/profile", action).await.is_ok());
    }
    for token in [&bob, &sudo_bob] {
        for action in [
            KVAction::Update(profile("did:bns:alice")),
            KVAction::Create(profile("did:bns:alice")),
            KVAction::Update(json!({ "name": "no did" }).to_string()),
            KVAction::Update(json!({ "did": "did:bns:bob", "id": "did:bns:alice" }).to_string()),
            KVAction::Update(json!({ "id": "did:bns:bob" }).to_string()),
            KVAction::Update(json!({ "did": "did:bns:bob", "id": "did:bns:bob" }).to_string()),
            KVAction::Update("not json".to_string()),
            path("/did", json!("did:bns:alice")),
            path("/id", json!("did:bns:alice")),
            path("", json!({ "did": "did:bns:alice" })),
            KVAction::Append("{}".to_string()),
            KVAction::Remove,
        ] {
            let result = guard(token, "bob", "users/bob/profile", action).await;
            assert!(matches!(result, Err(RPCErrors::NoPermission(_))), "{result:?}");
        }
    }
    // A profile whose account binds no DID cannot be written by its owner at all.
    assert!(matches!(
        guard(&principal_token("eve", TokenPrincipalKind::User), "eve", "users/eve/profile", KVAction::Update(profile("did:bns:eve"))).await,
        Err(RPCErrors::NoPermission(_))
    ));
    // Other keys are not guarded here.
    assert!(guard(&bob, "bob", "users/bob/apps/notes/settings", KVAction::Remove).await.is_ok());

    let limited = restricted_token("carol", &SessionCeiling::for_user_type(UserType::Limited));
    assert!(guard(&limited, "carol", "users/carol/profile", path("/name", json!("C"))).await.is_ok());
    assert!(matches!(
        guard(&limited, "carol", "users/carol/profile", KVAction::Update(profile("did:bns:bob"))).await,
        Err(RPCErrors::NoPermission(_))
    ));
    let mut app = principal_token("bob", TokenPrincipalKind::App);
    bind_token_target(
        &mut app,
        &AuthTarget::App { app_instance_id: "notes@bob".parse().unwrap() },
        TokenUse::Session,
    )
    .unwrap();
    let agent = principal_token("did:web:agent.example.com", TokenPrincipalKind::Agent);
    for token in [&app, &agent] {
        assert!(matches!(
            guard(token, "bob", "users/bob/profile", KVAction::Update(profile("did:bns:carol"))).await,
            Err(RPCErrors::NoPermission(_))
        ));
    }

    // Identity managers: admins (by account type or RBAC role), services, devices and
    // the node's bootstrap assertion.
    let mut bootstrap = test_session_token(Some("kernel"), Some(NODE_DAEMON_SERVICE_ID));
    bootstrap.iss = Some("ood1".to_string());
    bootstrap.extra.clear();
    for (token, user) in [
        (principal_token("alice", TokenPrincipalKind::User), "alice"),
        (principal_token("dave", TokenPrincipalKind::User), "dave"),
        (principal_token("kernel", TokenPrincipalKind::System), "kernel"),
        (principal_token("ood1", TokenPrincipalKind::Device), "ood1"),
        (bootstrap, "kernel"),
    ] {
        for action in [KVAction::Update(profile("did:bns:carol")), KVAction::Remove] {
            assert!(guard(&token, user, "users/bob/profile", action).await.is_ok(), "{user}");
        }
    }
}

#[test]
fn profile_owner_matches_only_profile_keys() {
    assert_eq!(profile_owner("users/bob/profile"), Some("bob"));
    assert_eq!(profile_owner("users/bob/doc"), None);
    assert_eq!(profile_owner("users/bob/apps/x/profile"), None);
    assert_eq!(profile_owner("users//profile"), None);
    assert_eq!(profile_owner("system/profile"), None);
}

#[test]
fn get_full_res_path_builds_config_uri_and_storage_key() {
    assert_eq!(
        get_full_res_path("users/alice/settings").unwrap(),
        (
            "obj://config/users/alice/settings".to_string(),
            "users/alice/settings".to_string()
        )
    );
    assert_eq!(
        get_full_res_path("/config/system/rbac/policy").unwrap(),
        (
            "obj://config/system/rbac/policy".to_string(),
            "system/rbac/policy".to_string()
        )
    );
    assert_eq!(
        get_full_res_path("obj://config/boot/config").unwrap(),
        (
            "obj://config/boot/config".to_string(),
            "boot/config".to_string()
        )
    );
}

#[test]
fn transaction_main_key_preserves_colons_in_key() {
    let params = json!({
        "main_key": {
            "key": "users/devtest/apps/did:bns:demo.root/mutation",
            "revision": 7,
        }
    });
    assert_eq!(
        parse_tx_main_key(&params).unwrap(),
        Some((
            "users/devtest/apps/did:bns:demo.root/mutation".to_string(),
            7,
        ))
    );
    assert!(parse_tx_main_key(&json!({ "main_key": "legacy:7" })).is_err());
}

#[tokio::test]
async fn only_loopback_connections_allow_larger_scheduler_transactions() {
    use http::StatusCode;
    use http_body_util::{BodyExt, Full};

    let local = "127.0.0.1:1234";
    let remote = "192.0.2.10:1234";
    let limit = DEFAULT_MAX_RPC_BODY_SIZE;
    for (peer, size, expected) in [
        (Some(remote), limit, StatusCode::OK),
        (Some(remote), limit + 1, StatusCode::PAYLOAD_TOO_LARGE),
        (None, limit + 1, StatusCode::PAYLOAD_TOO_LARGE),
        (Some(local), 2 * limit, StatusCode::OK),
        (Some("[::1]:1234"), 2 * limit, StatusCode::OK),
        (Some(local), 2 * limit + 1, StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        let info = StreamInfo::with_addrs(peer.map(String::from), Some(local.into()));
        let rpc = RPCRequest::new("sys_config_exec_tx", json!({"actions": {
            "system/scheduler/snapshot": {"action": "update", "value": "{}"}
        }}));
        let mut body = serde_json::to_vec(&rpc).unwrap();
        body.resize(size, b' ');
        let req = http::Request::post("/kapi/system_config")
            .header("X-Forwarded-For", "127.0.0.1")
            .body(Full::new(Bytes::from(body)).map_err(|e| match e {}).boxed())
            .unwrap();
        let response = SystemConfigServer::new().serve_request(req, info).await.unwrap();
        assert_eq!(response.status(), expected, "peer={peer:?} size={size}");
        if expected == StatusCode::OK {
            let bytes = response.collect().await.unwrap().to_bytes();
            let rpc: RPCResponse = serde_json::from_slice(&bytes).unwrap();
            assert!(matches!(rpc.result, RPCResult::Failed(err) if err.contains("No session token")));
        }
    }
}

#[test]
fn security_state_reload_uses_config_uri() {
    assert!(should_reload_security_state("obj://config/boot/config"));
    assert!(should_reload_security_state(
        "obj://config/system/rbac/policy"
    ));
    assert!(!should_reload_security_state("/config/system/rbac/policy"));
    assert!(!should_reload_security_state(
        "obj://config/users/alice/settings"
    ));
}

#[test]
fn strong_negative_resolver_state_detection() {
    assert!(value_carries_strong_negative_status(
        r#"{"document_status":"revoked","updated_by":"admin"}"#
    ));
    assert!(value_carries_strong_negative_status(
        r#"{"document_status":"missing"}"#
    ));
    assert!(!value_carries_strong_negative_status(
        r#"{"document_status":"active"}"#
    ));
    assert!(!value_carries_strong_negative_status("not json"));
    assert!(!value_carries_strong_negative_status(r#"{"other":1}"#));
}

#[test]
fn internal_meta_key_accepts_config_uri() {
    assert!(is_internal_meta_key("obj://config/__meta/revision"));
    assert!(is_internal_meta_key("/config/__meta/revision"));
    assert!(is_internal_meta_key("/__meta/revision"));
    assert!(!is_internal_meta_key("obj://config/users/__meta/revision"));
}

#[test]
fn normalizes_system_config_store_kind() {
    assert_eq!(normalize_system_config_store_kind(None), "sled");
    assert_eq!(
        normalize_system_config_store_kind(Some(" KLOG ".to_string())),
        "klog"
    );
    assert_eq!(
        normalize_system_config_store_kind(Some("sled".to_string())),
        "sled"
    );
}

#[test]
fn resolves_system_config_port() {
    assert_eq!(
        resolve_system_config_port(Some(" 43210 ".to_string())),
        43210
    );
    for raw in [None, Some("invalid".to_string()), Some(String::new())] {
        assert_eq!(
            resolve_system_config_port(raw),
            DEFAULT_SYSTEM_CONFIG_SERVICE_MAIN_PORT
        );
    }
}

#[test]
fn parses_bootstrap_env_flag() {
    for value in ["1", "true", "TRUE", "yes", "on"] {
        assert!(env_flag_enabled_value(value));
    }
    for value in ["", "0", "false", "off", "no"] {
        assert!(!env_flag_enabled_value(value));
    }
}

#[test]
fn security_reload_retry_only_runs_for_klog_without_security_config() {
    assert!(needs_security_reload_retry(true, false));
    assert!(!needs_security_reload_retry(true, true));
    assert!(!needs_security_reload_retry(false, false));
}

#[test]
fn security_reload_retry_uses_fast_then_slow_delay() {
    assert_eq!(
        security_reload_retry_delay_secs(1),
        SECURITY_RELOAD_FAST_RETRY_SECS
    );
    assert_eq!(
        security_reload_retry_delay_secs(SECURITY_RELOAD_FAST_RETRY_ATTEMPTS),
        SECURITY_RELOAD_FAST_RETRY_SECS
    );
    assert_eq!(
        security_reload_retry_delay_secs(SECURITY_RELOAD_FAST_RETRY_ATTEMPTS + 1),
        SECURITY_RELOAD_SLOW_RETRY_SECS
    );
}

#[path = "trust_keys_tests.rs"]
mod trust_keys_tests;
