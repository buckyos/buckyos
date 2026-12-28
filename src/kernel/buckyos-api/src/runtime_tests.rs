use super::*;

#[tokio::test]
async fn appclient_config_uses_the_owner_canonical_zone() {
    let _lock = crate::tests::test_env_lock().lock().unwrap();
    let config_dir = std::env::temp_dir().join(format!(
        "buckyos-owner-zone-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&config_dir).unwrap();
    let previous_home =
        crate::tests::set_env_var("BUCKYOS_DEV_HOME", &config_dir.to_string_lossy());
    let key = serde_json::from_value(serde_json::json!({
        "kty": "OKP", "crv": "Ed25519", "x": "qJdNEtscIYwTo-I0K7iPEt_UZdBDRd4r16jdBfNR0tM"
    }))
    .unwrap();
    let alice = DID::new("bns", "alice");
    let mut owner = OwnerDocument::new(alice.clone(), "alice".into(), "Alice".into(), key);
    let mut results = Vec::new();
    for zone in [alice.clone(), DID::new("web", "charlie.me")] {
        if zone != alice {
            owner.set_default_zone_did(zone.clone());
        }
        std::fs::write(
            config_dir.join("user_config.json"),
            serde_json::to_vec(&owner).unwrap(),
        )
        .unwrap();
        let mut runtime = BuckyOSRuntime::new("notes.example", None, BuckyOSRuntimeType::AppClient);
        let result = runtime.fill_by_load_config().await;
        results.push((result, runtime.zone_id, zone, runtime.user_id));
    }
    crate::tests::restore_env_var("BUCKYOS_DEV_HOME", previous_home);
    std::fs::remove_dir_all(config_dir).unwrap();
    for (result, actual_zone, expected_zone, user) in results {
        result.unwrap();
        assert_eq!(actual_zone, expected_zone);
        assert_eq!(user.as_deref(), Some("alice"));
    }
}

fn appclient_session_token(target: &AuthTarget, token_use: TokenUse) -> String {
    let (private_pem, _) = generate_ed25519_key_pair();
    let key = EncodingKey::from_ed_pem(private_pem.as_bytes()).unwrap();
    let (_, mut token) =
        RPCSessionToken::generate_jwt_token("bob", target.appid_claim(), None, &key).unwrap();
    token.iss = Some(VERIFY_HUB_TOKEN_ISSUER.to_string());
    token
        .extra
        .insert("principal_kind".into(), Value::String("user".into()));
    crate::bind_token_target(&mut token, target, token_use).unwrap();
    token
        .generate_jwt(Some(VERIFY_HUB_TOKEN_ISSUER.to_string()), &key)
        .unwrap()
}

struct RefreshTestEnv {
    _lock: std::sync::MutexGuard<'static, ()>,
    gateway: Option<String>,
}

impl RefreshTestEnv {
    fn new() -> Self {
        let lock = crate::tests::test_env_lock().lock().unwrap();
        let gateway = crate::tests::set_env_var(BUCKYOS_HOST_GATEWAY_ENV, "127.0.0.1");
        Self {
            _lock: lock,
            gateway,
        }
    }
}

impl Drop for RefreshTestEnv {
    fn drop(&mut self) {
        crate::tests::restore_env_var(BUCKYOS_HOST_GATEWAY_ENV, self.gateway.take());
    }
}

fn refresh_test_pair(generation: &str, expires: u64) -> TokenPair {
    let target = AuthTarget::app("notes.example.com@alice".parse().unwrap());
    token_pair_for(&target, "alice", generation, expires)
}

fn token_pair_for(
    target: &AuthTarget,
    subject: &str,
    generation: &str,
    expires: u64,
) -> TokenPair {
    let make_token = |token_use| {
        let mut token =
            RPCSessionToken::from_string(&appclient_session_token(target, token_use)).unwrap();
        token.exp = Some(expires);
        token.sub = Some(subject.into());
        token.extra.insert("session".into(), serde_json::json!(42));
        token.jti = Some(generation.into());
        serde_json::to_string(&token).unwrap()
    };
    TokenPair {
        session_token: make_token(TokenUse::Session),
        refresh_token: make_token(TokenUse::Refresh),
    }
}

type RefreshRequest = (Value, tokio::sync::oneshot::Sender<Option<Value>>);

async fn refresh_test_server() -> (
    u16,
    tokio::sync::mpsc::UnboundedReceiver<RefreshRequest>,
    tokio::task::JoinHandle<()>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (requests, receiver) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let requests = requests.clone();
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                let mut content_length = 0;
                loop {
                    let mut line = String::new();
                    if stream.read_line(&mut line).await.unwrap_or_default() == 0 {
                        return;
                    }
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            content_length = value.trim().parse().unwrap();
                        }
                    }
                }
                let mut body = vec![0; content_length];
                stream.read_exact(&mut body).await.unwrap();
                let request: Value = serde_json::from_slice(&body).unwrap();
                let sequence = request["sys"][0].clone();
                let (send_response, response) =
                    tokio::sync::oneshot::channel::<Option<Value>>();
                if requests.send((request, send_response)).is_err() {
                    return;
                }
                let Ok(Some(mut response)) = response.await else {
                    return;
                };
                response["sys"] = serde_json::json!([sequence]);
                let response = response.to_string();
                let _ = stream.write_all(format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response.len(), response
                ).as_bytes()).await;
            });
        }
    });
    (port, receiver, server)
}

async fn refresh_test_runtime() -> (
    BuckyOSRuntime,
    tokio::sync::mpsc::UnboundedReceiver<RefreshRequest>,
    tokio::task::JoinHandle<()>,
) {
    let (port, receiver, server) = refresh_test_server().await;
    let mut runtime = BuckyOSRuntime::new(
        "notes.example.com",
        Some("alice".into()),
        BuckyOSRuntimeType::AppService,
    );
    runtime.node_gateway_port = port;
    runtime
        .replace_token_pair(refresh_test_pair("old", buckyos_get_unix_timestamp() + 20))
        .await
        .unwrap();
    (runtime, receiver, server)
}

async fn next_refresh(
    requests: &mut tokio::sync::mpsc::UnboundedReceiver<RefreshRequest>,
) -> RefreshRequest {
    tokio::time::timeout(Duration::from_secs(REFRESH_TIMEOUT_SECS + 5), requests.recv())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn bucket_clients_use_gateway_and_preserve_token_lifecycle() {
    let _env = RefreshTestEnv::new();
    let (mut runtime, mut requests, server) = refresh_test_runtime().await;
    runtime
        .replace_token_pair(refresh_test_pair("old", buckyos_get_unix_timestamp() + 600))
        .await
        .unwrap();
    let old_token = runtime.get_session_token().await;
    let old_client = runtime.get_bucket_client().await.unwrap();
    runtime
        .replace_token_pair(refresh_test_pair("new", buckyos_get_unix_timestamp() + 600))
        .await
        .unwrap();
    let new_token = runtime.get_session_token().await;
    assert_ne!(old_token, new_token);
    let new_client = runtime.get_bucket_client().await.unwrap();
    for (client, token) in [(old_client, old_token), (new_client, new_token)] {
        let call = tokio::spawn(async move { client.list(None, None).await });
        let (request, response) = next_refresh(&mut requests).await;
        assert_eq!(request["method"], "bucket.list");
        assert_eq!(request["sys"][1], token);
        response.send(Some(serde_json::json!({ "result": [] }))).unwrap();
        assert!(call.await.unwrap().unwrap().is_empty());
    }
    for state in [RuntimeAuthState::ReauthorizationRequired, RuntimeAuthState::Unavailable] {
        runtime.authentication.write().await.state = state;
        assert!(runtime.get_bucket_client().await.is_err());
        assert!(requests.try_recv().is_err());
    }
    server.abort();
}

#[tokio::test]
async fn a_container_reaches_loopback_services_through_the_node_gateway() {
    let _env = RefreshTestEnv::new();
    env::set_var(BUCKYOS_HOST_GATEWAY_ENV, "192.0.2.20");
    for runtime_type in [BuckyOSRuntimeType::AppService, BuckyOSRuntimeType::FrameService] {
        for gateway_port in [DEFAULT_NODE_GATEWAY_PORT, 43180] {
            let mut runtime = BuckyOSRuntime::new("notes.example.com", Some("alice".into()), runtime_type.clone());
            runtime.node_gateway_port = gateway_port;
            runtime.device_config = Some(DeviceDocument::new("ood1", "test-key".into()));
            let expected = format!("http://192.0.2.20:{gateway_port}");
            assert_eq!(runtime.named_store_base_url(), expected);
            for service in [NFS_SERVER_SERVICE_NAME, AIWORKSPACE_SERVICE_NAME] {
                assert_eq!(runtime.get_zone_service_url(service, false).await.unwrap(), format!("{expected}/kapi/{service}"));
            }
            assert!(runtime.system_config_client.get().is_none());
        }
    }
}

#[tokio::test]
async fn concurrent_refresh_waiters_share_one_pair_and_next_rotation() {
    let _env = RefreshTestEnv::new();
    let (runtime, mut requests, server) = refresh_test_runtime().await;
    let shared_client = runtime.get_system_config_client().await.unwrap();
    let old_refresh = runtime.refresh_token.read().await.clone();
    let runtime = Arc::new(runtime);
    let barrier = Arc::new(tokio::sync::Barrier::new(17));
    let mut waiters = Vec::new();
    for _ in 0..16 {
        let runtime = runtime.clone();
        let barrier = barrier.clone();
        waiters.push(tokio::spawn(async move {
            barrier.wait().await;
            runtime.renew_token_from_verify_hub().await.unwrap();
            (
                runtime.get_session_token().await,
                runtime.refresh_token.read().await.clone(),
            )
        }));
    }
    barrier.wait().await;
    let (request, respond) = next_refresh(&mut requests).await;
    assert_eq!(request["method"], "refresh_token");
    assert_eq!(request["params"]["refresh_token"], old_refresh);
    let pair = refresh_test_pair("new", buckyos_get_unix_timestamp() + 600);
    respond
        .send(Some(serde_json::json!({ "result": pair })))
        .unwrap();
    for waiter in waiters {
        let observed = waiter.await.unwrap();
        assert_eq!(
            observed,
            (pair.session_token.clone(), pair.refresh_token.clone())
        );
    }
    assert!(requests.try_recv().is_err());
    assert_eq!(
        shared_client.get_session_token().await.as_deref(),
        Some(pair.session_token.as_str())
    );
    let expiring = refresh_test_pair("new", buckyos_get_unix_timestamp() + 10);
    *runtime.session_token.write().await = expiring.session_token;
    let next_runtime = runtime.clone();
    let next = tokio::spawn(async move { next_runtime.renew_token_from_verify_hub().await });
    let (request, respond) = next_refresh(&mut requests).await;
    assert_eq!(request["params"]["refresh_token"], pair.refresh_token);
    let second_pair = refresh_test_pair("second", buckyos_get_unix_timestamp() + 600);
    respond
        .send(Some(serde_json::json!({ "result": second_pair })))
        .unwrap();
    next.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, second_pair.session_token);
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::Ready
    );

    // Five minutes left: kept for the runtime itself, renewed before it is lent.
    let lent = refresh_test_pair("lent", buckyos_get_unix_timestamp() + 300);
    *runtime.session_token.write().await = lent.session_token.clone();
    *runtime.refresh_token.write().await = lent.refresh_token.clone();
    runtime.renew_token_from_verify_hub().await.unwrap();
    assert!(requests.try_recv().is_err(), "no renewal 30 seconds ahead");
    let ahead_runtime = runtime.clone();
    let ahead = tokio::spawn(async move { ahead_runtime.renew_token_ahead(600).await });
    let (request, respond) = next_refresh(&mut requests).await;
    assert_eq!(request["params"]["refresh_token"], lent.refresh_token);
    let fresh = refresh_test_pair("fresh", buckyos_get_unix_timestamp() + 900);
    respond.send(Some(serde_json::json!({ "result": fresh }))).unwrap();
    ahead.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, fresh.session_token);
    server.abort();
}

#[tokio::test]
async fn lost_refresh_response_retries_the_same_credential_within_grace() {
    let _env = RefreshTestEnv::new();
    let (runtime, mut requests, server) = refresh_test_runtime().await;
    let old = runtime.refresh_token.read().await.clone();
    let runtime = Arc::new(runtime);
    let operation_runtime = runtime.clone();
    let operation =
        tokio::spawn(async move { operation_runtime.renew_token_from_verify_hub().await });
    let started = std::time::Instant::now();
    let (request, response) = next_refresh(&mut requests).await;
    assert_eq!(request["params"]["refresh_token"], old);
    response.send(None).unwrap();
    let (retry, response) = next_refresh(&mut requests).await;
    assert_eq!(retry["params"]["refresh_token"], old);
    assert!(started.elapsed() < Duration::from_secs(10));
    let pair = refresh_test_pair(
        "rotated-on-first-request",
        buckyos_get_unix_timestamp() + 600,
    );
    response
        .send(Some(serde_json::json!({ "result": pair })))
        .unwrap();
    operation.await.unwrap().unwrap();
    assert_eq!(
        runtime.refresh_token.read().await.as_str(),
        pair.refresh_token
    );
    server.abort();
}

#[tokio::test]
async fn cancelled_refresh_releases_lock_and_preserves_pair() {
    let _env = RefreshTestEnv::new();
    let (runtime, mut requests, server) = refresh_test_runtime().await;
    let old_session = runtime.session_token.read().await.clone();
    let old_refresh = runtime.refresh_token.read().await.clone();
    let runtime = Arc::new(runtime);
    let first_runtime = runtime.clone();
    let first = tokio::spawn(async move { first_runtime.renew_token_from_verify_hub().await });
    let (_, stalled) = next_refresh(&mut requests).await;
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    assert_eq!(*runtime.session_token.read().await, old_session);
    assert_eq!(*runtime.refresh_token.read().await, old_refresh);
    drop(stalled);
    let second_runtime = runtime.clone();
    let second =
        tokio::spawn(async move { second_runtime.renew_token_from_verify_hub().await });
    let (request, response) = next_refresh(&mut requests).await;
    assert_eq!(request["params"]["refresh_token"], old_refresh);
    let pair = refresh_test_pair("recovered", buckyos_get_unix_timestamp() + 600);
    response
        .send(Some(serde_json::json!({ "result": pair })))
        .unwrap();
    second.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, pair.session_token);
    server.abort();
}

/// The outcome of the last refresh has been unknown for longer than the recovery window.
fn outlast_recovery_window(runtime: &BuckyOSRuntime) {
    *runtime.pending_refresh.lock().unwrap() =
        Some(Instant::now() - Duration::from_secs(REFRESH_RECOVERY_SECONDS + 1));
}

#[tokio::test]
async fn an_app_keeps_asking_after_the_recovery_window_until_it_is_refused() {
    let _env = RefreshTestEnv::new();
    let (runtime, mut requests, server) = refresh_test_runtime().await;
    let old_refresh = runtime.refresh_token.read().await.clone();
    let runtime = Arc::new(runtime);
    outlast_recovery_window(&runtime);

    // Verify Hub still does not answer: backed off, not over.
    let operation = renew(&runtime);
    for _ in 0..3 {
        let (request, response) = next_refresh(&mut requests).await;
        assert_eq!(request["params"]["refresh_token"], old_refresh);
        response.send(None).unwrap();
    }
    assert!(operation.await.unwrap().is_err());
    let status = runtime.get_authentication_status().await;
    assert_eq!(status.state, RuntimeAuthState::RetryPending);
    assert!(status.next_retry_time.is_some());

    // It never rotated the token: the App is back.
    elapse_backoff(&runtime).await;
    let operation = renew(&runtime);
    let (request, response) = next_refresh(&mut requests).await;
    assert_eq!(request["params"]["refresh_token"], old_refresh);
    let pair = refresh_test_pair("back", buckyos_get_unix_timestamp() + 20);
    response
        .send(Some(serde_json::json!({ "result": pair })))
        .unwrap();
    operation.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, pair.session_token);
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::Ready
    );

    // It did rotate the token and the answer was lost: only a new login helps.
    outlast_recovery_window(&runtime);
    let operation = renew(&runtime);
    let (_, response) = next_refresh(&mut requests).await;
    response
        .send(rejected(DenyReason::CredentialState, "refresh_token_reused"))
        .unwrap();
    assert!(operation.await.unwrap().is_err());
    let status = runtime.get_authentication_status().await;
    assert_eq!(status.state, RuntimeAuthState::ReauthorizationRequired);
    assert!(status.is_terminal());
    assert!(runtime.renew_token_from_verify_hub().await.is_err());
    assert!(requests.try_recv().is_err());
    server.abort();
}

#[tokio::test]
async fn a_service_of_this_node_logs_in_again_after_the_recovery_window() {
    let _env = RefreshTestEnv::new();
    let (runtime, _, mut requests, server) =
        expired_device_runtime(BuckyOSRuntimeType::KernelService).await;
    let runtime = Arc::new(runtime);
    outlast_recovery_window(&runtime);
    let operation = renew(&runtime);
    let (request, response) = next_login(&mut requests).await;
    assert_eq!(request["method"], "login_by_jwt", "the old refresh token is not shown again");
    let pair = token_pair_for(
        &runtime.get_auth_target().unwrap(),
        "ood1",
        "new",
        buckyos_get_unix_timestamp() + 900,
    );
    response
        .send(Some(serde_json::json!({ "result": pair })))
        .unwrap();
    operation.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, pair.session_token);
    server.abort();
}

#[tokio::test]
async fn a_token_is_lent_with_what_it_has_left_while_verify_hub_does_not_answer() {
    let _env = RefreshTestEnv::new();
    let (mut runtime, mut requests, server) = refresh_test_runtime().await;
    let now = buckyos_get_unix_timestamp();
    let current = full_session_pair("current", now + 590);
    runtime.replace_token_pair(current.clone()).await.unwrap();
    let runtime = Arc::new(runtime);
    let lend = || {
        let runtime = runtime.clone();
        tokio::spawn(async move { runtime.renew_token_ahead(600).await })
    };

    let lent = lend();
    for _ in 0..3 {
        let (_, response) = next_refresh(&mut requests).await;
        response.send(None).unwrap();
    }
    lent.await.unwrap().unwrap();
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::Ready
    );
    assert_eq!(runtime.get_session_token().await, current.session_token);
    lend().await.unwrap().unwrap();
    assert!(requests.try_recv().is_err(), "the next command does not wait again");

    elapse_backoff(&runtime).await;
    let lent = lend();
    let (request, response) = next_refresh(&mut requests).await;
    assert_eq!(request["params"]["refresh_token"], current.refresh_token);
    let renewed = full_session_pair("renewed", now + SESSION_TOKEN_EXPIRE_SECONDS);
    response
        .send(Some(serde_json::json!({ "result": renewed })))
        .unwrap();
    lent.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, renewed.session_token);
    server.abort();
}

#[tokio::test]
async fn cancelled_pair_commit_never_publishes_half_a_pair() {
    let mut runtime = BuckyOSRuntime::new(
        "notes.example.com",
        Some("alice".into()),
        BuckyOSRuntimeType::AppService,
    );
    let old = refresh_test_pair("old", buckyos_get_unix_timestamp() + 600);
    runtime.replace_token_pair(old.clone()).await.unwrap();
    let refresh = runtime.refresh_token.write().await;
    let mut commit = Box::pin(
        runtime.commit_token_pair(refresh_test_pair("new", buckyos_get_unix_timestamp() + 600)),
    );
    assert!(futures_util::poll!(&mut commit).is_pending());
    assert!(runtime.session_token.try_read().is_err());
    drop(commit);
    assert_eq!(*runtime.session_token.read().await, old.session_token);
    assert_eq!(*refresh, old.refresh_token);
}

#[tokio::test]
async fn cancelled_commit_finishes_cached_client_sync_and_auth_recovery() {
    let mut runtime = BuckyOSRuntime::new(
        "notes.example.com",
        Some("alice".into()),
        BuckyOSRuntimeType::AppService,
    );
    let old = refresh_test_pair("old", buckyos_get_unix_timestamp() + 600);
    runtime.replace_token_pair(old).await.unwrap();
    let client = runtime.get_system_config_client().await.unwrap();
    runtime.authentication.write().await.state = RuntimeAuthState::RetryPending;
    *runtime.pending_refresh.lock().unwrap() = Some(Instant::now());
    let pair = refresh_test_pair("recovered", buckyos_get_unix_timestamp() + 600);
    let mut commit = Box::pin(runtime.commit_token_pair(pair.clone()));
    assert!(futures_util::poll!(&mut commit).is_pending());
    assert!(runtime.session_token.try_read().is_err());
    drop(commit);
    assert_eq!(runtime.get_authentication_status().await.state, RuntimeAuthState::Ready);
    assert!(runtime.pending_refresh.lock().unwrap().is_none());
    let session = tokio::time::timeout(Duration::from_secs(5), runtime.get_session_token()).await.unwrap();
    assert_eq!(session, pair.session_token);
    assert_eq!(*runtime.refresh_token.read().await, pair.refresh_token);
    assert_eq!(client.get_session_token().await.as_deref(), Some(pair.session_token.as_str()));
}

#[tokio::test]
async fn refresh_timeout_has_bounded_retries_and_shared_backoff() {
    let _env = RefreshTestEnv::new();
    let (runtime, mut requests, server) = refresh_test_runtime().await;
    let original = runtime.session_token.read().await.clone();
    let runtime = Arc::new(runtime);
    let operation_runtime = runtime.clone();
    let operation =
        tokio::spawn(async move { operation_runtime.renew_token_from_verify_hub().await });
    let mut pending = Vec::new();
    for _ in 0..3 {
        let (_, response) = next_refresh(&mut requests).await;
        pending.push(response);
    }
    assert!(operation.await.unwrap().is_err());
    assert_eq!(*runtime.session_token.read().await, original);
    let status = runtime.get_authentication_status().await;
    assert_eq!(status.state, RuntimeAuthState::RetryPending);
    assert!(status.next_retry_time.is_some());
    assert!(runtime.renew_token_from_verify_hub().await.is_err());
    assert!(requests.try_recv().is_err());
    let mut fresh = RPCSessionToken::from_string(&original).unwrap();
    fresh.exp = Some(buckyos_get_unix_timestamp() + 600);
    *runtime.session_token.write().await = serde_json::to_string(&fresh).unwrap();
    runtime.authentication.write().await.next_retry_time = None;
    runtime.renew_token_from_verify_hub().await.unwrap();
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::RetryPending
    );
    let health = runtime.get_runtime_health_snapshot().await;
    assert_eq!(
        health
            .tasks
            .iter()
            .find(|task| task.task == RuntimeBackgroundTaskKind::RenewToken)
            .unwrap()
            .consecutive_failures,
        1
    );
    drop(pending);

    // The timeouts took longer than the recovery window; Verify Hub answers again.
    *runtime.session_token.write().await = original;
    elapse_backoff(&runtime).await;
    let operation = renew(&runtime);
    let (_, response) = next_refresh(&mut requests).await;
    let pair = refresh_test_pair("recovered", buckyos_get_unix_timestamp() + 600);
    response
        .send(Some(serde_json::json!({ "result": pair })))
        .unwrap();
    operation.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, pair.session_token);
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::Ready
    );
    server.abort();
}

#[tokio::test]
async fn refresh_denial_is_terminal_and_preserves_authorization_reason() {
    let _env = RefreshTestEnv::new();
    for reason in [
        DenyReason::CredentialState,
        DenyReason::AccountState,
        DenyReason::SourceRevoked,
        DenyReason::EntryUnavailable,
    ] {
        let (runtime, mut requests, server) = refresh_test_runtime().await;
        let runtime = Arc::new(runtime);
        let operation_runtime = runtime.clone();
        let operation =
            tokio::spawn(async move { operation_runtime.renew_token_from_verify_hub().await });
        let (_, response) = next_refresh(&mut requests).await;
        let denial = AccessDenial::new(reason).with_detail("refresh_session_invalidated");
        let error = denial.clone().into_rpc_error();
        let detail = error.detail().unwrap();
        response.send(Some(serde_json::json!({ "error": detail.message, "code": detail.code, "data": detail.data }))).unwrap();
        assert!(operation.await.unwrap().is_err());
        for _ in 0..4 {
            let error = runtime.renew_token_from_verify_hub().await.unwrap_err();
            assert_eq!(AccessDenial::from_rpc_error(&error), Some(denial.clone()));
        }
        assert!(requests.try_recv().is_err());
        assert_eq!(
            runtime.get_authentication_status().await.state,
            RuntimeAuthState::ReauthorizationRequired
        );
        assert!(runtime.get_session_token().await.is_empty());
        assert!(
            !runtime
                .should_run_background_task(RuntimeBackgroundTaskKind::RenewToken, u64::MAX)
                .await
        );
        server.abort();
    }
}

/// A service of node `ood1` whose session and refresh token ran out while
/// the machine slept. Returns the device's public key beside it.
async fn expired_device_runtime(
    runtime_type: BuckyOSRuntimeType,
) -> (
    BuckyOSRuntime,
    DecodingKey,
    tokio::sync::mpsc::UnboundedReceiver<RefreshRequest>,
    tokio::task::JoinHandle<()>,
) {
    let (port, requests, server) = refresh_test_server().await;
    let (private_pem, public_jwk) = generate_ed25519_key_pair();
    let jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(public_jwk.clone()).unwrap();
    let mut runtime = BuckyOSRuntime::new("scheduler", None, runtime_type);
    runtime.node_gateway_port = port;
    runtime.device_config = Some(DeviceDocument::new(
        "ood1",
        public_jwk["x"].as_str().unwrap().to_string(),
    ));
    runtime.device_private_key = Some(EncodingKey::from_ed_pem(private_pem.as_bytes()).unwrap());
    let client = SystemConfigClient::new(
        Some(&format!("http://127.0.0.1:{port}/kapi/system_config")),
        None,
    );
    assert!(runtime.system_config_client.set(Arc::new(client)).is_ok());
    let expired = token_pair_for(
        &runtime.get_auth_target().unwrap(),
        "ood1",
        "slept",
        buckyos_get_unix_timestamp() - 24 * 3600,
    );
    *runtime.session_token.write().await = expired.session_token;
    *runtime.refresh_token.write().await = expired.refresh_token;
    (
        runtime,
        DecodingKey::from_jwk(&jwk).unwrap(),
        requests,
        server,
    )
}

/// The next request to verify-hub. System-config refuses the expired
/// session on the way, as the real one does.
async fn next_login(
    requests: &mut tokio::sync::mpsc::UnboundedReceiver<RefreshRequest>,
) -> RefreshRequest {
    loop {
        let (request, response) = next_refresh(requests).await;
        if request["method"] != "sys_config_get" {
            return (request, response);
        }
        assert_eq!(request["sys"][1], "");
        response
            .send(Some(serde_json::json!({ "error": "JWT decode header error" })))
            .unwrap();
    }
}

fn rejected(reason: DenyReason, detail: &str) -> Option<Value> {
    let error = AccessDenial::new(reason)
        .with_detail(detail)
        .into_rpc_error();
    let detail = error.detail().unwrap();
    Some(serde_json::json!({ "error": detail.message, "code": detail.code, "data": detail.data }))
}

fn renew(
    runtime: &Arc<BuckyOSRuntime>,
) -> tokio::task::JoinHandle<Result<()>> {
    let runtime = runtime.clone();
    tokio::spawn(async move { runtime.renew_token_from_verify_hub().await })
}

async fn elapse_backoff(runtime: &BuckyOSRuntime) {
    runtime.authentication.write().await.next_retry_time = None;
    for status in runtime.background_task_status.write().await.values_mut() {
        status.next_retry_time = None;
    }
}

#[tokio::test]
async fn a_service_of_this_node_logs_in_again_when_its_refresh_token_is_over() {
    let _env = RefreshTestEnv::new();
    for runtime_type in [
        BuckyOSRuntimeType::Kernel,
        BuckyOSRuntimeType::KernelService,
        BuckyOSRuntimeType::FrameService,
    ] {
        for detail in [
            "refresh_token_expired",
            "refresh_token_invalid",
            "refresh_token_reused",
            "refresh_session_invalidated",
        ] {
            let (runtime, device_key, mut requests, server) =
                expired_device_runtime(runtime_type.clone()).await;
            let runtime = Arc::new(runtime);
            let expired = runtime.refresh_token.read().await.clone();
            let operation = renew(&runtime);
            let (request, response) = next_login(&mut requests).await;
            assert_eq!(request["method"], "refresh_token");
            assert_eq!(request["params"]["refresh_token"], expired);
            response
                .send(rejected(DenyReason::CredentialState, detail))
                .unwrap();

            let (request, response) = next_login(&mut requests).await;
            assert_eq!(request["method"], "login_by_jwt");
            let target = runtime.get_auth_target().unwrap();
            let params = serde_json::from_value::<LoginByJwtParams>(serde_json::json!({
                "target": request["params"]["target"]
            }));
            assert_eq!(params.unwrap().target, target);
            let mut assertion =
                RPCSessionToken::from_string(request["params"]["jwt"].as_str().unwrap())
                    .unwrap();
            assertion.verify_by_key(&device_key).unwrap();
            assert_eq!(assertion.iss.as_deref(), Some("ood1"));
            assert_eq!(assertion.sub.as_deref(), Some("ood1"));
            assert_eq!(assertion.appid.as_deref(), Some("scheduler"));
            let pair =
                token_pair_for(&target, "ood1", "new", buckyos_get_unix_timestamp() + 900);
            response
                .send(Some(serde_json::json!({ "result": pair })))
                .unwrap();

            operation.await.unwrap().unwrap();
            assert_eq!(
                runtime.get_authentication_status().await.state,
                RuntimeAuthState::Ready
            );
            assert_eq!(runtime.get_session_token().await, pair.session_token);
            assert_eq!(*runtime.refresh_token.read().await, pair.refresh_token);
            let client = runtime.get_system_config_client().await.unwrap();
            assert_eq!(
                client.get_session_token().await.as_deref(),
                Some(pair.session_token.as_str())
            );
            server.abort();
        }
    }
}

#[tokio::test]
async fn a_refused_device_login_backs_off_and_recovers() {
    let _env = RefreshTestEnv::new();
    let (runtime, _, mut requests, server) =
        expired_device_runtime(BuckyOSRuntimeType::Kernel).await;
    let runtime = Arc::new(runtime);
    let operation = renew(&runtime);
    let (_, response) = next_login(&mut requests).await;
    response
        .send(rejected(DenyReason::CredentialState, "refresh_token_expired"))
        .unwrap();
    let (_, response) = next_login(&mut requests).await;
    response
        .send(rejected(DenyReason::CredentialState, "login_assertion_invalid"))
        .unwrap();
    assert!(operation.await.unwrap().is_err());
    let status = runtime.get_authentication_status().await;
    assert_eq!(status.state, RuntimeAuthState::ReauthorizationRequired);
    assert_eq!(
        status.denial.as_ref().unwrap().detail.as_deref(),
        Some("login_assertion_invalid")
    );
    let retry_at = status.next_retry_time.unwrap();
    assert!(runtime.get_session_token().await.is_empty());
    assert!(runtime.get_system_config_client().await.is_err());
    for _ in 0..4 {
        assert!(runtime.renew_token_from_verify_hub().await.is_err());
    }
    assert!(requests.try_recv().is_err(), "backed off");
    let now = buckyos_get_unix_timestamp();
    for (at, due) in [(now, false), (retry_at, true)] {
        assert_eq!(
            runtime
                .should_run_background_task(RuntimeBackgroundTaskKind::RenewToken, at)
                .await,
            due
        );
    }

    // Still unreachable the next time, then accepted: only logins, the
    // dead refresh token is not shown again.
    for attempt in 0..2 {
        elapse_backoff(&runtime).await;
        let operation = renew(&runtime);
        let (request, response) = next_login(&mut requests).await;
        assert_eq!(request["method"], "login_by_jwt");
        if attempt == 0 {
            response.send(None).unwrap();
            for _ in 0..2 {
                let (request, response) = next_login(&mut requests).await;
                assert_eq!(request["method"], "login_by_jwt");
                response.send(None).unwrap();
            }
            assert!(operation.await.unwrap().is_err());
            let status = runtime.get_authentication_status().await;
            assert_eq!(status.state, RuntimeAuthState::RetryPending);
            assert!(status.next_retry_time.unwrap() > retry_at);
        } else {
            let pair = token_pair_for(
                &runtime.get_auth_target().unwrap(),
                "ood1",
                "new",
                buckyos_get_unix_timestamp() + 900,
            );
            response
                .send(Some(serde_json::json!({ "result": pair })))
                .unwrap();
            operation.await.unwrap().unwrap();
            assert_eq!(runtime.get_session_token().await, pair.session_token);
        }
    }
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::Ready
    );
    assert!(
        runtime
            .should_run_background_task(
                RuntimeBackgroundTaskKind::RenewToken,
                buckyos_get_unix_timestamp()
            )
            .await
    );
    server.abort();
}

#[tokio::test]
async fn a_session_that_expired_in_sleep_is_refreshed_without_service_discovery() {
    let _env = RefreshTestEnv::new();
    let (runtime, _, mut requests, server) =
        expired_device_runtime(BuckyOSRuntimeType::KernelService).await;
    let runtime = Arc::new(runtime);
    let operation = renew(&runtime);
    let (request, response) = next_login(&mut requests).await;
    assert_eq!(request["method"], "refresh_token");
    let pair = token_pair_for(
        &runtime.get_auth_target().unwrap(),
        "ood1",
        "new",
        buckyos_get_unix_timestamp() + 900,
    );
    response
        .send(Some(serde_json::json!({ "result": pair })))
        .unwrap();
    operation.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, pair.session_token);
    server.abort();
}

/// A pair as Verify Hub issues it: the refresh token outlives the session by days.
fn full_session_pair(generation: &str, session_expires: u64) -> TokenPair {
    let target = AuthTarget::app("notes.example.com@alice".parse().unwrap());
    let session = token_pair_for(&target, "alice", generation, session_expires);
    let refresh = token_pair_for(
        &target,
        "alice",
        generation,
        session_expires + REFRESH_TOKEN_EXPIRE_SECONDS,
    );
    TokenPair {
        session_token: session.session_token,
        refresh_token: refresh.refresh_token,
    }
}

#[test]
fn background_renewal_starts_a_third_ahead_and_spreads_by_jti() {
    let now = buckyos_get_unix_timestamp();
    let third = SESSION_TOKEN_EXPIRE_SECONDS / 3;
    let margins = (0..32)
        .map(|n| {
            let pair = full_session_pair(&n.to_string(), now + SESSION_TOKEN_EXPIRE_SECONDS);
            early_renewal_margin(&pair.session_token, &pair.refresh_token)
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert!(margins
        .iter()
        .all(|margin| (third..third + SESSION_TOKEN_EXPIRE_SECONDS / 6).contains(margin)));
    assert!(margins.len() > 16, "services that signed in together renew apart");
    // A family capped at its session's end cannot be extended by renewing early.
    let capped = refresh_test_pair("capped", now + SESSION_TOKEN_EXPIRE_SECONDS);
    assert_eq!(
        early_renewal_margin(&capped.session_token, &capped.refresh_token),
        RENEW_MARGIN_SECS
    );
}

#[tokio::test]
async fn a_failed_early_renewal_keeps_the_session_and_only_defers_the_next_try() {
    let _env = RefreshTestEnv::new();
    let (mut runtime, mut requests, server) = refresh_test_runtime().await;
    let now = buckyos_get_unix_timestamp();
    runtime
        .replace_token_pair(full_session_pair("fresh", now + SESSION_TOKEN_EXPIRE_SECONDS))
        .await
        .unwrap();
    runtime.renew_token_early().await.unwrap();
    assert!(requests.try_recv().is_err(), "not due a full session ahead");

    let current = full_session_pair("current", now + SESSION_TOKEN_EXPIRE_SECONDS / 4);
    runtime.replace_token_pair(current.clone()).await.unwrap();
    let runtime = Arc::new(runtime);
    let early_runtime = runtime.clone();
    let early = tokio::spawn(async move { early_runtime.renew_token_early().await });
    for _ in 0..3 {
        let (request, response) = next_refresh(&mut requests).await;
        assert_eq!(request["params"]["refresh_token"], current.refresh_token);
        response.send(None).unwrap();
    }
    early.await.unwrap().unwrap();
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::Ready
    );
    assert!(
        !runtime
            .should_run_background_task(RuntimeBackgroundTaskKind::RenewToken, now)
            .await
    );
    runtime.renew_token_from_verify_hub().await.unwrap();
    assert_eq!(runtime.get_session_token().await, current.session_token);
    assert!(requests.try_recv().is_err());

    elapse_backoff(&runtime).await;
    let early_runtime = runtime.clone();
    let early = tokio::spawn(async move { early_runtime.renew_token_early().await });
    let (request, response) = next_refresh(&mut requests).await;
    assert_eq!(request["params"]["refresh_token"], current.refresh_token);
    let renewed = full_session_pair("renewed", now + SESSION_TOKEN_EXPIRE_SECONDS);
    response
        .send(Some(serde_json::json!({ "result": renewed })))
        .unwrap();
    early.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, renewed.session_token);
    assert!(
        runtime
            .should_run_background_task(RuntimeBackgroundTaskKind::RenewToken, now)
            .await
    );
    server.abort();
}

#[tokio::test]
async fn a_call_with_a_session_that_ran_out_renews_it_first() {
    let _env = RefreshTestEnv::new();
    let (mut runtime, mut requests, server) = refresh_test_runtime().await;
    let ran_out = refresh_test_pair("ran-out", buckyos_get_unix_timestamp() + 5);
    runtime.replace_token_pair(ran_out.clone()).await.unwrap();
    let runtime = Arc::new(runtime);
    let call_runtime = runtime.clone();
    let call = tokio::spawn(async move { call_runtime.get_session_token().await });
    let (request, response) = next_refresh(&mut requests).await;
    assert_eq!(request["method"], "refresh_token");
    assert_eq!(request["params"]["refresh_token"], ran_out.refresh_token);
    let pair = refresh_test_pair("renewed", buckyos_get_unix_timestamp() + 600);
    response
        .send(Some(serde_json::json!({ "result": pair })))
        .unwrap();
    assert_eq!(call.await.unwrap(), pair.session_token);
    server.abort();
}

#[tokio::test]
async fn the_device_key_is_read_for_a_login_and_not_kept() {
    let _env = RefreshTestEnv::new();
    let (mut runtime, device_key, _requests, server) =
        expired_device_runtime(BuckyOSRuntimeType::KernelService).await;
    runtime.device_private_key = None;
    let device_did = runtime.device_config.as_ref().unwrap().id.clone();
    let root = std::env::temp_dir().join(format!("buckyos-device-key-{}", uuid::Uuid::new_v4()));
    let previous =
        crate::tests::set_env_var("BUCKYOS_SECURITY_ROOT", &root.to_string_lossy());
    let missing = runtime.create_local_login_jwt().await;
    let (other_pem, other_jwk) = generate_ed25519_key_pair();
    let path = crate::device_identity_paths(&device_did)
        .unwrap()
        .authentication_private_key;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, other_pem).unwrap();
    let signed = runtime.create_local_login_jwt().await;
    crate::tests::restore_env_var("BUCKYOS_SECURITY_ROOT", previous);
    std::fs::remove_dir_all(root).unwrap();

    assert!(matches!(missing, Err(RPCErrors::InvalidToken(_))));
    let mut assertion = RPCSessionToken::from_string(&signed.unwrap().0).unwrap();
    assert!(assertion.verify_by_key(&device_key).is_err());
    let other: jsonwebtoken::jwk::Jwk = serde_json::from_value(other_jwk).unwrap();
    assertion
        .verify_by_key(&DecodingKey::from_jwk(&other).unwrap())
        .unwrap();
    assert!(runtime.device_private_key.is_none());
    server.abort();
}

#[tokio::test]
async fn an_unreachable_gateway_is_not_an_unknown_refresh() {
    let _env = RefreshTestEnv::new();
    let (mut runtime, mut requests, server) = refresh_test_runtime().await;
    let gateway_port = runtime.node_gateway_port;
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    runtime.node_gateway_port = closed.local_addr().unwrap().port();
    drop(closed);
    assert!(runtime.renew_token_from_verify_hub().await.is_err());
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::RetryPending
    );
    assert!(runtime.pending_refresh.lock().unwrap().is_none());

    runtime.node_gateway_port = gateway_port;
    elapse_backoff(&runtime).await;
    let runtime = Arc::new(runtime);
    let operation = renew(&runtime);
    let (request, response) = next_refresh(&mut requests).await;
    assert_eq!(request["method"], "refresh_token");
    let pair = refresh_test_pair("new", buckyos_get_unix_timestamp() + 600);
    response
        .send(Some(serde_json::json!({ "result": pair })))
        .unwrap();
    operation.await.unwrap().unwrap();
    assert_eq!(runtime.get_session_token().await, pair.session_token);
    server.abort();
}

#[test]
fn a_gateway_failure_is_retried_and_a_refusal_is_not() {
    for (status, class) in [
        (502, RuntimeErrorClass::Retryable),
        (503, RuntimeErrorClass::Retryable),
        (504, RuntimeErrorClass::Retryable),
        (401, RuntimeErrorClass::NonRetryable),
        (403, RuntimeErrorClass::NonRetryable),
    ] {
        let error = RPCErrors::Detailed(RPCErrorDetail::new(
            "http_error",
            "rpc call error",
            Some(serde_json::json!({ "status": status })),
        ));
        assert_eq!(BuckyOSRuntime::classify_error(&error), class, "{status}");
    }
}

#[tokio::test]
async fn missing_refresh_marks_auth_unavailable_without_reusing_login_assertion() {
    let mut runtime = BuckyOSRuntime::new(
        "notes.example.com",
        Some("alice".into()),
        BuckyOSRuntimeType::AppService,
    );
    let pair = refresh_test_pair("expired", buckyos_get_unix_timestamp() - 1);
    *runtime.session_token.write().await = pair.session_token;
    assert!(matches!(
        runtime.renew_token_from_verify_hub().await,
        Err(RPCErrors::InvalidToken(_))
    ));
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::Unavailable
    );
    let pair = refresh_test_pair("authorized-new-login", buckyos_get_unix_timestamp() + 600);
    runtime.replace_token_pair(pair.clone()).await.unwrap();
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::Ready
    );
    assert_eq!(runtime.get_session_token().await, pair.session_token);
}

#[tokio::test]
async fn appclient_session_login_bootstraps_identity_from_token() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    for (target, supplied_zone) in [
        (AuthTarget::app("notes.example.com@alice".parse().unwrap()), true),
        (AuthTarget::system("control-panel".parse().unwrap()), true),
        (AuthTarget::app("notes.example.com@alice".parse().unwrap()), false),
        (AuthTarget::system("control-panel".parse().unwrap()), false),
    ] {
        let (_, public_key) = generate_ed25519_key_pair();
        let zone_doc = ZoneDocument::new(
            DID::new("web", "review.invalid"),
            DID::new("web", "alice.invalid"),
            serde_json::from_value(public_key).unwrap(),
        );
        let zone_config = ZoneConfig::from_zone_document(&zone_doc, None).unwrap();
        let response_config = serde_json::to_string(&zone_config).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gateway_port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut request_line = String::new();
            stream.read_line(&mut request_line).await.unwrap();
            assert!(request_line.starts_with("POST /kapi/system_config "));
            let mut content_length = None;
            loop {
                let mut line = String::new();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        content_length = Some(value.trim().parse::<usize>().unwrap());
                    }
                }
            }
            let mut body = vec![0; content_length.unwrap()];
            stream.read_exact(&mut body).await.unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            let response = serde_json::json!({
                "sys": [request["sys"][0]],
                "result": {"value": response_config, "version": 1},
            })
            .to_string();
            stream.write_all(format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.len(), response
            ).as_bytes()).await.unwrap();
            request
        });
        let session_token = appclient_session_token(&target, TokenUse::Session);
        let _lock = crate::tests::test_env_lock().lock().unwrap();
        let previous_gateway =
            crate::tests::set_env_var(BUCKYOS_HOST_GATEWAY_ENV, " localhost ");
        let mut runtime = {
            let previous_token =
                crate::tests::set_env_var(BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV, &session_token);
            let previous_zone = env::var("BUCKYOS_ZONE_CONFIG").ok();
            if supplied_zone {
                env::set_var("BUCKYOS_ZONE_CONFIG", serde_json::to_string(&zone_config).unwrap());
            } else {
                env::remove_var("BUCKYOS_ZONE_CONFIG");
            }
            let mut device_doc = DeviceDocument::new("ood1", "test-key".to_string());
            device_doc.device_type = "ood".to_string();
            let previous_device = env::var("BUCKYOS_THIS_DEVICE").ok();
            if supplied_zone {
                env::set_var("BUCKYOS_THIS_DEVICE", serde_json::to_string(&device_doc).unwrap());
            } else {
                env::remove_var("BUCKYOS_THIS_DEVICE");
            }
            let result = crate::init_buckyos_api_runtime(
                target.appid_claim(),
                None,
                BuckyOSRuntimeType::AppClient,
            )
            .await;
            crate::tests::restore_env_var(BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV, previous_token);
            crate::tests::restore_env_var("BUCKYOS_ZONE_CONFIG", previous_zone);
            crate::tests::restore_env_var("BUCKYOS_THIS_DEVICE", previous_device);
            result.unwrap()
        };
        runtime.node_gateway_port = gateway_port;
        assert_eq!(runtime.get_auth_target().unwrap(), target);
        assert!(runtime.get_authenticated_user_id().is_none());
        assert_eq!(runtime.is_ood(), supplied_zone);
        assert_eq!(runtime.zone_id.is_valid(), supplied_zone);
        assert!(runtime.system_config_client.get().is_none());

        let login = tokio::time::timeout(Duration::from_secs(5), runtime.login()).await;
        crate::tests::restore_env_var(BUCKYOS_HOST_GATEWAY_ENV, previous_gateway);
        if !matches!(&login, Ok(Ok(()))) {
            server.abort();
        }
        login.unwrap().unwrap();
        let request = tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(request["method"], "sys_config_get");
        assert_eq!(request["params"]["key"], "boot/config");
        assert_eq!(request["sys"][1], session_token);
        assert_eq!(runtime.get_auth_target().unwrap(), target);
        assert_eq!(runtime.zone_id, zone_doc.id);
        assert_eq!(runtime.zone_config.as_ref(), Some(&zone_config));
        assert_eq!(runtime.get_authenticated_user_id().as_deref(), Some("bob"));
        match &target {
            AuthTarget::App { .. } => {
                assert_eq!(runtime.app_owner_id.as_deref(), Some("alice"));
                assert_eq!(runtime.user_id.as_deref(), Some("alice"));
                assert_eq!(runtime.app_host_perfix, "notes.example.com-alice");
            }
            AuthTarget::System { .. } => assert!(runtime.app_owner_id.is_none()),
        }
        assert!(runtime.device_private_key.is_none());
        assert!(runtime.user_private_key.is_none());
    }
}

#[tokio::test]
async fn appclient_session_login_without_zone_requires_a_gateway_and_valid_identity() {
    let _env = RefreshTestEnv::new();
    let target = AuthTarget::app("notes.example.com@alice".parse().unwrap());
    let token = appclient_session_token(&target, TokenUse::Session);
    for (runtime_type, gateway, session_token) in [
        (BuckyOSRuntimeType::AppClient, None, token.as_str()),
        (BuckyOSRuntimeType::AppClient, Some(" "), token.as_str()),
        (BuckyOSRuntimeType::AppClient, Some("127.0.0.1"), ""),
        (BuckyOSRuntimeType::AppService, Some("127.0.0.1"), token.as_str()),
    ] {
        match gateway {
            Some(host) => env::set_var(BUCKYOS_HOST_GATEWAY_ENV, host),
            None => env::remove_var(BUCKYOS_HOST_GATEWAY_ENV),
        }
        let mut runtime = BuckyOSRuntime::new("notes.example.com", None, runtime_type);
        *runtime.session_token.write().await = session_token.to_string();
        let error = runtime.login_once().await.unwrap_err();
        assert!(error.to_string().contains("Zone id is not valid"), "{error}");
        assert!(runtime.system_config_client.get().is_none());
    }

    env::set_var(BUCKYOS_HOST_GATEWAY_ENV, "127.0.0.1");
    for (app_id, session_token, expected_error) in [
        ("other.example.com", token, "Session token is not valid"),
        (
            "notes.example.com",
            appclient_session_token(&target, TokenUse::Refresh),
            "token_use mismatch",
        ),
    ] {
        let mut runtime = BuckyOSRuntime::new(app_id, None, BuckyOSRuntimeType::AppClient);
        *runtime.session_token.write().await = session_token;
        let error = runtime.login_once().await.unwrap_err();
        assert!(error.to_string().contains(expected_error), "{error}");
        assert!(runtime.system_config_client.get().is_none());
        assert!(runtime.get_authenticated_user_id().is_none());
    }
}

#[tokio::test]
async fn appclient_session_login_rejects_identity_conflicts_and_refresh_tokens() {
    let target = AuthTarget::app("notes.example.com@alice".parse().unwrap());
    for (app_id, owner, token_use, expected_error) in [
        (
            "other.example.com",
            None,
            TokenUse::Session,
            "Session token is not valid",
        ),
        (
            "notes.example.com",
            Some("mallory"),
            TokenUse::Session,
            "owner_user_id",
        ),
        (
            "notes.example.com",
            None,
            TokenUse::Refresh,
            "token_use mismatch",
        ),
    ] {
        let mut runtime = BuckyOSRuntime::new(
            app_id,
            owner.map(str::to_string),
            BuckyOSRuntimeType::AppClient,
        );
        runtime.zone_id = DID::new("web", "review.invalid");
        *runtime.session_token.write().await = appclient_session_token(&target, token_use);
        let error = runtime.login().await.unwrap_err();
        assert!(error.to_string().contains(expected_error), "{error}");
        assert!(runtime.system_config_client.get().is_none());
        assert!(runtime.get_authenticated_user_id().is_none());
        assert_eq!(runtime.app_owner_id.as_deref(), owner);
    }
}

#[tokio::test]
async fn appclient_session_login_rejects_inconsistent_instance_claims() {
    let target = AuthTarget::app("notes.example.com@alice".parse().unwrap());
    let mut token =
        RPCSessionToken::from_string(&appclient_session_token(&target, TokenUse::Session))
            .unwrap();
    token
        .extra
        .insert("app_owner_user_id".into(), Value::String("mallory".into()));
    let mut runtime =
        BuckyOSRuntime::new("notes.example.com", None, BuckyOSRuntimeType::AppClient);
    runtime.zone_id = DID::new("web", "review.invalid");
    *runtime.session_token.write().await = serde_json::to_string(&token).unwrap();

    let error = runtime.login().await.unwrap_err();
    assert!(error
        .to_string()
        .contains("app_owner_user_id and app_instance_id claims do not match"));
    assert!(runtime.app_owner_id.is_none());
    assert!(runtime.system_config_client.get().is_none());
}

#[tokio::test]
async fn appclient_session_login_preserves_bound_target() {
    for (initial, replacement) in [
        (
            AuthTarget::app("notes.example.com@alice".parse().unwrap()),
            AuthTarget::app("notes.example.com@mallory".parse().unwrap()),
        ),
        (
            AuthTarget::system("control-panel".parse().unwrap()),
            AuthTarget::app("control-panel@alice".parse().unwrap()),
        ),
    ] {
        let mut runtime =
            BuckyOSRuntime::new(initial.appid_claim(), None, BuckyOSRuntimeType::AppClient);
        runtime.resolve_appclient_identity(&initial).unwrap();
        runtime.zone_id = DID::new("web", "review.invalid");
        *runtime.session_token.write().await =
            appclient_session_token(&replacement, TokenUse::Session);

        let error = runtime.login().await.unwrap_err();
        assert!(error.to_string().contains("does not match runtime target"));
        assert_eq!(runtime.get_auth_target().unwrap(), initial);
        assert!(runtime.system_config_client.get().is_none());
    }
    let mut runtime = BuckyOSRuntime::new(
        "control-panel",
        Some("alice".to_string()),
        BuckyOSRuntimeType::AppClient,
    );
    runtime.zone_id = DID::new("web", "review.invalid");
    *runtime.session_token.write().await = appclient_session_token(
        &AuthTarget::system("control-panel".parse().unwrap()),
        TokenUse::Session,
    );
    let error = runtime.login().await.unwrap_err();
    assert!(error
        .to_string()
        .contains("does not match runtime application owner"));
    assert_eq!(runtime.app_owner_id.as_deref(), Some("alice"));
    assert!(runtime.system_config_client.get().is_none());
}

#[tokio::test]
async fn service_instance_reports_use_canonical_runtime_identity() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    for (app_id, owner, runtime_type, expected_service_id) in [
        (
            "jarvis.buckyos.bns.did",
            Some("devtest"),
            BuckyOSRuntimeType::AppService,
            "jarvis.buckyos.bns.did@devtest",
        ),
        (
            "jarvis.buckyos.bns.did",
            Some("alice"),
            BuckyOSRuntimeType::AppService,
            "jarvis.buckyos.bns.did@alice",
        ),
        ("aicc", None, BuckyOSRuntimeType::FrameService, "aicc"),
        (
            "scheduler",
            None,
            BuckyOSRuntimeType::KernelService,
            "scheduler",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/kapi/system_config",
            listener.local_addr().unwrap()
        );
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut content_length = None;
            loop {
                let mut line = String::new();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        content_length = Some(value.trim().parse::<usize>().unwrap());
                    }
                }
            }
            let mut body = vec![0; content_length.unwrap()];
            stream.read_exact(&mut body).await.unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            let response = serde_json::json!({
                "sys": [request["sys"][0]],
                "result": 0,
            })
            .to_string();
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        response.len(), response
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            request
        });
        let mut runtime = BuckyOSRuntime::new(app_id, owner.map(str::to_string), runtime_type);
        if app_id == "scheduler" {
            runtime.set_service_healthy(false);
        }
        runtime.device_config = Some(DeviceDocument::new("ood1", "test-key".to_string()));
        *runtime.main_service_port.write().await = 10032;
        assert!(runtime
            .system_config_client
            .set(Arc::new(SystemConfigClient::new(Some(&url), None)))
            .is_ok());

        tokio::time::timeout(
            Duration::from_secs(5),
            runtime.update_service_instance_info(),
        )
        .await
        .unwrap()
        .unwrap();
        let request = tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(request["method"], "sys_config_set");
        assert_eq!(
            request["params"]["key"],
            format!("services/{expected_service_id}/instances/ood1")
        );
        let report: ServiceInstanceReportInfo =
            serde_json::from_str(request["params"]["value"].as_str().unwrap()).unwrap();
        assert_eq!(report.node_id, "ood1");
        assert_eq!(report.service_ports["www"], 10032);
        let expected_health = if app_id == "scheduler" {
            DeploymentHealth::Unhealthy
        } else {
            DeploymentHealth::Healthy
        };
        assert_eq!(report.health, expected_health);
        assert!(*runtime.last_update_service_info_time.read().await > 0);
    }
}

#[tokio::test]
async fn app_service_instance_report_requires_owner() {
    let mut runtime = BuckyOSRuntime::new(
        "jarvis.buckyos.bns.did",
        None,
        BuckyOSRuntimeType::AppService,
    );
    runtime.device_config = Some(DeviceDocument::new("ood1", "test-key".to_string()));

    let error = runtime.update_service_instance_info().await.unwrap_err();
    assert!(error.to_string().contains("owner_user_id is required"));
    assert!(runtime.system_config_client.get().is_none());
    assert_eq!(*runtime.last_update_service_info_time.read().await, 0);
}

#[test]
fn device_signed_login_subject_depends_on_runtime_type() {
    let kernel = BuckyOSRuntime::new("node-daemon", None, BuckyOSRuntimeType::Kernel);
    assert_eq!(kernel.device_signed_login_subject("ood1").unwrap(), "ood1");

    let app = BuckyOSRuntime::new(
        "demo-app",
        Some("alice".to_string()),
        BuckyOSRuntimeType::AppService,
    );
    assert_eq!(app.device_signed_login_subject("ood1").unwrap(), "alice");
}

#[tokio::test]
async fn reuses_shared_system_config_client_and_syncs_token() {
    let runtime = BuckyOSRuntime::new("system_config_test", None, BuckyOSRuntimeType::Kernel);

    {
        let mut session_token = runtime.session_token.write().await;
        *session_token = "token-a".to_string();
    }
    let client_a = runtime
        .get_system_config_client()
        .await
        .expect("get shared client");

    {
        let mut session_token = runtime.session_token.write().await;
        *session_token = "token-b".to_string();
    }
    let client_b = runtime
        .get_system_config_client()
        .await
        .expect("reuse shared client");

    assert!(Arc::ptr_eq(&client_a, &client_b));
    assert_eq!(
        client_b.get_session_token().await,
        Some("token-b".to_string())
    );
}

#[tokio::test]
async fn background_tasks_can_be_disabled_and_reenabled() {
    let runtime = BuckyOSRuntime::new("demo", None, BuckyOSRuntimeType::KernelService);
    let now = buckyos_get_unix_timestamp();

    assert!(
        runtime
            .should_run_background_task(
                RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo,
                now
            )
            .await
    );

    runtime
        .set_background_task_enabled(
            RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo,
            false,
        )
        .await;
    assert!(
        !runtime
            .should_run_background_task(
                RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo,
                now
            )
            .await
    );

    runtime
        .set_background_task_enabled(RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo, true)
        .await;
    assert!(
        runtime
            .should_run_background_task(
                RuntimeBackgroundTaskKind::UpdateServiceInstanceInfo,
                now
            )
            .await
    );
}

#[test]
fn classify_errors_for_retry_policy() {
    assert_eq!(
        BuckyOSRuntime::classify_error(&RPCErrors::ReasonError(
            "connection refused".to_string()
        )),
        RuntimeErrorClass::Retryable
    );
    assert_eq!(
        BuckyOSRuntime::classify_error(&RPCErrors::ParseRequestError(
            "bad payload".to_string()
        )),
        RuntimeErrorClass::NonRetryable
    );
    assert_eq!(
        BuckyOSRuntime::classify_error(&RPCErrors::ReasonError(
            "NotImplemented: demo".to_string()
        )),
        RuntimeErrorClass::NonRetryable
    );
    assert_eq!(
        BuckyOSRuntime::classify_error(&RPCErrors::S2sPermanentError(
            "invalid key".to_string()
        )),
        RuntimeErrorClass::NonRetryable
    );
    assert_eq!(
        BuckyOSRuntime::classify_error(&RPCErrors::S2sTransientError(
            "connection reset".to_string()
        )),
        RuntimeErrorClass::Retryable
    );
}

#[test]
fn unsupported_folder_apis_return_error_instead_of_panicking() {
    let runtime = BuckyOSRuntime::new("demo", None, BuckyOSRuntimeType::AppClient);
    let data_dir = runtime.get_data_folder();
    let cache_dir = runtime.get_cache_folder();
    let local_cache_dir = runtime.get_local_cache_folder();

    assert!(data_dir.is_err());
    assert!(cache_dir.is_err());
    assert!(local_cache_dir.is_err());
}

#[test]
fn container_gateway_host_prefers_ipv4_literals() {
    assert_eq!(
        resolve_container_gateway_host(Some("127.0.0.1")),
        "127.0.0.1"
    );
    assert_eq!(
        resolve_container_gateway_host(Some("localhost")),
        "127.0.0.1"
    );
}

#[tokio::test]
async fn appclient_service_urls_use_explicit_gateway_or_zone() {
    let _lock = crate::tests::test_env_lock().lock().unwrap();
    for (configured_host, expected_host) in [
        (None, None),
        (Some(""), None),
        (Some(" \t "), None),
        (Some(" 192.0.2.20 "), Some("192.0.2.20")),
        (Some("localhost"), Some("127.0.0.1")),
    ] {
        let previous_gateway = env::var(BUCKYOS_HOST_GATEWAY_ENV).ok();
        match configured_host {
            Some(host) => env::set_var(BUCKYOS_HOST_GATEWAY_ENV, host),
            None => env::remove_var(BUCKYOS_HOST_GATEWAY_ENV),
        }
        for device_type in [None, Some("ood"), Some("node")] {
            for https_only in [false, true] {
                for gateway_port in [DEFAULT_NODE_GATEWAY_PORT, 43180] {
                    let mut runtime = BuckyOSRuntime::new(
                        "notes.example.com",
                        Some("alice".to_string()),
                        BuckyOSRuntimeType::AppClient,
                    );
                    runtime.zone_id = DID::new("web", "review.invalid");
                    runtime.force_https = https_only;
                    runtime.node_gateway_port = gateway_port;
                    runtime.device_config = device_type.map(|device_type| {
                        let mut device_doc =
                            DeviceDocument::new("node1", "test-key".to_string());
                        device_doc.device_type = device_type.to_string();
                        device_doc
                    });
                    assert_eq!(
                        runtime.resolve_local_service_host(),
                        expected_host.unwrap_or("127.0.0.1")
                    );
                    for service_name in ["system_config", "aicc", "verify-hub", NFS_SERVER_SERVICE_NAME] {
                        let expected_url = match expected_host {
                            Some(host) => format!(
                                "http://{}:{}/kapi/{}",
                                host, gateway_port, service_name
                            ),
                            None => format!(
                                "{}://review.invalid/kapi/{}",
                                if https_only { "https" } else { "http" },
                                service_name
                            ),
                        };
                        assert_eq!(
                            runtime
                                .get_zone_service_url(service_name, https_only)
                                .await
                                .unwrap(),
                            expected_url,
                            "gateway={configured_host:?}, device={device_type:?}"
                        );
                        if service_name == "system_config" {
                            assert_eq!(runtime.get_system_config_url(), expected_url);
                        }
                    }
                }
            }
        }
        crate::tests::restore_env_var(BUCKYOS_HOST_GATEWAY_ENV, previous_gateway);
    }
}

#[tokio::test]
async fn an_appclient_on_a_node_of_its_zone_uses_the_nodes_gateway() {
    let _lock = crate::tests::test_env_lock().lock().unwrap();
    let root = std::env::temp_dir().join(format!("buckyos-node-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("etc")).unwrap();
    let home = root.join("dev");
    std::fs::create_dir_all(&home).unwrap();
    let previous_home = crate::tests::set_env_var("BUCKYOS_DEV_HOME", &home.to_string_lossy());
    let previous_gateway = env::var(BUCKYOS_HOST_GATEWAY_ENV).ok();
    env::remove_var(BUCKYOS_HOST_GATEWAY_ENV);

    let zone = DID::new("web", "alice.example");
    let (_, owner_jwk) = generate_ed25519_key_pair();
    let identity = crate::LocalNodeIdentityConfig::new(
        zone.clone(),
        DID::new("bns", "alice"),
        serde_json::from_value(owner_jwk).unwrap(),
        "ood1".into(),
        DID::new("web", "ood1.alice.example"),
        1,
    );
    let mut urls = Vec::new();
    for activated in [false, true] {
        if activated {
            std::fs::write(
                root.join("etc/node_identity.json"),
                serde_json::to_vec(&identity).unwrap(),
            )
            .unwrap();
        }
        for runtime_zone in [zone.clone(), DID::new("web", "bob.example")] {
            for gateway in [None, Some("192.0.2.20")] {
                let mut runtime = BuckyOSRuntime::new(
                    "notes.example.com",
                    Some("alice".into()),
                    BuckyOSRuntimeType::AppClient,
                );
                runtime.buckyos_root_dir = root.clone();
                runtime.fill_by_load_config().await.unwrap();
                runtime.zone_id = runtime_zone.clone();
                if let Some(gateway) = gateway {
                    env::set_var(BUCKYOS_HOST_GATEWAY_ENV, gateway);
                }
                urls.push((
                    runtime.get_system_config_url(),
                    runtime.get_zone_service_url("aicc", true).await.unwrap(),
                    runtime.named_store_base_url(),
                ));
                env::remove_var(BUCKYOS_HOST_GATEWAY_ENV);
            }
        }
    }
    crate::tests::restore_env_var(BUCKYOS_HOST_GATEWAY_ENV, previous_gateway);
    crate::tests::restore_env_var("BUCKYOS_DEV_HOME", previous_home);
    std::fs::remove_dir_all(root).unwrap();

    let origins = [
        "https://alice.example",
        "http://192.0.2.20:3180",
        "https://bob.example",
        "http://192.0.2.20:3180",
        "http://127.0.0.1:3180",
        "http://192.0.2.20:3180",
        "https://bob.example",
        "http://192.0.2.20:3180",
    ];
    for (urls, origin) in urls.into_iter().zip(origins) {
        assert_eq!(
            urls,
            (
                format!("{origin}/kapi/system_config"),
                format!("{origin}/kapi/aicc"),
                origin.to_string()
            )
        );
    }
}

#[test]
fn service_runtime_system_config_routes_are_unchanged() {
    let _lock = crate::tests::test_env_lock().lock().unwrap();
    let previous_gateway = crate::tests::set_env_var(BUCKYOS_HOST_GATEWAY_ENV, "192.0.2.20");
    for runtime_type in [
        BuckyOSRuntimeType::AppService,
        BuckyOSRuntimeType::FrameService,
        BuckyOSRuntimeType::Kernel,
        BuckyOSRuntimeType::KernelService,
    ] {
        for device_type in ["ood", "node"] {
            let mut runtime = BuckyOSRuntime::new("demo", None, runtime_type.clone());
            let mut device_doc = DeviceDocument::new("node1", "test-key".to_string());
            device_doc.device_type = device_type.to_string();
            runtime.device_config = Some(device_doc);
            let expected_url = match runtime_type {
                BuckyOSRuntimeType::AppService | BuckyOSRuntimeType::FrameService => {
                    "http://192.0.2.20:3180/kapi/system_config"
                }
                _ if device_type == "ood" => "http://127.0.0.1:3200/kapi/system_config",
                _ => "http://127.0.0.1:3180/kapi/system_config",
            };
            assert_eq!(runtime.get_system_config_url(), expected_url);
        }
    }
    crate::tests::restore_env_var(BUCKYOS_HOST_GATEWAY_ENV, previous_gateway);
}

#[test]
fn app_service_uses_node_gateway_for_verify_hub_before_zone_bootstrap() {
    let app = BuckyOSRuntime::new(
        "jarvis.buckyos.bns.did",
        Some("devtest".to_string()),
        BuckyOSRuntimeType::AppService,
    );
    let expected_url = format!(
        "http://{}:{}/kapi/verify-hub",
        app.resolve_local_service_host(),
        DEFAULT_NODE_GATEWAY_PORT
    );
    assert_eq!(app.gateway_verify_hub_url(), expected_url);
}

#[test]
fn kevent_daemon_endpoint_prefers_explicit_deployment_value() {
    assert_eq!(
        resolve_kevent_daemon_endpoint(Some(" host.docker.internal:43183 "), "127.0.0.1"),
        "host.docker.internal:43183"
    );
    assert_eq!(
        resolve_kevent_daemon_endpoint(Some("  "), "127.0.0.1"),
        "127.0.0.1:3183"
    );
}

#[tokio::test]
async fn session_tokens_of_another_zone_are_refused() {
    let (private_pem, public_jwk) = generate_ed25519_key_pair();
    let key = EncodingKey::from_ed_pem(private_pem.as_bytes()).unwrap();
    let jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(public_jwk).unwrap();
    let mut runtime =
        BuckyOSRuntime::new("msg-center", None, BuckyOSRuntimeType::KernelService);
    runtime.zone_id = DID::new("web", "alice.example");
    runtime
        .set_trust_key(VERIFY_HUB_TOKEN_ISSUER, &DecodingKey::from_jwk(&jwk).unwrap())
        .await
        .unwrap();
    let target = AuthTarget::system("msg-center".parse().unwrap());
    let token = |zone: Option<&str>| {
        let (_, mut token) =
            RPCSessionToken::generate_jwt_token("bob", "msg-center", None, &key).unwrap();
        token.iss = Some(VERIFY_HUB_TOKEN_ISSUER.to_string());
        token
            .extra
            .insert("principal_kind".into(), Value::String("user".into()));
        crate::bind_token_target(&mut token, &target, TokenUse::Session).unwrap();
        if let Some(zone) = zone {
            crate::bind_token_zone(&mut token, zone);
        }
        token
            .generate_jwt(Some(VERIFY_HUB_TOKEN_ISSUER.to_string()), &key)
            .unwrap()
    };
    for zone in [None, Some("did:web:alice.example"), Some("did:web:ALICE.example")] {
        assert!(runtime.verify_trusted_session_token(&token(zone)).await.is_ok(), "{zone:?}");
    }
    assert!(matches!(
        runtime
            .verify_trusted_session_token(&token(Some("did:web:charlie.example")))
            .await,
        Err(RPCErrors::InvalidToken(_))
    ));
}
