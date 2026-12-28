use super::*;

use directory::UserDoc;
use family_store::REFRESH_GRACE_SECONDS;
use federation::pkce_s256;
use serde_json::json;
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

fn system_target(service_id: &str) -> AuthTarget {
    AuthTarget::system(service_id.parse().unwrap())
}

fn app_target(app_instance_id: &str) -> AuthTarget {
    AuthTarget::app(app_instance_id.parse().unwrap())
}

// ─── an in-memory Zone ────────────────────────────────────────────────

#[derive(Default)]
struct DirectoryData {
    zone_did: Option<DID>,
    zone_owner: Option<String>,
    users: HashMap<String, UserSettings>,
    docs: HashMap<String, UserDoc>,
    user_keys: HashMap<String, jsonwebtoken::jwk::Jwk>,
    invites: HashMap<String, ExclusiveInvite>,
    sso: SsoSettings,
    apps: HashSet<(String, String)>,
    app_logins: HashSet<String>,
    oauth_bindings: HashMap<(String, String), String>,
    resource_grants: HashSet<(String,String,String)>,
    removed_devices: HashSet<String>,
    native_bindings: HashMap<String, String>,
}

struct MemoryDirectory(std::sync::Mutex<DirectoryData>);

impl MemoryDirectory {
    fn new(zone_did: &str) -> Arc<Self> {
        Arc::new(Self(std::sync::Mutex::new(DirectoryData {
            zone_did: Some(DID::from_str(zone_did).unwrap()),
            ..Default::default()
        })))
    }

    fn data(&self) -> std::sync::MutexGuard<'_, DirectoryData> {
        self.0.lock().unwrap()
    }

    /// `password: None` is an account without a password (exclusive invite).
    fn add_user(&self, user_id: &str, user_type: UserType, password: Option<&str>) {
        self.data().users.insert(
            user_id.to_string(),
            UserSettings {
                user_id: user_id.to_string(),
                user_type,
                password: password.unwrap_or_default().to_string(),
                state: UserState::Active,
                res_pool_id: "default".to_string(),
                is_local: true,
                allow_password_change: None,
                allow_contact_edit: None,
                groups: Vec::new(),
                password_state: if password.is_some() {
                    PasswordState::Set
                } else {
                    PasswordState::Unset
                },
            },
        );
    }

    fn update_user(&self, user_id: &str, update: impl FnOnce(&mut UserSettings)) {
        update(self.data().users.get_mut(user_id).unwrap());
    }

    fn set_doc(&self, user_id: &str, did: &str, default_zone: Option<&str>) {
        self.data().docs.insert(
            user_id.to_string(),
            UserDoc {
                did: DID::from_str(did).unwrap(),
                default_zone: default_zone.map(|zone| DID::from_str(zone).unwrap()),
            },
        );
    }

    fn put_invite(&self, invite: ExclusiveInvite) {
        self.data().invites.insert(invite.invite_id.clone(), invite);
    }

    fn update_invite(&self, invite_id: &str, update: impl FnOnce(&mut ExclusiveInvite)) {
        update(self.data().invites.get_mut(invite_id).unwrap());
    }

    fn allow_app(&self, user_id: &str, app_instance_id: &str) {
        self.data()
            .apps
            .insert((user_id.to_string(), app_instance_id.to_string()));
    }

    /// `services/control_panel/native_login_bindings/<did>` → `user_id`; `None` removes it.
    fn bind_did(&self, did: &str, user_id: Option<&str>) {
        match user_id {
            Some(user_id) => self.data().native_bindings.insert(did.to_string(), user_id.to_string()),
            None => self.data().native_bindings.remove(did),
        };
    }

    fn set_app_login(&self, app_instance_id: &str, enabled: bool) {
        if enabled {
            self.data().app_logins.insert(app_instance_id.to_string());
        } else {
            self.data().app_logins.remove(app_instance_id);
        }
    }
}

#[async_trait]
impl ZoneDirectory for MemoryDirectory {
    async fn zone_did(&self) -> Result<DID> {
        Ok(self.data().zone_did.clone().unwrap())
    }

    async fn user_settings(&self, user_id: &str) -> Result<Option<UserSettings>> {
        Ok(self.data().users.get(user_id).cloned())
    }

    async fn user_doc(&self, user_id: &str) -> Result<Option<UserDoc>> {
        Ok(self.data().docs.get(user_id).cloned())
    }

    async fn user_auth_key(&self, user_id: &str) -> Result<Option<DecodingKey>> {
        Ok(self
            .data()
            .user_keys
            .get(user_id)
            .map(|jwk| DecodingKey::from_jwk(jwk).unwrap()))
    }

    async fn zone_owner_user_id(&self) -> Result<Option<String>> {
        Ok(self.data().zone_owner.clone())
    }

    async fn list_users(&self) -> Result<Vec<String>> {
        Ok(self.data().users.keys().cloned().collect())
    }

    async fn native_login_binding(&self, did: &DID) -> Result<Option<String>> {
        Ok(self.data().native_bindings.get(&did.to_string()).cloned())
    }

    async fn device_registered(&self, device: &str) -> Result<bool> {
        Ok(!self.data().removed_devices.contains(device))
    }

    async fn exclusive_invite(&self, invite_id: &str) -> Result<Option<ExclusiveInvite>> {
        Ok(self.data().invites.get(invite_id).cloned())
    }

    async fn has_share_acceptance(&self,id:&str,did:&str,target:&AuthTarget)->Result<bool> {
        Ok(self.data().resource_grants.contains(&(id.into(),did.into(),target.canonical_key())))
    }

    async fn oauth_binding(&self, issuer: &str, sub: &str) -> Result<Option<String>> {
        Ok(self.data().oauth_bindings.get(&(issuer.into(), sub.into())).cloned())
    }

    async fn sso_settings(&self) -> Result<SsoSettings> {
        Ok(self.data().sso.clone())
    }

    async fn require_app_runtime(&self, id: &AppInstanceId) -> Result<()> {
        let key = (id.owner_user_id().to_string(), id.to_string());
        if !self.data().apps.contains(&key) {
            return Err(AccessDenial::new(DenyReason::EntryUnavailable).into_rpc_error());
        }
        Ok(())
    }

    async fn app_availability(
        &self,
        user_id: &str,
        app_instance_id: &AppInstanceId,
    ) -> Result<AppAvailabilityDecision> {
        let allowed = self
            .data()
            .apps
            .contains(&(user_id.to_string(), app_instance_id.to_string()));
        Ok(AppAvailabilityDecision {
            allowed,
            app_id: app_instance_id.app_id().clone(),
            app_instance_id: app_instance_id.clone(),
            owner_user_id: app_instance_id.owner_user_id().to_string(),
            availability_match: None,
            reason: if allowed { "test_allow" } else { "test_deny" }.to_string(),
        })
    }

    async fn app_login_available(
        &self,
        app_instance_id: &AppInstanceId,
    ) -> Result<std::result::Result<(), AccessDenial>> {
        Ok(if self.data().app_logins.contains(&app_instance_id.to_string()) {
            Ok(())
        } else {
            Err(AccessDenial::new(DenyReason::SourceRevoked).with_detail("app_login_disabled"))
        })
    }
}

struct UnreachableCanonical;

#[async_trait]
impl FederationPeer for UnreachableCanonical {
    async fn canonical_host(&self, did: &DID) -> Result<String> {
        Err(RPCErrors::ReasonError(format!(
            "no canonical zone for {}",
            did.to_string()
        )))
    }

    async fn exchange(
        &self,
        _canonical_host: &str,
        _use_http: bool,
        _request: ExchangeFederationCodeRequest,
    ) -> Result<ExchangeFederationCodeResult> {
        Err(RPCErrors::ReasonError("unreachable".to_string()))
    }
}

/// A canonical zone served in process: the exchange runs that hub's own handler.
struct InProcessCanonical {
    hosts: HashMap<String, String>,
    hub: VerifyHubServer,
    exchanges: std::sync::Mutex<Vec<(String, bool)>>,
}

#[async_trait]
impl FederationPeer for InProcessCanonical {
    async fn canonical_host(&self, did: &DID) -> Result<String> {
        self.hosts
            .get(&did.to_string())
            .cloned()
            .ok_or_else(|| RPCErrors::ReasonError("unresolvable".to_string()))
    }

    async fn exchange(
        &self,
        canonical_host: &str,
        use_http: bool,
        request: ExchangeFederationCodeRequest,
    ) -> Result<ExchangeFederationCodeResult> {
        self.exchanges
            .lock()
            .unwrap()
            .push((canonical_host.to_string(), use_http));
        self.hub.handle_exchange_federation_code(request).await
    }
}

fn hub_with(zone: Arc<MemoryDirectory>, peer: Arc<dyn FederationPeer>) -> VerifyHubServer {
    VerifyHubServer::new(FamilyStore::open_in_memory().unwrap(), zone, peer)
}

fn test_hub() -> (VerifyHubServer, Arc<MemoryDirectory>) {
    let zone = MemoryDirectory::new("did:bns:testzone");
    (hub_with(zone.clone(), Arc::new(UnreachableCanonical)), zone)
}

fn test_server() -> VerifyHubServer {
    test_hub().0
}

/// Helper function to setup test environment
/// Initializes trust keys for verify-hub and root
async fn setup_test_environment() -> EncodingKey {
    let test_jwk = json!({
        "kty": "OKP",
        "crv": "Ed25519",
        "x": "gubVIszw-u_d5PVTh-oc8CKAhM9C-ne5G_yUK5BDaXc",
    });
    let public_key_jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(test_jwk).unwrap();
    let test_pk = DecodingKey::from_jwk(&public_key_jwk).unwrap();

    // Cache trust keys for verify-hub and root
    cache_trustkey("verify-hub", test_pk.clone(), TrustedIssuerKind::VerifyHub).await;
    cache_trustkey("root", test_pk.clone(), TrustedIssuerKind::Root).await;
    cache_trustkey("ood1", test_pk, TrustedIssuerKind::Device).await;

    let test_owner_private_key_pem = r#"
-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEIMDp9endjUnT2o4ImedpgvhVFyZEunZqG+ca0mka8oRp
-----END PRIVATE KEY-----
"#;
    EncodingKey::from_ed_pem(test_owner_private_key_pem.as_bytes()).unwrap()
}

fn decoded(token: &str) -> RPCSessionToken {
    RPCSessionToken::from_string(token).unwrap()
}

fn ceiling_of(token: &str) -> SessionCeiling {
    token_session_ceiling(&decoded(token)).unwrap()
}

fn denial_reason(error: &RPCErrors) -> Option<(DenyReason, Option<String>)> {
    AccessDenial::from_rpc_error(error).map(|denial| (denial.reason, denial.detail))
}

fn session_key_of(token: &str) -> String {
    let token = decoded(token);
    let claims = validate_verify_hub_token_claims(&token, token_use(&token).unwrap()).unwrap();
    family_key(
        token.sub.as_deref().unwrap(),
        &claims.target,
        get_token_session_id(&token).unwrap(),
    )
}

fn unique_user(prefix: &str) -> String {
    format!("{}{}", prefix, rand::thread_rng().gen::<u32>())
}

async fn signed_session(
    subject: &str,
    principal_kind: SessionPrincipalKind,
    target: AuthTarget,
) -> RPCSessionToken {
    let session = SessionSubject {
        subject: subject.to_string(),
        principal_kind,
        target,
        session_id: rand::thread_rng().gen(),
        claims: FamilyClaims::default(),
    };
    sign_session_token(
        &session,
        TokenUse::Session,
        &rand::thread_rng().gen::<u64>().to_string(),
        buckyos_get_unix_timestamp() + SESSION_TOKEN_EXPIRE_SECONDS,
        None,
        false,
    )
    .await
    .unwrap()
}

async fn service_session(service_id: &str, principal_kind: SessionPrincipalKind) -> String {
    signed_session("ood1", principal_kind, system_target(service_id))
        .await
        .to_string()
}

async fn cp_caller() -> String {
    service_session("control-panel", SessionPrincipalKind::System).await
}

async fn signed_verify_hub_token(mut token: RPCSessionToken) -> String {
    let private_key = VERIFY_HUB_PRIVATE_KEY.read().await;
    let jwt = token
        .generate_jwt(Some(VERIFY_HUB_ISSUER.to_string()), &private_key)
        .unwrap();
    token.token = Some(jwt);
    token.to_string()
}

/// A user's Control Panel session from a root-signed LoginAssertion (auth method
/// `assertion`); the account must exist in the hub's directory.
async fn assertion_login(hub: &VerifyHubServer, user: &str) -> TokenPair {
    let private_key = setup_test_environment().await;
    let assertion = RPCSessionToken {
        token_type: RPCSessionTokenType::Normal,
        jti: Some(rand::thread_rng().gen::<u64>().to_string()),
        appid: Some("control-panel".to_string()),
        aud: None,
        sub: Some(user.to_string()),
        token: None,
        iss: Some("root".to_string()),
        exp: Some(buckyos_get_unix_timestamp() + 600),
        sudo: false,
        extra: HashMap::new(),
    };
    let jwt = assertion
        .generate_jwt(Some("root".to_string()), &private_key)
        .unwrap();
    hub.handle_login_by_jwt(jwt.as_str(), &system_target("control-panel"))
        .await
        .unwrap()
}

fn password_proof(stored: &str, login_nonce: u64) -> String {
    STANDARD.encode(Sha256::digest(format!("{stored}{login_nonce}")))
}

fn login_nonce() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    buckyos_get_unix_timestamp() * 1000 + NEXT.fetch_add(1, Ordering::Relaxed) % 1000
}

fn invite_record(
    invite_id: &str,
    user_id: &str,
    secret: &str,
    issued_at: u64,
) -> ExclusiveInvite {
    ExclusiveInvite {
        invite_id: invite_id.to_string(),
        user_id: user_id.to_string(),
        issuer: InviteIssuer::User {
            user_id: "devtest".to_string(),
        },
        channel: InviteChannel {
            kind: "email".to_string(),
            target_hint: "a***@acme.com".to_string(),
        },
        resource: None,
        resource_state: InviteResourceState::None,
        return_path: "/messagehub".to_string(),
        state: InviteState::Active,
        credential: InviteCredential {
            version: 1,
            digest: invite_secret_digest(secret),
            issued_at,
            expires_at: issued_at + EXCLUSIVE_INVITE_TTL_SECS,
            state: InviteCredentialState::Active,
            kind: InviteCredentialKind::Link,
        },
        resend: None,
        created_at: issued_at,
        updated_at: issued_at,
    }
}

async fn invite_login(
    hub: &VerifyHubServer,
    caller: &str,
    invite_id: &str,
    secret: &str,
) -> Result<ExclusiveInviteLoginResult> {
    hub.handle_login_by_exclusive_invite(
        Some(caller),
        ExclusiveInviteLoginRequest {
            invite_id: invite_id.to_string(),
            secret: secret.to_string(),
            target: system_target("control-panel"),
        },
    )
    .await
}

fn issued_pair(result: Result<ExclusiveInviteLoginResult>) -> TokenPair {
    match result {
        Ok(ExclusiveInviteLoginResult::Issued { token_pair, .. }) => token_pair,
        other => panic!("expected an issued pair, got {other:?}"),
    }
}

fn invite_denial(result: Result<ExclusiveInviteLoginResult>) -> (DenyReason, Option<String>) {
    match result {
        Ok(ExclusiveInviteLoginResult::Denied { denial }) => (denial.reason, denial.detail),
        other => panic!("expected a denial, got {other:?}"),
    }
}

#[tokio::test]
async fn service_login_preserves_owner_subject() {
    let private_key = setup_test_environment().await;
    let (login_jwt, _) =
        generate_service_login_assertion("alice", "control-panel", "ood1", &private_key)
            .unwrap();

    let token_pair = test_server()
        .handle_login_by_jwt(login_jwt.as_str(), &system_target("control-panel"))
        .await
        .unwrap();
    let session_token = RPCSessionToken::from_string(&token_pair.session_token).unwrap();
    let refresh_token = RPCSessionToken::from_string(&token_pair.refresh_token).unwrap();

    assert_eq!(session_token.sub.as_deref(), Some("alice"));
    assert_eq!(session_token.appid.as_deref(), Some("control-panel"));
    assert_eq!(refresh_token.sub.as_deref(), Some("alice"));
    assert_eq!(refresh_token.appid.as_deref(), Some("control-panel"));
    assert_eq!(
        token_principal_kind(&refresh_token).unwrap(),
        SessionPrincipalKind::System
    );
    assert_eq!(token_auth_method(&session_token), None);
    assert!(!ceiling_of(&token_pair.session_token).restricted);
}

#[tokio::test]
async fn app_session_tracks_one_launch_across_refresh_and_rechecks_authorization() {
    let key = setup_test_environment().await;
    let (hub, zone) = test_hub();
    let target = app_target("games.example@alice");
    let launch = || generate_service_login_assertion("alice", "games.example", "ood1", &key).unwrap().0;
    zone.allow_app("alice", "games.example@alice");
    let assertion = launch();
    let first = hub.handle_login_by_jwt(&assertion, &target).await.unwrap();
    let renewed = hub.handle_refresh_token(&first.refresh_token).await.unwrap();
    assert_ne!(first.session_token, renewed.session_token);
    for pair in [first, renewed] {
        let token = decoded(&pair.session_token);
        let claims = validate_verify_hub_token_claims(&token, TokenUse::Session).unwrap();
        assert_eq!(claims.principal_kind, SessionPrincipalKind::App);
        assert_eq!(claims.target, target);
        assert_eq!(get_token_session_id(&token).unwrap(), app_login_session_id(&assertion));
    }
    let second = hub.handle_login_by_jwt(&launch(), &target).await.unwrap();
    assert_ne!(get_token_session_id(&decoded(&second.session_token)).unwrap(), app_login_session_id(&assertion));
    zone.data().apps.clear();
    assert!(hub.handle_refresh_token(&second.refresh_token).await.is_err());
    assert!(hub.handle_login_by_jwt(&launch(), &target).await.is_err());
}

#[tokio::test]
async fn device_service_login_preserves_device_subject() {
    let private_key = setup_test_environment().await;
    let (login_jwt, _) =
        generate_service_login_assertion("ood1", "node-daemon", "ood1", &private_key).unwrap();

    let token_pair = test_server()
        .handle_login_by_jwt(login_jwt.as_str(), &system_target("node-daemon"))
        .await
        .unwrap();
    let session_token = RPCSessionToken::from_string(&token_pair.session_token).unwrap();
    let refresh_token = RPCSessionToken::from_string(&token_pair.refresh_token).unwrap();

    assert_eq!(session_token.sub.as_deref(), Some("ood1"));
    assert_eq!(session_token.appid.as_deref(), Some("node-daemon"));
    assert_eq!(
        token_principal_kind(&session_token).unwrap(),
        SessionPrincipalKind::Device
    );
    assert_eq!(
        token_principal_kind(&refresh_token).unwrap(),
        SessionPrincipalKind::Device
    );
}

/// The scheduler of node `ood1` (the device key of `setup_test_environment`),
/// with a pair issued at `issued`, and the hub it talks to over HTTP.
async fn service_of_this_node(
    issued: u64,
) -> (
    BuckyOSRuntime,
    Arc<MemoryDirectory>,
    tokio::task::JoinHandle<()>,
) {
    let device_key = setup_test_environment().await;
    let (hub, zone) = test_hub();
    let login = generate_service_login_assertion("ood1", "scheduler", "ood1", &device_key);
    let pair = hub
        .handle_login_by_jwt(&login.unwrap().0, &system_target("scheduler"))
        .await
        .unwrap();
    let family = hub
        .families()
        .get(&session_key_of(&pair.session_token))
        .await
        .unwrap()
        .unwrap();
    let pair = sign_pair(&family.session, &fresh_stamp(issued, None))
        .await
        .unwrap();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let runner = Runner::with_addr(std::net::SocketAddr::from(([127, 0, 0, 1], port)));
    runner
        .add_http_server("/kapi/verify-hub".to_string(), Arc::new(hub))
        .unwrap();
    let server = tokio::spawn(async move {
        let _ = runner.run().await;
    });

    let mut runtime =
        BuckyOSRuntime::new("scheduler", None, BuckyOSRuntimeType::KernelService);
    runtime.node_gateway_port = port;
    runtime.device_config = Some(DeviceDocument::new(
        "ood1",
        "gubVIszw-u_d5PVTh-oc8CKAhM9C-ne5G_yUK5BDaXc".to_string(),
    ));
    runtime.device_private_key = Some(device_key);
    *runtime.session_token.write().await = pair.session_token;
    *runtime.refresh_token.write().await = pair.refresh_token;
    (runtime, zone, server)
}

/// The machine slept past its tokens: the hub refuses the refresh token,
/// and the service of this node is let in with the device key.
#[tokio::test]
async fn a_service_of_this_node_returns_after_its_refresh_token_expired() {
    let slept = buckyos_get_unix_timestamp() - 8 * 24 * 3600;
    let (runtime, _, server) = service_of_this_node(slept).await;
    let refused = test_server()
        .handle_refresh_token(&runtime.refresh_token.read().await)
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&refused),
        Some((
            DenyReason::CredentialState,
            Some("refresh_token_expired".to_string())
        ))
    );

    runtime.renew_token_from_verify_hub().await.unwrap();
    let session = decoded(&runtime.get_session_token().await);
    assert_eq!(session.sub.as_deref(), Some("ood1"));
    assert!(session.exp.unwrap() > buckyos_get_unix_timestamp());
    assert_eq!(
        token_principal_kind(&session).unwrap(),
        SessionPrincipalKind::Device
    );
    assert_eq!(
        runtime.get_authentication_status().await.state,
        RuntimeAuthState::Ready
    );
    server.abort();
}

#[tokio::test]
async fn a_removed_device_does_not_log_in_again() {
    let slept = buckyos_get_unix_timestamp() - 8 * 24 * 3600;
    let (runtime, zone, server) = service_of_this_node(slept).await;
    zone.data().removed_devices.insert("ood1".to_string());
    let error = runtime.renew_token_from_verify_hub().await.unwrap_err();
    let removed = Some((
        DenyReason::AccountState,
        Some("device_not_registered".to_string()),
    ));
    assert_eq!(denial_reason(&error), removed);
    let status = runtime.get_authentication_status().await;
    assert_eq!(status.state, RuntimeAuthState::ReauthorizationRequired);
    assert!(status.next_retry_time.is_some());
    assert!(runtime.get_session_token().await.is_empty());
    server.abort();

    // Its running session ends with the next refresh.
    let device_key = setup_test_environment().await;
    let (hub, zone) = test_hub();
    let login = generate_service_login_assertion("ood1", "scheduler", "ood1", &device_key);
    let pair = hub
        .handle_login_by_jwt(&login.unwrap().0, &system_target("scheduler"))
        .await
        .unwrap();
    zone.data().removed_devices.insert("ood1".to_string());
    let error = hub
        .handle_refresh_token(&pair.refresh_token)
        .await
        .unwrap_err();
    assert_eq!(denial_reason(&error), removed);
    zone.data().removed_devices.clear();
    let error = hub
        .handle_refresh_token(&pair.refresh_token)
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((
            DenyReason::CredentialState,
            Some("refresh_session_invalidated".to_string())
        ))
    );
}

/// Helper function to create a login JWT for testing
fn create_login_jwt(
    private_key: &EncodingKey,
    userid: &str,
    appid: &str,
    jti: u64,
    exp: u64,
) -> String {
    let test_login_token = RPCSessionToken {
        token_type: RPCSessionTokenType::Normal,
        jti: Some(jti.to_string()),
        appid: Some(appid.to_string()),
        aud: None,
        sub: Some(userid.to_string()),
        token: None,
        iss: Some("ood1".to_string()),
        exp: Some(exp),
        sudo: false,
        extra: HashMap::new(),
    };

    test_login_token
        .generate_jwt(Some("ood1".to_string()), private_key)
        .unwrap()
}

#[tokio::test]
async fn test_verify_hub_client_login_and_verify_token() {
    let private_key = setup_test_environment().await;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();

    let mut rng = rand::thread_rng();
    let login_nonce = rng.gen::<u64>();

    let test_jwt = create_login_jwt(&private_key, "alice", "kernel", login_nonce, now + 3600);

    let verify_hub_client = VerifyHubClient::new_in_process(Box::new(test_server()));

    let token_pair = verify_hub_client
        .login_by_jwt(test_jwt.as_str(), system_target("kernel"))
        .await
        .expect("login_by_jwt should succeed");
    assert!(!token_pair.session_token.is_empty());
    assert!(!token_pair.refresh_token.is_empty());

    let verify_ok = verify_hub_client
        .verify_token(&token_pair.session_token, Some(system_target("kernel")))
        .await;
    assert!(
        verify_ok.is_ok(),
        "verify_token should succeed for correct appid"
    );

    let verify_bad = verify_hub_client
        .verify_token(&token_pair.session_token, Some(system_target("not-kernel")))
        .await;
    assert!(
        verify_bad.is_err(),
        "verify_token should reject wrong appid"
    );
}

#[tokio::test]
async fn test_verify_hub_rejects_root_login_jwt() {
    let private_key = setup_test_environment().await;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();

    let test_jwt = create_login_jwt(&private_key, "root", "kernel", 9001, now + 3600);
    let login_result = test_server()
        .handle_login_by_jwt(test_jwt.as_str(), &system_target("kernel"))
        .await;

    assert!(
        matches!(login_result, Err(RPCErrors::NoPermission(_))),
        "verify-hub must reject root login JWT"
    );
}

#[tokio::test]
async fn test_verify_hub_rejects_root_password_entrypoints() {
    let handler = test_server();
    let target = system_target("control-panel");

    let login_result = handler
        .handle_login_by_password("root", "not-used", &target, 9002)
        .await;
    assert!(
        matches!(login_result, Err(RPCErrors::NoPermission(_))),
        "verify-hub must reject root password login"
    );

    let sudo_result = handler
        .handle_sudo_by_password(
            "root",
            "not-used",
            &target,
            Some("system-config".to_string()),
            9003,
            None,
        )
        .await;
    assert!(
        matches!(sudo_result, Err(RPCErrors::NoPermission(_))),
        "verify-hub must reject root sudo password login"
    );
}

#[test]
fn only_active_users_can_receive_or_refresh_tokens() {
    let settings = |state| UserSettings {
        user_id: "alice".to_string(),
        user_type: UserType::User,
        password: "unused".to_string(),
        state,
        res_pool_id: "default".to_string(),
        is_local: true,
        allow_password_change: Some(true),
        allow_contact_edit: None,
        groups: Vec::new(),
        password_state: PasswordState::Set,
    };

    assert!(require_active_user_settings(&settings(UserState::Active)).is_ok());
    let mut limited = settings(UserState::Active);
    limited.user_type = UserType::Limited;
    assert!(require_active_user_settings(&limited).is_ok());
    let mut root = settings(UserState::Active);
    root.user_type = UserType::Root;
    assert!(matches!(
        require_active_user_settings(&root),
        Err(RPCErrors::NoPermission(_))
    ));

    for state in [
        UserState::Pending,
        UserState::Suspended("test".to_string()),
        UserState::Deleted,
        UserState::Banned("test".to_string()),
    ] {
        let error = require_active_user_settings(&settings(state)).unwrap_err();
        assert_eq!(
            denial_reason(&error),
            Some((DenyReason::AccountState, None))
        );
    }
}

#[tokio::test]
async fn test_root_token_generation_rejected() {
    let session = SessionSubject {
        subject: "root".to_string(),
        principal_kind: SessionPrincipalKind::User,
        target: system_target("control-panel"),
        session_id: 12345,
        claims: FamilyClaims::default(),
    };
    let now = buckyos_get_unix_timestamp();
    let session_result = sign_session_token(
        &session,
        TokenUse::Session,
        "5678",
        now + SESSION_TOKEN_EXPIRE_SECONDS,
        None,
        false,
    )
    .await;
    assert!(
        matches!(session_result, Err(RPCErrors::NoPermission(_))),
        "root session token generation must fail"
    );

    let token_pair_result = sign_pair(&session, &fresh_stamp(now, None)).await;
    assert!(
        matches!(token_pair_result, Err(RPCErrors::NoPermission(_))),
        "root token pair generation must fail"
    );
}

#[tokio::test]
async fn test_verify_token_rejects_verify_hub_root_token() {
    setup_test_environment().await;
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::Normal,
        jti: Some("root-session".to_string()),
        appid: Some("kernel".to_string()),
        aud: None,
        sub: Some("root".to_string()),
        token: None,
        iss: Some(VERIFY_HUB_ISSUER.to_string()),
        exp: Some(buckyos_get_unix_timestamp() + 3600),
        sudo: false,
        extra: HashMap::new(),
    };
    set_token_session_id(&mut token, 12345);
    let token = signed_verify_hub_token(token).await;

    let verify_result = test_server()
        .handle_verify_token(token.as_str(), None)
        .await;
    assert!(
        matches!(verify_result, Err(RPCErrors::NoPermission(_))),
        "verify-hub issued root session token must not be accepted"
    );
}

/// Test dual token login and refresh flow
/// This test verifies:
/// 1. First login returns token pair (session_token + refresh_token)
/// 2. Session token can be verified
/// 3. Refresh token can be used to get new token pair
/// 4. Old refresh token is invalidated after use
/// 5. Expired login JWT is rejected
#[tokio::test]
async fn test_login_and_verify() {
    let private_key = setup_test_environment().await;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();

    let mut rng = rand::thread_rng();
    let login_nonce = rng.gen::<u64>();

    let handler = test_server();

    // Test 1: First login with trusted device JWT
    let test_jwt = create_login_jwt(&private_key, "alice", "kernel", login_nonce, now + 3600);
    let kernel_target = system_target("kernel");

    let login_result = handler
        .handle_login_by_jwt(test_jwt.as_str(), &kernel_target)
        .await;

    assert!(login_result.is_ok(), "First login should succeed");
    let token_pair = login_result.unwrap();

    // Test 2: Verify session token
    let verify_result = handler
        .handle_verify_token(token_pair.session_token.as_str(), None)
        .await;
    assert!(verify_result.is_ok(), "Session token should be valid");

    // Test 3: Refresh using refresh_token
    let refresh_result = handler
        .handle_refresh_token(token_pair.refresh_token.as_str())
        .await;
    assert!(refresh_result.is_ok(), "Refresh should succeed");
    let new_token_pair = refresh_result.unwrap();
    assert_ne!(
        token_pair.session_token, new_token_pair.session_token,
        "New session token should be different"
    );
    assert_ne!(
        token_pair.refresh_token, new_token_pair.refresh_token,
        "New refresh token should be different"
    );

    // Test 4: Verify new session token
    let verify_new_result = handler
        .handle_verify_token(new_token_pair.session_token.as_str(), None)
        .await;
    assert!(
        verify_new_result.is_ok(),
        "New session token should be valid"
    );

    assert!(handler.handle_session_active(&new_token_pair.session_token).await.unwrap());

    // Test 5: Logout using the current refresh token
    let logout_result = handler
        .handle_logout(new_token_pair.refresh_token.as_str())
        .await;
    assert!(logout_result.is_ok(), "Logout should succeed");
    assert!(logout_result.unwrap(), "Logout should return true");
    assert!(
        !handler.handle_session_active(&new_token_pair.session_token).await.unwrap(),
        "the token still verifies, the login behind it is over"
    );

    // Test 6: Reuse old refresh token from before refresh (should fail)
    let reuse_result = handler
        .handle_refresh_token(token_pair.refresh_token.as_str())
        .await;
    assert!(
        reuse_result.is_err(),
        "Reusing old refresh token should fail"
    );

    // Test 7: Refresh after logout with latest refresh token (should fail)
    let second_refresh_result = handler
        .handle_refresh_token(new_token_pair.refresh_token.as_str())
        .await;
    assert!(
        second_refresh_result.is_err(),
        "Refresh should fail after logout"
    );

    // Test 8: Login with expired JWT (should fail)
    let expired_nonce = rng.gen::<u64>();
    let expired_jwt = create_login_jwt(
        &private_key,
        "alice",
        "kernel",
        expired_nonce,
        now - 100, // Expired 100 seconds ago
    );
    let expired_result = handler
        .handle_login_by_jwt(expired_jwt.as_str(), &kernel_target)
        .await;
    assert!(expired_result.is_err(), "Expired JWT login should fail");

    // Test 9: Replay attack - reuse same login JWT (should fail)
    let replay_nonce = rng.gen::<u64>();
    let replay_jwt = create_login_jwt(&private_key, "bob", "kernel", replay_nonce, now + 3600);
    let first_use = handler
        .handle_login_by_jwt(replay_jwt.as_str(), &kernel_target)
        .await;
    assert!(first_use.is_ok(), "First use of login JWT should succeed");
    let second_use = handler
        .handle_login_by_jwt(replay_jwt.as_str(), &kernel_target)
        .await;
    assert!(second_use.is_err(), "Replay of login JWT should fail");
}

/// Test token pair generation
#[tokio::test]
async fn test_generate_token_pair() {
    setup_test_environment().await;

    let target = app_target("test-app@test-owner");
    let session = SessionSubject {
        subject: "test-user".to_string(),
        principal_kind: SessionPrincipalKind::User,
        target: target.clone(),
        session_id: 12345,
        claims: FamilyClaims::account(AuthMethod::Password, UserType::User),
    };
    let now = buckyos_get_unix_timestamp();
    let stamp = fresh_stamp(now, None);
    let token_pair = sign_pair(&session, &stamp).await.unwrap();
    let session_token = decoded(&token_pair.session_token);
    let refresh_token = decoded(&token_pair.refresh_token);

    assert_eq!(
        token_app_instance_id(&session_token).unwrap(),
        "test-app@test-owner".parse().unwrap()
    );
    assert_eq!(
        token_app_instance_id(&refresh_token).unwrap(),
        "test-app@test-owner".parse().unwrap()
    );
    assert_eq!(
        session_token
            .extra
            .get(APP_OWNER_USER_ID_CLAIM)
            .and_then(Value::as_str),
        Some("test-owner")
    );
    assert_eq!(
        token_auth_method(&session_token),
        Some(AuthMethod::Password)
    );
    assert_eq!(
        token_auth_method(&refresh_token),
        Some(AuthMethod::Password)
    );
    assert_eq!(refresh_token.aud.as_deref(), Some(VERIFY_HUB_UNIQUE_ID));
    let handler = test_server();
    assert!(handler
        .handle_verify_token(&token_pair.session_token, Some(target.clone()))
        .await
        .is_ok());
    assert!(handler
        .handle_verify_token(
            &token_pair.session_token,
            Some(app_target("test-app@other-owner")),
        )
        .await
        .is_err());

    assert_ne!(token_pair.session_token, token_pair.refresh_token);
    assert_eq!(session_token.exp, Some(now + SESSION_TOKEN_EXPIRE_SECONDS));
    assert_eq!(refresh_token.exp, Some(now + REFRESH_TOKEN_EXPIRE_SECONDS));

    // The same record signs the same pair: grace answers need no stored tokens.
    assert_eq!(
        sign_pair(&session, &stamp).await.unwrap().refresh_token,
        token_pair.refresh_token
    );
    // An absolute expiry caps both tokens.
    let capped = fresh_stamp(now, Some(now + 60));
    assert_eq!(capped.session_exp, now + 60);
    assert_eq!(capped.refresh_exp, now + 60);
}

#[tokio::test]
async fn test_generate_sudo_session_token() {
    let session = SessionSubject {
        subject: "alice".to_string(),
        principal_kind: SessionPrincipalKind::User,
        target: system_target("control-panel"),
        session_id: 12345,
        claims: FamilyClaims::account(AuthMethod::Password, UserType::Admin),
    };
    let session_token = sign_session_token(
        &session,
        TokenUse::Session,
        "5678",
        buckyos_get_unix_timestamp() + SUDO_SESSION_TOKEN_EXPIRE_SECONDS,
        Some("system-config".to_string()),
        true,
    )
    .await
    .unwrap();

    assert!(session_token.sudo);
    assert_eq!(session_token.appid.as_deref(), Some("control-panel"));
    assert_eq!(session_token.sub.as_deref(), Some("alice"));
    assert_eq!(session_token.aud.as_deref(), Some("system-config"));

    let parsed = decoded(session_token.to_string().as_str());
    assert!(parsed.sudo);
    assert_eq!(parsed.aud.as_deref(), Some("system-config"));
    assert!(
        sign_session_token(&session, TokenUse::Refresh, "5679", 1, None, true)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn concurrent_refresh_with_one_token_shares_one_pair() {
    // User principals read their settings on refresh; a System principal family needs no
    // directory and exercises the same rotation path.
    let private_key = setup_test_environment().await;
    let (login_jwt, _) =
        generate_service_login_assertion("alice", "control-panel", "ood1", &private_key)
            .unwrap();
    let handler = test_server();
    let service_pair = handler
        .handle_login_by_jwt(login_jwt.as_str(), &system_target("control-panel"))
        .await
        .unwrap();
    let (first, second) = tokio::join!(
        handler.handle_refresh_token(service_pair.refresh_token.as_str()),
        handler.handle_refresh_token(service_pair.refresh_token.as_str()),
    );
    let (first, second) = (first.unwrap(), second.unwrap());
    assert_eq!(first.refresh_token, second.refresh_token);
    assert_eq!(first.session_token, second.session_token);
    assert_ne!(first.refresh_token, service_pair.refresh_token);

    let late = handler
        .handle_refresh_token(service_pair.refresh_token.as_str())
        .await
        .unwrap();
    assert_eq!(late.refresh_token, first.refresh_token);
    let next = handler
        .handle_refresh_token(first.refresh_token.as_str())
        .await
        .unwrap();
    assert_ne!(next.refresh_token, first.refresh_token);
}

#[tokio::test]
async fn app_service_subject_must_match_target_owner() {
    let private_key = setup_test_environment().await;
    let target = AuthTarget::app("demo@alice".parse().unwrap());
    let (jwt, _) =
        generate_service_login_assertion("ood1", "demo", "ood1", &private_key).unwrap();
    let error = test_server()
        .handle_login_by_jwt(&jwt, &target)
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((
            DenyReason::EntryUnavailable,
            Some("app_subject_owner_mismatch".into())
        ))
    );
    let error = check_app_principal_target(test_server().state.zone.as_ref(), "bob", &target)
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((
            DenyReason::EntryUnavailable,
            Some("app_subject_owner_mismatch".into())
        ))
    );
}

#[tokio::test]
async fn used_and_expired_login_assertions_require_reauthorization() {
    let private_key = setup_test_environment().await;
    let handler = test_server();
    let target = system_target("control-panel");
    let (jwt, mut assertion) =
        generate_service_login_assertion("alice", "control-panel", "ood1", &private_key)
            .unwrap();
    handler.handle_login_by_jwt(&jwt, &target).await.unwrap();
    let error = handler
        .handle_login_by_jwt(&jwt, &target)
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((
            DenyReason::CredentialState,
            Some("login_assertion_used".into())
        ))
    );
    assertion.exp = Some(buckyos_get_unix_timestamp() - 120);
    let expired = assertion
        .generate_jwt(Some("ood1".into()), &private_key)
        .unwrap();
    let error = handler
        .handle_login_by_jwt(&expired, &target)
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((
            DenyReason::CredentialState,
            Some("login_assertion_expired".into())
        ))
    );
}

#[tokio::test]
async fn invalid_and_expired_refresh_have_structured_denials() {
    let private_key = setup_test_environment().await;
    let handler = test_server();
    let malformed = handler
        .handle_refresh_token("invalid.jwt")
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&malformed),
        Some((
            DenyReason::CredentialState,
            Some("refresh_token_invalid".into())
        ))
    );
    let (login_jwt, _) =
        generate_service_login_assertion("alice", "control-panel", "ood1", &private_key)
            .unwrap();
    let pair = handler
        .handle_login_by_jwt(&login_jwt, &system_target("control-panel"))
        .await
        .unwrap();
    let mut expired = decoded(&pair.refresh_token);
    expired.exp = Some(buckyos_get_unix_timestamp() - 120);
    let expired = signed_verify_hub_token(expired).await;
    let error = handler.handle_refresh_token(&expired).await.unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((
            DenyReason::CredentialState,
            Some("refresh_token_expired".into())
        ))
    );
    assert!(handler
        .handle_refresh_token(&pair.refresh_token)
        .await
        .is_ok());
}

#[tokio::test]
async fn stale_refresh_outside_grace_revokes_family() {
    let private_key = setup_test_environment().await;
    let (login_jwt, _) =
        generate_service_login_assertion("alice", "control-panel", "ood1", &private_key)
            .unwrap();
    let handler = test_server();
    let pair = handler
        .handle_login_by_jwt(login_jwt.as_str(), &system_target("control-panel"))
        .await
        .unwrap();
    let rotated = handler
        .handle_refresh_token(pair.refresh_token.as_str())
        .await
        .unwrap();
    let key = session_key_of(&pair.refresh_token);
    handler
        .families()
        .backdate_rotation(&key, REFRESH_GRACE_SECONDS + 1)
        .await
        .unwrap();

    let error = handler
        .handle_refresh_token(pair.refresh_token.as_str())
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((
            DenyReason::CredentialState,
            Some("refresh_token_reused".into())
        ))
    );
    assert!(handler.families().get(&key).await.unwrap().is_none());
    let error = handler
        .handle_refresh_token(rotated.refresh_token.as_str())
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((
            DenyReason::CredentialState,
            Some("refresh_session_invalidated".into())
        ))
    );
}

#[tokio::test]
async fn logout_cannot_be_undone_by_grace_or_inflight_refresh() {
    let private_key = setup_test_environment().await;
    let (login_jwt, _) =
        generate_service_login_assertion("alice", "control-panel", "ood1", &private_key)
            .unwrap();
    let handler = test_server();
    let pair = handler
        .handle_login_by_jwt(login_jwt.as_str(), &system_target("control-panel"))
        .await
        .unwrap();
    let rotated = handler
        .handle_refresh_token(pair.refresh_token.as_str())
        .await
        .unwrap();
    assert!(handler
        .handle_logout(rotated.refresh_token.as_str())
        .await
        .unwrap());
    assert!(handler
        .handle_refresh_token(pair.refresh_token.as_str())
        .await
        .is_err());
    let key = session_key_of(&rotated.refresh_token);
    let rotated_jti = decoded(&rotated.refresh_token).jti.unwrap();
    let now = buckyos_get_unix_timestamp();
    assert!(matches!(
        handler
            .families()
            .rotate(
                &key,
                &rotated_jti,
                &fresh_stamp(now, None),
                &FamilyClaims::default(),
                now
            )
            .await
            .unwrap(),
        RefreshCommit::LoggedOut
    ));
    assert!(handler.families().get(&key).await.unwrap().is_none());
}

#[tokio::test]
async fn restart_keeps_families_refreshable_and_grace_idempotent() {
    setup_test_environment().await;
    let zone = MemoryDirectory::new("did:bns:testzone");
    let user = unique_user("restart");
    zone.add_user(&user, UserType::Limited, Some("pw"));
    let dir = std::env::temp_dir().join(format!(
        "verify-hub-restart-{}-{}",
        std::process::id(),
        rand::thread_rng().gen::<u64>()
    ));
    let path = dir.join("sessions.db");
    let open = || {
        VerifyHubServer::new(
            FamilyStore::open(&path).unwrap(),
            zone.clone(),
            Arc::new(UnreachableCanonical),
        )
    };

    let first = open();
    let login = assertion_login(&first, &user).await;
    let rotated = first
        .handle_refresh_token(&login.refresh_token)
        .await
        .unwrap();
    drop(first);

    let second = open();
    let grace = second
        .handle_refresh_token(&login.refresh_token)
        .await
        .unwrap();
    for (rebuilt, original) in [
        (&grace.session_token, &rotated.session_token),
        (&grace.refresh_token, &rotated.refresh_token),
    ] {
        let (rebuilt, original) = (decoded(rebuilt), decoded(original));
        assert_eq!(rebuilt.jti, original.jti);
        assert_eq!(rebuilt.exp, original.exp);
        assert_eq!(rebuilt.extra, original.extra);
    }
    assert_eq!(grace.refresh_token, rotated.refresh_token);
    assert_eq!(
        ceiling_of(&grace.session_token),
        SessionCeiling::for_user_type(UserType::Limited)
    );
    let next = second
        .handle_refresh_token(&rotated.refresh_token)
        .await
        .unwrap();
    assert_ne!(next.refresh_token, rotated.refresh_token);
    drop(second);

    let third = open();
    assert!(third
        .handle_refresh_token(&next.refresh_token)
        .await
        .is_ok());
    drop(third);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn refresh_narrows_the_ceiling_and_never_widens_it() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let limited = SessionCeiling::for_user_type(UserType::Limited);

    let dora = unique_user("dora");
    zone.add_user(&dora, UserType::User, Some("pw"));
    let pair = assertion_login(&hub, &dora).await;
    assert!(!ceiling_of(&pair.session_token).restricted);
    assert_eq!(
        token_auth_method(&decoded(&pair.session_token)),
        Some(AuthMethod::Assertion)
    );

    zone.update_user(&dora, |user| user.user_type = UserType::Limited);
    let narrowed = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();
    assert_eq!(ceiling_of(&narrowed.session_token), limited);
    assert_eq!(ceiling_of(&narrowed.refresh_token), limited);
    let key = session_key_of(&narrowed.refresh_token);
    assert_eq!(
        hub.families()
            .get(&key)
            .await
            .unwrap()
            .unwrap()
            .session
            .claims
            .ceiling(),
        limited
    );

    zone.update_user(&dora, |user| user.user_type = UserType::User);
    let upgraded = hub
        .handle_refresh_token(&narrowed.refresh_token)
        .await
        .unwrap();
    assert_eq!(ceiling_of(&upgraded.session_token), limited);

    let evan = unique_user("evan");
    zone.add_user(&evan, UserType::Limited, Some("pw"));
    let pair = assertion_login(&hub, &evan).await;
    assert_eq!(ceiling_of(&pair.session_token), limited);
    zone.update_user(&evan, |user| user.user_type = UserType::Admin);
    let refreshed = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();
    assert_eq!(ceiling_of(&refreshed.session_token), limited);
}

#[tokio::test]
async fn refresh_and_grace_recheck_the_account() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let user = unique_user("gina");
    zone.add_user(&user, UserType::User, Some("pw"));
    let pair = assertion_login(&hub, &user).await;
    let rotated = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();
    let key = session_key_of(&rotated.refresh_token);

    zone.update_user(&user, |user| {
        user.state = UserState::Suspended("test".into())
    });
    // The grace branch rechecks before answering.
    let error = hub
        .handle_refresh_token(&pair.refresh_token)
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((DenyReason::AccountState, None))
    );
    assert!(hub.families().get(&key).await.unwrap().is_none());

    // Reactivation does not bring the revoked family back.
    zone.update_user(&user, |user| user.state = UserState::Active);
    assert!(hub
        .handle_refresh_token(&rotated.refresh_token)
        .await
        .is_err());

    // A deleted account is refused on login too.
    zone.update_user(&user, |user| user.state = UserState::Deleted);
    let private_key = setup_test_environment().await;
    let assertion = RPCSessionToken {
        token_type: RPCSessionTokenType::Normal,
        jti: Some("deleted-login".to_string()),
        appid: Some("control-panel".to_string()),
        aud: None,
        sub: Some(user.clone()),
        token: None,
        iss: Some("root".to_string()),
        exp: Some(buckyos_get_unix_timestamp() + 600),
        sudo: false,
        extra: HashMap::new(),
    };
    let jwt = assertion
        .generate_jwt(Some("root".to_string()), &private_key)
        .unwrap();
    let error = hub
        .handle_login_by_jwt(&jwt, &system_target("control-panel"))
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((DenyReason::AccountState, None))
    );
}

#[test]
fn password_login_nonce_accepts_eight_hours_in_either_direction_in_milliseconds() {
    let now_ms = 1_800_000_000_971;
    let eight_hours_ms = 28_800_000;
    for diff_ms in [0, 34_029, eight_hours_ms - 1, eight_hours_ms] {
        check_login_nonce_time(now_ms - diff_ms, now_ms).unwrap();
        check_login_nonce_time(now_ms + diff_ms, now_ms).unwrap();
    }

    for (nonce, detail) in [
        (now_ms - eight_hours_ms - 1, "login_nonce_too_old"),
        (now_ms + eight_hours_ms + 1, "login_nonce_in_future"),
        (0, "login_nonce_too_old"),
        (u64::MAX, "login_nonce_in_future"),
    ] {
        let error = check_login_nonce_time(nonce, now_ms).unwrap_err();
        assert_eq!(
            denial_reason(&error),
            Some((DenyReason::CredentialState, Some(detail.into())))
        );
    }
}

#[tokio::test]
async fn password_nonce_time_denials_reach_the_rpc_client_before_account_lookup() {
    use http_body_util::{BodyExt, Full};

    let hub = test_server();
    let now = current_login_nonce_millis();
    let nine_hours = 9 * 60 * 60 * 1_000;
    for (method, nonce, detail, direction) in [
        (
            "login_by_password",
            now - nine_hours,
            "login_nonce_too_old",
            "behind",
        ),
        (
            "sudo_by_password",
            now + nine_hours,
            "login_nonce_in_future",
            "ahead of",
        ),
    ] {
        let mut params = json!({
            "username": "unknown",
            "target": system_target("control-panel"),
            "password": "unused",
            "login_nonce": nonce
        });
        if method == "login_by_password" {
            params["type"] = json!("password");
        }
        let body = serde_json::to_vec(&RPCRequest::new(method, params)).unwrap();
        let req = http::Request::post("/kapi/verify-hub")
            .body(
                Full::new(Bytes::from(body))
                    .map_err(|never| match never {})
                    .boxed(),
            )
            .unwrap();
        let response = hub
            .serve_request(req, StreamInfo::new("127.0.0.1:12345".to_string()))
            .await
            .unwrap();
        let body = response.collect().await.unwrap().to_bytes();
        let wire: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(wire["code"], "access_denied");
        assert_eq!(wire["data"]["reason"], "credential_state");
        assert_eq!(wire["data"]["detail"], detail);
        let message = wire["error"].as_str().unwrap();
        assert!(message.contains(direction) && message.contains("Check the clocks"));
    }
}

#[tokio::test]
async fn password_login_and_sudo_keep_used_nonces_through_the_last_valid_second() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let user = unique_user("nonce");
    zone.add_user(&user, UserType::User, Some("stored"));
    let target = system_target("control-panel");
    let now_ms = current_login_nonce_millis();
    let login = now_ms - 34_029;
    let sudo = now_ms + 34_029;
    let proof = password_proof("stored", login);
    let pair = hub
        .handle_login_by_password(&user, &proof, &target, login)
        .await
        .unwrap();
    hub.handle_logout(&pair.refresh_token).await.unwrap();
    hub.handle_sudo_by_password(
        &user,
        &password_proof("stored", sudo),
        &target,
        None,
        sudo,
        Some(1),
    )
    .await
    .unwrap();

    for nonce in [login, sudo] {
        let key = family_key(&user, &target, nonce);
        assert_eq!(
            TOKEN_CACHE.lock().await.get(&key).copied(),
            Some(nonce / 1_000 + 8 * 3_600 + 1)
        );
        let error = hub
            .handle_login_by_password(&user, &password_proof("stored", nonce), &target, nonce)
            .await
            .unwrap_err();
        assert!(
            matches!(error, RPCErrors::ReasonError(reason) if reason == "Login nonce already used")
        );
        assert!(is_used(&key).await);
    }
}

#[tokio::test]
async fn password_login_checks_password_state_and_restricted_sudo() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let target = system_target("control-panel");

    let ivy = unique_user("ivy");
    zone.add_user(&ivy, UserType::Limited, Some("stored-ivy"));
    let nonce = login_nonce();
    let response = hub
        .handle_login_by_password(&ivy, &password_proof("stored-ivy", nonce), &target, nonce)
        .await
        .unwrap();
    assert_eq!(
        token_auth_method(&decoded(&response.session_token)),
        Some(AuthMethod::Password)
    );
    assert_eq!(
        ceiling_of(&response.session_token),
        SessionCeiling::for_user_type(UserType::Limited)
    );

    let nonce = login_nonce();
    let error = hub
        .handle_sudo_by_password(
            &ivy,
            &password_proof("stored-ivy", nonce),
            &target,
            Some("system-config".to_string()),
            nonce,
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error).map(|(reason, _)| reason),
        Some(DenyReason::SessionKindNotAllowed)
    );

    let hal = unique_user("hal");
    zone.add_user(&hal, UserType::User, Some("stored-hal"));
    let nonce = login_nonce();
    let sudo = hub
        .handle_sudo_by_password(
            &hal,
            &password_proof("stored-hal", nonce),
            &target,
            Some("system-config".to_string()),
            nonce,
            None,
        )
        .await
        .unwrap();
    assert!(decoded(&sudo.session_token).sudo);
    let sudo_lifetime = |requested: Option<u64>| {
        let hub = &hub;
        let hal = hal.clone();
        let target = target.clone();
        async move {
            let nonce = login_nonce();
            let before = buckyos_get_unix_timestamp();
            let sudo = hub
                .handle_sudo_by_password(
                    &hal,
                    &password_proof("stored-hal", nonce),
                    &target,
                    Some("nfs-server".to_string()),
                    nonce,
                    requested,
                )
                .await
                .unwrap();
            let token = decoded(&sudo.session_token);
            assert!(token.sudo);
            assert_eq!(token.aud.as_deref(), Some("nfs-server"));
            token.exp.unwrap() - before
        }
    };
    let default_lifetime = sudo_lifetime(None).await;
    assert!((180..=182).contains(&default_lifetime), "{default_lifetime}");
    let zero_lifetime = sudo_lifetime(Some(0)).await;
    assert!((180..=182).contains(&zero_lifetime), "{zero_lifetime}");
    let long_lifetime = sudo_lifetime(Some(1800)).await;
    assert!((1800..=1802).contains(&long_lifetime), "{long_lifetime}");
    let clamped_lifetime = sudo_lifetime(Some(86400)).await;
    assert!((1800..=1802).contains(&clamped_lifetime), "{clamped_lifetime}");
    for username in [&hal, &unique_user("missing")] {
        let nonce = login_nonce();
        assert!(matches!(
            hub.handle_login_by_password(username, &password_proof("wrong", nonce), &target, nonce)
                .await,
            Err(RPCErrors::InvalidPassword)
        ));
    }
    zone.update_user(&hal, |user| {
        user.state = UserState::Suspended("test".into())
    });
    let nonce = login_nonce();
    let error = hub
        .handle_login_by_password(&hal, &password_proof("stored-hal", nonce), &target, nonce)
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((DenyReason::AccountState, None))
    );

    // An account without a password is refused before any digest comparison, even when a
    // stale stored value would match.
    let fay = unique_user("fay");
    zone.add_user(&fay, UserType::Limited, None);
    let password_unset = Some((
        DenyReason::CredentialState,
        Some("password_unset".to_string()),
    ));
    let nonce = login_nonce();
    let error = hub
        .handle_login_by_password(&fay, &password_proof("", nonce), &target, nonce)
        .await
        .unwrap_err();
    assert_eq!(denial_reason(&error), password_unset);
    zone.update_user(&fay, |user| user.password = "leftover".to_string());
    let nonce = login_nonce();
    let error = hub
        .handle_sudo_by_password(
            &fay,
            &password_proof("leftover", nonce),
            &target,
            None,
            nonce,
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(denial_reason(&error), password_unset);
}

#[test]
fn exclusive_invite_decision_follows_the_contract_order() {
    let now = 1_800_000_000;
    let invite = invite_record("ei-1", "acme", "s3cret", now);
    let mut account = UserSettings {
        user_id: "acme".to_string(),
        user_type: UserType::Limited,
        password: String::new(),
        state: UserState::Active,
        res_pool_id: "default".to_string(),
        is_local: true,
        allow_password_change: None,
        allow_contact_edit: None,
        groups: Vec::new(),
        password_state: PasswordState::Unset,
    };
    let digest = invite_secret_digest("s3cret");
    let decide = |invite: Option<&ExclusiveInvite>, account: Option<&UserSettings>| {
        exclusive_invite_decision(invite, account, &digest, InviteCredentialKind::Link, now)
            .map(|_| ())
            .map_err(|denial| (denial.reason, denial.detail.unwrap_or_default()))
    };
    assert_eq!(decide(Some(&invite), Some(&account)), Ok(()));
    assert_eq!(
        decide(None, Some(&account)),
        Err((DenyReason::SourceRevoked, "revoked".into()))
    );
    let mut revoked = invite.clone();
    revoked.state = InviteState::Revoked;
    assert_eq!(
        decide(Some(&revoked), Some(&account)),
        Err((DenyReason::SourceRevoked, "revoked".into()))
    );
    assert_eq!(
        decide(Some(&invite), None),
        Err((DenyReason::AccountState, "account_inactive".into()))
    );
    account.user_type = UserType::User;
    assert_eq!(
        decide(Some(&invite), Some(&account)),
        Err((DenyReason::AccountState, "not_limited".into()))
    );
    account.user_type = UserType::Limited;
    account.password_state = PasswordState::Set;
    // Account state is decided before the password state.
    account.state = UserState::Suspended("test".into());
    assert_eq!(
        decide(Some(&invite), Some(&account)),
        Err((DenyReason::AccountState, "account_inactive".into()))
    );
    account.state = UserState::Active;
    assert_eq!(
        decide(Some(&invite), Some(&account)),
        Err((DenyReason::CredentialState, "password_required".into()))
    );
    // An account upgraded after setting its password still gets the password answer.
    account.user_type = UserType::User;
    assert_eq!(
        decide(Some(&invite), Some(&account)),
        Err((DenyReason::CredentialState, "password_required".into()))
    );
}

#[tokio::test]
async fn exclusive_invite_login_issues_restricted_sessions_for_control_panel_only() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let caller = cp_caller().await;
    let now = buckyos_get_unix_timestamp();
    let acme = unique_user("acme");
    zone.add_user(&acme, UserType::Limited, None);
    zone.put_invite(invite_record("ei-ok", &acme, "s3cret", now));

    let result = invite_login(&hub, &caller, "ei-ok", "s3cret").await;
    let Ok(ExclusiveInviteLoginResult::Issued {
        user_id,
        token_pair,
    }) = result
    else {
        panic!("expected an issued pair, got {result:?}");
    };
    assert_eq!(user_id, acme);
    let session = decoded(&token_pair.session_token);
    assert_eq!(session.sub.as_deref(), Some(acme.as_str()));
    assert_eq!(
        token_auth_method(&session),
        Some(AuthMethod::ExclusiveInvite)
    );
    assert_eq!(
        ceiling_of(&token_pair.session_token),
        SessionCeiling::for_user_type(UserType::Limited)
    );
    let family = hub
        .families()
        .get(&session_key_of(&token_pair.refresh_token))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        family.source,
        Some(SessionSource::ExclusiveInvite {
            invite_id: "ei-ok".into(),
            version: 1
        })
    );
    // The credential stays usable within its lifetime.
    issued_pair(invite_login(&hub, &caller, "ei-ok", "s3cret").await);

    assert_eq!(
        invite_denial(invite_login(&hub, &caller, "ei-missing", "s3cret").await),
        (DenyReason::SourceRevoked, Some("revoked".into()))
    );
    assert_eq!(
        invite_denial(invite_login(&hub, &caller, "../settings", "s3cret").await),
        (DenyReason::SourceRevoked, Some("revoked".into()))
    );
    assert_eq!(
        invite_denial(invite_login(&hub, &caller, "ei-ok", "other").await),
        (DenyReason::CredentialState, Some("link_replaced".into()))
    );
    zone.put_invite(invite_record(
        "ei-old",
        &acme,
        "s3cret",
        now - EXCLUSIVE_INVITE_TTL_SECS - 10,
    ));
    assert_eq!(
        invite_denial(invite_login(&hub, &caller, "ei-old", "s3cret").await),
        (DenyReason::CredentialState, Some("expired".into()))
    );

    let typed = unique_user("typed");
    zone.add_user(&typed, UserType::User, None);
    zone.put_invite(invite_record("ei-user", &typed, "s3cret", now));
    assert_eq!(
        invite_denial(invite_login(&hub, &caller, "ei-user", "s3cret").await),
        (DenyReason::AccountState, Some("not_limited".into()))
    );

    zone.update_user(&acme, |user| {
        user.password_state = PasswordState::Set;
        user.password = "pw".into();
    });
    assert_eq!(
        invite_denial(invite_login(&hub, &caller, "ei-ok", "s3cret").await),
        (
            DenyReason::CredentialState,
            Some("password_required".into())
        )
    );
    zone.update_user(&acme, |user| {
        user.state = UserState::Suspended("test".into())
    });
    assert_eq!(
        invite_denial(invite_login(&hub, &caller, "ei-ok", "s3cret").await),
        (DenyReason::AccountState, Some("account_inactive".into()))
    );

    for caller in [
        None,
        Some(token_pair.session_token.clone()),
        Some(service_session("task-manager", SessionPrincipalKind::System).await),
    ] {
        let result = hub
            .handle_login_by_exclusive_invite(
                caller.as_deref(),
                ExclusiveInviteLoginRequest {
                    invite_id: "ei-ok".into(),
                    secret: "s3cret".into(),
                    target: system_target("control-panel"),
                },
            )
            .await;
        assert!(
            matches!(result, Err(RPCErrors::NoPermission(_))),
            "{result:?}"
        );
    }
    let result = hub
        .handle_login_by_exclusive_invite(
            Some(&caller),
            ExclusiveInviteLoginRequest {
                invite_id: "ei-ok".into(),
                secret: "s3cret".into(),
                target: app_target("notes@bob"),
            },
        )
        .await;
    assert!(matches!(result, Err(RPCErrors::ParseRequestError(_))));
}

#[tokio::test]
async fn exclusive_invite_family_ends_when_its_invite_is_revoked() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let caller = cp_caller().await;
    let acme = unique_user("acme");
    zone.add_user(&acme, UserType::Limited, None);
    zone.put_invite(invite_record(
        "ei-r",
        &acme,
        "s3cret",
        buckyos_get_unix_timestamp(),
    ));
    let pair = issued_pair(invite_login(&hub, &caller, "ei-r", "s3cret").await);
    let pair = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();

    // A resend (new credential version) does not end existing sessions.
    zone.update_invite("ei-r", |invite| {
        invite.credential.version = 2;
        invite.credential.digest = invite_secret_digest("new");
    });
    let pair = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();

    zone.update_invite("ei-r", |invite| invite.state = InviteState::Revoked);
    let error = hub
        .handle_refresh_token(&pair.refresh_token)
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((DenyReason::SourceRevoked, Some("invite_revoked".into())))
    );
    assert!(hub
        .families()
        .get(&session_key_of(&pair.refresh_token))
        .await
        .unwrap()
        .is_none());
}

fn app_code_record(invite_id: &str, user_id: &str, secret: &str, app: &str, now: u64) -> ExclusiveInvite {
    let mut record = invite_record(invite_id, user_id, secret, now);
    record.issuer = InviteIssuer::App {
        app_instance_id: app.to_string(),
    };
    record.channel = InviteChannel {
        kind: APP_LOGIN_CHANNEL_KIND.to_string(),
        target_hint: String::new(),
    };
    record.return_path = "/".to_string();
    record.credential.expires_at = now + APP_LOGIN_CODE_TTL_SECS;
    record.credential.kind = InviteCredentialKind::Code;
    record
}

/// EXT-11: the same App record as a 48-hour customer link on the Zone root.
fn app_link_record(invite_id: &str, user_id: &str, secret: &str, app: &str, now: u64) -> ExclusiveInvite {
    let mut record = app_code_record(invite_id, user_id, secret, app, now);
    record.credential.expires_at = now + EXCLUSIVE_INVITE_TTL_SECS;
    record.credential.kind = InviteCredentialKind::Link;
    record.resource = Some(InviteResource::GroupSession {group_did:"did:bns:g".into(),session_id:"t".into(),title:"Support".into()});
    record.return_path = "/support/ticket?group=did%3Abns%3Ag&session=t".to_string();
    record
}

async fn app_login(
    hub: &VerifyHubServer,
    caller: &str,
    code: &str,
    nonce: &str,
    target: AuthTarget,
) -> Result<AppAccessTokenLoginResult> {
    hub.handle_login_by_app_access_token(
        Some(caller),
        AppAccessTokenLoginRequest {
            code: code.to_string(),
            nonce: nonce.to_string(),
            target,
        },
    )
    .await
}

#[tokio::test]
async fn app_issued_links_deliver_the_ticket_to_its_instance_and_follow_the_app_switch() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let caller = cp_caller().await;
    let now = buckyos_get_unix_timestamp();
    let crm = "crm@bob";
    let customer = unique_user("crm-");
    zone.add_user(&customer, UserType::Limited, None);
    zone.set_app_login(crm, true);
    zone.put_invite(app_link_record("ei-link", &customer, "l1nk", crm, now));
    zone.put_invite(app_code_record("ei-code", &customer, "c0de", crm, now));

    // A code is not a link and a link is not a code.
    assert_eq!(
        invite_denial(invite_login(&hub, &caller, "ei-code", "c0de").await),
        (DenyReason::EntryUnavailable, Some("credential_kind".into()))
    );
    assert_eq!(
        invite_denial(app_login(&hub, &caller, &app_login_code("ei-link", "l1nk"), "n1", app_target(crm)).await),
        (DenyReason::EntryUnavailable, Some("credential_kind".into()))
    );

    assert_eq!(invite_denial(invite_login(&hub,&caller,"ei-link","l1nk").await).0, DenyReason::EntryUnavailable);
    let login_ticket = || hub.handle_login_by_exclusive_invite(Some(&caller),ExclusiveInviteLoginRequest{
        invite_id:"ei-link".into(),secret:"l1nk".into(),target:app_target(crm),
    });
    let pair = issued_pair(login_ticket().await);
    let session = decoded(&pair.session_token);
    assert_eq!(token_auth_method(&session), Some(AuthMethod::ExclusiveInvite));
    assert_eq!(
        ceiling_of(&pair.session_token),
        SessionCeiling::restricted(app_login_scopes())
    );
    let claims = validate_verify_hub_token_claims(&session, TokenUse::Session).unwrap();
    assert_eq!(claims.target, app_target(crm));
    let ticket:SupportTicket=serde_json::from_value(session.extra[TOKEN_SUPPORT_TICKET].clone()).unwrap();
    assert!(ticket.allows_request("group.list_messages",&serde_json::json!({"group_did":"did:bns:g","session_id":"t"})));
    assert!(!ticket.allows_request("group.list_messages",&serde_json::json!({"group_did":"did:bns:g","session_id":"other"})));
    let family = hub
        .families()
        .get(&session_key_of(&pair.refresh_token))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        family.source,
        Some(SessionSource::AppLogin {
            app_instance_id: crm.into(),
            invite_id: "ei-link".into(),
            version: 1
        })
    );
    // Unlike a code, the link stays usable: a second device signs in too.
    let other = issued_pair(login_ticket().await);
    let pair = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();

    // Revoking by App instance ends the link families as well.
    assert_eq!(
        hub.handle_revoke_families(
            Some(&caller),
            RevokeFamiliesRequest {
                subject: customer.clone(),
                source_app_instance_id: Some(crm.into()),
                ..Default::default()
            }
        )
        .await
        .unwrap(),
        RevokeFamiliesResult { revoked: 2 }
    );
    assert!(hub.handle_refresh_token(&pair.refresh_token).await.is_err());
    assert!(hub.handle_refresh_token(&other.refresh_token).await.is_err());

    // The owner switches App login off: no new sign-in, and a live family is refused on refresh.
    let pair = issued_pair(login_ticket().await);
    zone.set_app_login(crm, false);
    assert_eq!(
        invite_denial(login_ticket().await),
        (DenyReason::SourceRevoked, Some("app_login_disabled".into()))
    );
    let error = hub.handle_refresh_token(&pair.refresh_token).await.unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((DenyReason::SourceRevoked, Some("app_login_disabled".into())))
    );
    zone.set_app_login(crm, true);

    // Once the account sets a password the link asks for it, like any invite.
    zone.update_user(&customer, |user| user.password_state = PasswordState::Set);
    assert_eq!(
        invite_denial(login_ticket().await),
        (DenyReason::CredentialState, Some("password_required".into()))
    );
}

#[tokio::test]
async fn app_access_token_login_binds_the_issuing_app_and_consumes_the_code_once() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let caller = cp_caller().await;
    let now = buckyos_get_unix_timestamp();
    let crm = "crm@bob";
    let customer = unique_user("crm-");
    zone.add_user(&customer, UserType::Limited, None);
    zone.set_app_login(crm, true);
    zone.put_invite(app_code_record("ei-app", &customer, "c0de", crm, now));
    let code = app_login_code("ei-app", "c0de");

    // Wrong target: another App, or the Zone root.
    for target in [app_target("notes@bob"), system_target("control-panel")] {
        assert_eq!(
            invite_denial(app_login(&hub, &caller, &code, "n1", target).await),
            (DenyReason::EntryUnavailable, Some("target_mismatch".into()))
        );
    }
    // A user-issued invite is a link, never a code for an App target.
    zone.put_invite(invite_record("ei-user", &customer, "s3cret", now));
    assert_eq!(
        invite_denial(app_login(&hub, &caller, &app_login_code("ei-user", "s3cret"), "n1", app_target(crm)).await),
        (DenyReason::EntryUnavailable, Some("credential_kind".into()))
    );
    assert_eq!(
        invite_denial(app_login(&hub, &caller, "no-dot", "n1", app_target(crm)).await),
        (DenyReason::SourceRevoked, Some("revoked".into()))
    );
    assert_eq!(
        invite_denial(app_login(&hub, &caller, &app_login_code("ei-app", "wrong"), "n1", app_target(crm)).await),
        (DenyReason::CredentialState, Some("link_replaced".into()))
    );

    let result = app_login(&hub, &caller, &code, "n1", app_target(crm)).await;
    let Ok(AppAccessTokenLoginResult::Issued { user_id, token_pair }) = result else {
        panic!("expected an issued pair, got {result:?}");
    };
    assert_eq!(user_id, customer);
    let session = decoded(&token_pair.session_token);
    assert_eq!(token_auth_method(&session), Some(AuthMethod::AppAccessToken));
    assert_eq!(
        ceiling_of(&token_pair.session_token),
        SessionCeiling::restricted(app_login_scopes())
    );
    let claims = validate_verify_hub_token_claims(&session, TokenUse::Session).unwrap();
    assert_eq!(claims.target, app_target(crm));
    let family = hub
        .families()
        .get(&session_key_of(&token_pair.refresh_token))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        family.source,
        Some(SessionSource::AppLogin {
            app_instance_id: crm.into(),
            invite_id: "ei-app".into(),
            version: 1
        })
    );
    // Same nonce: the same pair again. Another nonce: refused.
    let again = issued_pair(app_login(&hub, &caller, &code, "n1", app_target(crm)).await);
    assert_eq!(again.session_token, token_pair.session_token);
    assert_eq!(
        invite_denial(app_login(&hub, &caller, &code, "n2", app_target(crm)).await),
        (DenyReason::CredentialState, Some("nonce_mismatch".into()))
    );
    // Refresh works although no availability policy opens the App to this account.
    let pair = hub.handle_refresh_token(&token_pair.refresh_token).await.unwrap();
    // The owner switches App login off: refresh is refused and the family ends.
    zone.set_app_login(crm, false);
    let error = hub.handle_refresh_token(&pair.refresh_token).await.unwrap_err();
    assert_eq!(
        denial_reason(&error),
        Some((DenyReason::SourceRevoked, Some("app_login_disabled".into())))
    );
    assert!(hub
        .families()
        .get(&session_key_of(&pair.refresh_token))
        .await
        .unwrap()
        .is_none());
    // A fresh code while the switch is off is refused too.
    zone.put_invite(app_code_record("ei-app2", &customer, "c0de2", crm, now));
    assert_eq!(
        invite_denial(app_login(&hub, &caller, &app_login_code("ei-app2", "c0de2"), "n1", app_target(crm)).await),
        (DenyReason::SourceRevoked, Some("app_login_disabled".into()))
    );
    zone.set_app_login(crm, true);
    let second = issued_pair(app_login(&hub, &caller, &app_login_code("ei-app2", "c0de2"), "n1", app_target(crm)).await);
    // A consumed record (as Control Panel marks it) is refused with its own detail.
    zone.update_invite("ei-app2", |invite| {
        invite.credential.state = InviteCredentialState::Consumed
    });
    assert_eq!(
        invite_denial(app_login(&hub, &caller, &app_login_code("ei-app2", "c0de2"), "n9", app_target(crm)).await),
        (DenyReason::CredentialState, Some("nonce_mismatch".into()))
    );
    // Revoking by App instance ends every family it signed in.
    assert_eq!(
        hub.handle_revoke_families(
            Some(&caller),
            RevokeFamiliesRequest {
                subject: customer.clone(),
                source_app_instance_id: Some(crm.into()),
                ..Default::default()
            }
        )
        .await
        .unwrap(),
        RevokeFamiliesResult { revoked: 1 }
    );
    assert!(hub.handle_refresh_token(&second.refresh_token).await.is_err());
    // Only Control Panel may call it.
    assert!(matches!(
        hub.handle_login_by_app_access_token(
            None,
            AppAccessTokenLoginRequest {
                code: code.clone(),
                nonce: "n1".into(),
                target: app_target(crm)
            }
        )
        .await,
        Err(RPCErrors::NoPermission(_))
    ));
}

#[tokio::test]
async fn revoke_families_spares_the_current_session() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let caller = cp_caller().await;
    let now = buckyos_get_unix_timestamp();
    let acme = unique_user("acme");
    zone.add_user(&acme, UserType::Limited, None);
    zone.put_invite(invite_record("ei-a", &acme, "a", now));
    zone.put_invite(invite_record("ei-b", &acme, "b", now));
    let current = issued_pair(invite_login(&hub, &caller, "ei-a", "a").await);
    let other = issued_pair(invite_login(&hub, &caller, "ei-a", "a").await);
    let third = issued_pair(invite_login(&hub, &caller, "ei-b", "b").await);

    // First password: the account now signs in by password too.
    zone.update_user(&acme, |user| {
        user.password_state = PasswordState::Set;
        user.password = "stored".into();
    });
    let nonce = login_nonce();
    let by_password = hub
        .handle_login_by_password(
            &acme,
            &password_proof("stored", nonce),
            &system_target("control-panel"),
            nonce,
        )
        .await
        .unwrap();

    let request = RevokeFamiliesRequest {
        subject: acme.clone(),
        auth_method: Some(AuthMethod::ExclusiveInvite),
        source_invite_id: None,
        source_app_instance_id: None,
        except_session_token: Some(current.session_token.clone()),
    };
    for denied_caller in [None, Some(current.session_token.as_str())] {
        assert!(matches!(
            hub.handle_revoke_families(denied_caller, request.clone())
                .await,
            Err(RPCErrors::NoPermission(_))
        ));
    }
    assert_eq!(
        hub.handle_revoke_families(Some(&caller), request)
            .await
            .unwrap(),
        RevokeFamiliesResult { revoked: 2 }
    );
    let current = hub
        .handle_refresh_token(&current.refresh_token)
        .await
        .unwrap();
    assert!(hub
        .handle_refresh_token(&other.refresh_token)
        .await
        .is_err());
    assert!(hub
        .handle_refresh_token(&third.refresh_token)
        .await
        .is_err());
    let by_password = hub
        .handle_refresh_token(&by_password.refresh_token)
        .await
        .unwrap();

    let by_invite = RevokeFamiliesRequest {
        subject: acme.clone(),
        source_invite_id: Some("ei-a".into()),
        ..Default::default()
    };
    assert_eq!(
        hub.handle_revoke_families(Some(&caller), by_invite)
            .await
            .unwrap(),
        RevokeFamiliesResult { revoked: 1 }
    );
    assert!(hub
        .handle_refresh_token(&current.refresh_token)
        .await
        .is_err());
    assert!(hub
        .handle_refresh_token(&by_password.refresh_token)
        .await
        .is_ok());
}

#[tokio::test]
async fn delegate_accepts_only_the_control_panel_service_as_caller() {
    let private_key = setup_test_environment().await;
    let (handler, zone) = test_hub();
    let user = unique_user("caller");
    zone.add_user(&user, UserType::User, Some("pw"));
    let desktop = assertion_login(&handler, &user).await;
    let notes = app_target("notes@bob");
    let (device_assertion, _) =
        generate_service_login_assertion("ood1", "control-panel", "ood1", &private_key)
            .unwrap();
    let mut sudo_service = decoded(&cp_caller().await);
    sudo_service.sudo = true;
    let sudo_service = signed_verify_hub_token(sudo_service).await;
    let user_app_session = signed_session("alice", SessionPrincipalKind::User, notes.clone())
        .await
        .to_string();

    for caller in [
        None,
        Some(desktop.session_token.clone()),
        Some(desktop.refresh_token.clone()),
        Some(service_session("task-manager", SessionPrincipalKind::System).await),
        Some(service_session("control-panel", SessionPrincipalKind::App).await),
        Some(user_app_session),
        Some(device_assertion),
        Some(sudo_service),
        Some("not-a-jwt".to_string()),
    ] {
        let result = handler
            .handle_delegate_user_session(
                caller.as_deref(),
                desktop.session_token.as_str(),
                &notes,
            )
            .await;
        assert!(
            matches!(result, Err(RPCErrors::NoPermission(_))),
            "caller {caller:?} must be refused, got {result:?}"
        );
    }

    for principal_kind in [SessionPrincipalKind::System, SessionPrincipalKind::Device] {
        let caller = service_session("control-panel", principal_kind).await;
        let result = handler
            .handle_delegate_user_session(Some(caller.as_str()), "not-a-jwt", &notes)
            .await;
        assert!(
            matches!(result, Ok(DelegateUserSessionResult::SourceInactive)),
            "{principal_kind:?} control-panel caller must pass, got {result:?}"
        );
    }
}

#[tokio::test]
async fn delegate_rejects_sources_that_are_not_live_control_panel_user_sessions() {
    setup_test_environment().await;
    let (handler, zone) = test_hub();
    let user = unique_user("source");
    zone.add_user(&user, UserType::User, Some("pw"));
    let desktop = assertion_login(&handler, &user).await;
    let caller = cp_caller().await;
    let notes = app_target("notes@bob");
    let delegate = |source: String, target: AuthTarget| {
        let handler = handler.clone();
        let caller = caller.clone();
        async move {
            handler
                .handle_delegate_user_session(Some(caller.as_str()), source.as_str(), &target)
                .await
        }
    };

    assert!(matches!(
        delegate(
            desktop.session_token.clone(),
            system_target("system-config")
        )
        .await,
        Err(RPCErrors::NoPermission(_))
    ));

    let mut expired = decoded(&desktop.session_token);
    expired.exp = Some(buckyos_get_unix_timestamp() - 600);
    let expired = signed_verify_hub_token(expired).await;
    let forged = {
        let mut parts = desktop.session_token.split('.');
        let (header, payload, signature) = (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        let mut claims: Value = serde_json::from_slice(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(payload)
                .unwrap(),
        )
        .unwrap();
        claims["sub"] = Value::from("mallory");
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&claims).unwrap());
        format!("{header}.{payload}.{signature}")
    };
    for source in ["not-a-jwt".to_string(), expired, forged] {
        assert!(matches!(
            delegate(source, notes.clone()).await,
            Ok(DelegateUserSessionResult::SourceInactive)
        ));
    }

    let app_session = signed_session(
        &user,
        SessionPrincipalKind::User,
        app_target("control-panel@alice"),
    )
    .await
    .to_string();
    let mut sudo = decoded(&desktop.session_token);
    sudo.sudo = true;
    let sudo = signed_verify_hub_token(sudo).await;
    for source in [
        desktop.refresh_token.clone(),
        app_session,
        sudo,
        service_session("control-panel", SessionPrincipalKind::System).await,
        service_session("control-panel", SessionPrincipalKind::Device).await,
    ] {
        let result = delegate(source, notes.clone()).await;
        assert!(
            matches!(result, Err(RPCErrors::InvalidToken(_))),
            "got {result:?}"
        );
    }

    assert!(handler
        .handle_logout(desktop.refresh_token.as_str())
        .await
        .unwrap());
    assert!(matches!(
        delegate(desktop.session_token.clone(), notes.clone()).await,
        Ok(DelegateUserSessionResult::SourceInactive)
    ));
}

#[tokio::test]
async fn delegate_issues_the_aiworkspace_and_desktop_system_targets_and_no_other() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let caller = cp_caller().await;
    let user = unique_user("aiws");
    zone.add_user(&user, UserType::User, Some("pw"));
    let desktop = assertion_login(&hub, &user).await;
    // AI Workspace pages live on `aiws-<id>.<zone>` and get their session the way an App does (内核架构改进 D21);
    // the Desktop on `sys.<zone>` gets one from a session signed in on the Zone root.
    for service in ["aiworkspace", "control-panel"] {
        let issued = hub
            .handle_delegate_user_session(
                Some(caller.as_str()),
                desktop.session_token.as_str(),
                &system_target(service),
            )
            .await
            .unwrap();
        let DelegateUserSessionResult::Issued(pair) = issued else { panic!("{service}: expected an issued pair, got {issued:?}") };
        let claims = validate_verify_hub_token_claims(&decoded(&pair.session_token), TokenUse::Session).unwrap();
        assert_eq!(claims.target, system_target(service));
        assert_eq!(decoded(&pair.session_token).sub.as_deref(), Some(user.as_str()));
    }
    // the other interactive system targets are never delegated
    for service in ["kernel", "system-config", "messagehub"] {
        let result = hub
            .handle_delegate_user_session(
                Some(caller.as_str()),
                desktop.session_token.as_str(),
                &system_target(service),
            )
            .await;
        assert!(matches!(result, Err(RPCErrors::NoPermission(_))), "{service}: {result:?}");
    }
}

#[tokio::test]
async fn delegation_keeps_the_source_ceiling_and_restricted_children_die_with_it() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let caller = cp_caller().await;
    let notes = app_target("notes@bob");
    let delegate = |source: String, target: AuthTarget| {
        let hub = hub.clone();
        let caller = caller.clone();
        async move {
            hub.handle_delegate_user_session(Some(caller.as_str()), source.as_str(), &target)
                .await
                .unwrap()
        }
    };
    let issued = |result: DelegateUserSessionResult| match result {
        DelegateUserSessionResult::Issued(pair) => pair,
        other => panic!("expected an issued pair, got {other:?}"),
    };

    // Unrestricted: independent of the source, which stays live across its refresh.
    let user = unique_user("ulla");
    zone.add_user(&user, UserType::User, Some("pw"));
    zone.allow_app(&user, "notes@bob");
    let desktop = assertion_login(&hub, &user).await;
    let refreshed = hub
        .handle_refresh_token(&desktop.refresh_token)
        .await
        .unwrap();
    let app = issued(delegate(desktop.session_token.clone(), notes.clone()).await);
    let child = hub
        .families()
        .get(&session_key_of(&app.refresh_token))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child.parent_key, None);
    assert!(!child.session.claims.restricted);
    assert_eq!(
        token_auth_method(&decoded(&app.session_token)),
        Some(AuthMethod::Assertion)
    );
    assert!(matches!(
        delegate(desktop.session_token.clone(), app_target("mail@bob")).await,
        DelegateUserSessionResult::AccessDenied
    ));
    assert!(hub.handle_logout(&refreshed.refresh_token).await.unwrap());
    assert!(hub.handle_refresh_token(&app.refresh_token).await.is_ok());
    assert!(matches!(
        delegate(desktop.session_token.clone(), notes.clone()).await,
        DelegateUserSessionResult::SourceInactive
    ));

    // Restricted: the child carries the source ceiling and depends on the source family.
    let acme = unique_user("acme");
    zone.add_user(&acme, UserType::Limited, None);
    zone.allow_app(&acme, "notes@bob");
    zone.put_invite(invite_record(
        "ei-d",
        &acme,
        "s3cret",
        buckyos_get_unix_timestamp(),
    ));
    let desktop = issued_pair(invite_login(&hub, &caller, "ei-d", "s3cret").await);
    let source_key = session_key_of(&desktop.refresh_token);
    let app = issued(delegate(desktop.session_token.clone(), notes.clone()).await);
    let app_key = session_key_of(&app.refresh_token);
    let child = hub.families().get(&app_key).await.unwrap().unwrap();
    assert_eq!(child.parent_key.as_deref(), Some(source_key.as_str()));
    assert_eq!(
        child.source,
        Some(SessionSource::ExclusiveInvite {
            invite_id: "ei-d".into(),
            version: 1
        })
    );
    assert_eq!(
        ceiling_of(&app.session_token),
        SessionCeiling::for_user_type(UserType::Limited)
    );
    assert_eq!(
        token_auth_method(&decoded(&app.session_token)),
        Some(AuthMethod::ExclusiveInvite)
    );
    let app = hub.handle_refresh_token(&app.refresh_token).await.unwrap();
    assert!(hub.handle_logout(&desktop.refresh_token).await.unwrap());
    assert!(hub.families().get(&app_key).await.unwrap().is_none());
    assert!(hub.handle_refresh_token(&app.refresh_token).await.is_err());

    // A downgraded source delegates a restricted, dependent child.
    let vic = unique_user("vic");
    zone.add_user(&vic, UserType::User, Some("pw"));
    zone.allow_app(&vic, "notes@bob");
    let desktop = assertion_login(&hub, &vic).await;
    zone.update_user(&vic, |user| user.user_type = UserType::Limited);
    let app = issued(delegate(desktop.session_token.clone(), notes.clone()).await);
    let child = hub
        .families()
        .get(&session_key_of(&app.refresh_token))
        .await
        .unwrap()
        .unwrap();
    assert!(child.session.claims.restricted);
    assert_eq!(
        child.parent_key,
        Some(session_key_of(&desktop.refresh_token))
    );

    // A restricted child whose parent row is gone is refused on refresh.
    let mut orphan = child.clone();
    orphan.session.session_id = rand::thread_rng().gen();
    orphan.parent_key = Some("missing-parent".into());
    let orphan_pair = sign_pair(&orphan.session, &orphan.stamp).await.unwrap();
    hub.families().insert(&orphan).await.unwrap();
    assert!(hub
        .handle_refresh_token(&orphan_pair.refresh_token)
        .await
        .is_err());
    assert!(hub.families().get(&orphan.key()).await.unwrap().is_none());
}

// ─── DID federation ───────────────────────────────────────────────────

const REDIRECT_URI: &str = "https://b.example/sso/did_callback";

struct Federation {
    canonical: VerifyHubServer,
    canonical_zone: Arc<MemoryDirectory>,
    target: VerifyHubServer,
    target_zone: Arc<MemoryDirectory>,
    peer: Arc<InProcessCanonical>,
    caller: String,
}

async fn federation() -> Federation {
    setup_test_environment().await;
    let canonical_zone = MemoryDirectory::new("did:bns:zonea");
    for (user, user_type, did) in [
        ("alice", UserType::User, "did:bns:alice"),
        ("carol", UserType::Limited, "did:bns:carol"),
    ] {
        canonical_zone.add_user(user, user_type, Some("pw"));
        canonical_zone.set_doc(user, did, Some("did:bns:zonea"));
    }
    let canonical = hub_with(canonical_zone.clone(), Arc::new(UnreachableCanonical));
    let peer = Arc::new(InProcessCanonical {
        hosts: HashMap::from([("did:bns:alice".to_string(), "a.example".to_string())]),
        hub: canonical.clone(),
        exchanges: std::sync::Mutex::new(Vec::new()),
    });
    let target_zone = MemoryDirectory::new("did:bns:zoneb");
    let target = hub_with(target_zone.clone(), peer.clone());
    Federation {
        canonical,
        canonical_zone,
        target,
        target_zone,
        peer,
        caller: cp_caller().await,
    }
}

impl Federation {
    async fn issue(
        &self,
        user_id: &str,
        did: &str,
        client_zone: &str,
        verifier: &str,
    ) -> Result<IssueFederationCodeResult> {
        self.canonical
            .handle_issue_federation_code(
                Some(&self.caller),
                IssueFederationCodeRequest {
                    user_id: user_id.to_string(),
                    did: did.to_string(),
                    client_zone: client_zone.to_string(),
                    redirect_uri: REDIRECT_URI.to_string(),
                    nonce: "n-1".to_string(),
                    code_challenge: pkce_s256(verifier),
                    profile: FederationProfile {
                        show_name: "Alice".to_string(),
                        avatar: None,
                    },
                },
            )
            .await
    }

    async fn code(&self, verifier: &str) -> String {
        self.issue("alice", "did:bns:alice", "did:bns:zoneb", verifier)
            .await
            .unwrap()
            .code
    }

    async fn login(
        &self,
        did: &str,
        code: &str,
        verifier: &str,
    ) -> LoginByRemoteVerifyHubResult {
        self.login_with(did, code, verifier, false).await
    }

    async fn login_with(
        &self,
        did: &str,
        code: &str,
        verifier: &str,
        proof_if_unknown: bool,
    ) -> LoginByRemoteVerifyHubResult {
        self.target
            .handle_login_by_remote_verify_hub(
                Some(&self.caller),
                LoginByRemoteVerifyHubRequest {
                    proof_only: false,
                    proof_if_unknown,
                    did: did.to_string(),
                    code: code.to_string(),
                    code_verifier: verifier.to_string(),
                    nonce: "n-1".to_string(),
                    redirect_uri: REDIRECT_URI.to_string(),
                    target: system_target("control-panel"),
                },
            )
            .await
            .unwrap()
    }
}

fn remote_denial(result: LoginByRemoteVerifyHubResult) -> (DenyReason, Option<String>) {
    match result {
        LoginByRemoteVerifyHubResult::Denied { denial } => (denial.reason, denial.detail),
        other => panic!("expected a denial, got {other:?}"),
    }
}

#[tokio::test]
async fn did_login_proves_external_identity_without_issuing_root_session() {
    let fed = federation().await;
    let issued = fed
        .issue("alice", "did:bns:alice", "did:bns:zoneb", "v-1")
        .await
        .unwrap();
    assert!(issued.code.starts_with("fc-"));
    assert_eq!(issued.expires_in, FEDERATION_CODE_TTL_SECONDS);

    assert_eq!(remote_denial(fed.login("did:bns:alice", &issued.code, "v-1").await).0, DenyReason::ResourceGrantMissing);
    assert_eq!(fed.peer.exchanges.lock().unwrap().as_slice(), &[("a.example".into(),false)]);
    let proof = fed.target.handle_login_by_remote_verify_hub(Some(&fed.caller),LoginByRemoteVerifyHubRequest {
        proof_only:true,proof_if_unknown:false,did:"did:bns:alice".into(),code:fed.code("v-proof").await,code_verifier:"v-proof".into(),nonce:"n-1".into(),
        redirect_uri:REDIRECT_URI.into(),target:system_target("control-panel")
    }).await.unwrap();
    assert!(matches!(proof,LoginByRemoteVerifyHubResult::Verified {did,user_id:None,..} if did=="did:bns:alice"));

    let invalid_code = (
        DenyReason::CredentialState,
        Some("invalid_code".to_string()),
    );
    // Replay: the code was consumed.
    assert_eq!(
        remote_denial(fed.login("did:bns:alice", &issued.code, "v-1").await),
        invalid_code
    );
    // Wrong verifier, and the failed attempt burns the code.
    let code = fed.code("v-2").await;
    assert_eq!(
        remote_denial(fed.login("did:bns:alice", &code, "wrong").await),
        invalid_code
    );
    assert_eq!(
        remote_denial(fed.login("did:bns:alice", &code, "v-2").await),
        invalid_code
    );
    // A code issued for another target zone.
    let code = fed
        .issue("alice", "did:bns:alice", "did:bns:zonec", "v-3")
        .await
        .unwrap()
        .code;
    assert_eq!(
        remote_denial(fed.login("did:bns:alice", &code, "v-3").await),
        invalid_code
    );
    // The assertion must answer this login's nonce.
    let code = fed.code("v-4").await;
    let result = fed
        .target
        .handle_login_by_remote_verify_hub(
            Some(&fed.caller),
            LoginByRemoteVerifyHubRequest {
                proof_only: false,
                proof_if_unknown: false,
                did: "did:bns:alice".into(),
                code,
                code_verifier: "v-4".into(),
                nonce: "other".into(),
                redirect_uri: REDIRECT_URI.into(),
                target: system_target("control-panel"),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        remote_denial(result),
        (
            DenyReason::CredentialState,
            Some("assertion_mismatch".into())
        )
    );

    // Development HTTP exchange only when the Zone setting allows it.
    fed.target_zone.data().sso.dev_federation_http = true;
    let code = fed.code("v-5").await;
    assert!(matches!(
        fed.login("did:bns:alice", &code, "v-5").await,
        LoginByRemoteVerifyHubResult::Denied { .. }
    ));
    assert_eq!(
        fed.peer.exchanges.lock().unwrap().last(),
        Some(&("a.example".to_string(), true))
    );

    assert!(matches!(
        fed.login("did:bns:nobody", "fc-x", "v").await,
        LoginByRemoteVerifyHubResult::CanonicalUnavailable
    ));
    fed.target_zone.data().sso.did_login_enabled = false;
    assert_eq!(
        remote_denial(fed.login("did:bns:alice", "fc-x", "v").await).0,
        DenyReason::ZoneMethodDisabled
    );

    let request = LoginByRemoteVerifyHubRequest {
        proof_only: false,
        proof_if_unknown: false,
        did: "did:bns:alice".into(),
        code: "fc-x".into(),
        code_verifier: "v".into(),
        nonce: "n-1".into(),
        redirect_uri: REDIRECT_URI.into(),
        target: app_target("notes@bob"),
    };
    assert!(matches!(
        fed.target
            .handle_login_by_remote_verify_hub(Some(&fed.caller), request.clone())
            .await,
        Err(RPCErrors::ParseRequestError(_))
    ));
    assert!(matches!(
        fed.target
            .handle_login_by_remote_verify_hub(Some("invalid-caller"), request)
            .await,
        Err(_)
    ));
}

#[tokio::test]
async fn workspace_did_login_proves_an_unknown_did_and_still_logs_in_accounts() {
    let fed = federation().await;
    let code = fed.code("v-w1").await;
    assert!(matches!(
        fed.login_with("did:bns:alice", &code, "v-w1", true).await,
        LoginByRemoteVerifyHubResult::Verified { did, user_id: None, .. } if did == "did:bns:alice"
    ));

    fed.target_zone.add_user("alice-b", UserType::User, Some("pw"));
    fed.target_zone
        .set_doc("alice-b", "did:bns:alice", Some("did:bns:zonea"));
    let code = fed.code("v-w2").await;
    let LoginByRemoteVerifyHubResult::Issued { user_id, token_pair, .. } =
        fed.login_with("did:bns:alice", &code, "v-w2", true).await
    else {
        panic!("an account is logged in as usual");
    };
    assert_eq!(user_id.as_deref(), Some("alice-b"));
    assert!(!token_is_external(&decoded(&token_pair.session_token)));

    fed.target_zone.update_user("alice-b", |user| {
        user.state = UserState::Suspended("t".into())
    });
    let code = fed.code("v-w3").await;
    assert_eq!(
        remote_denial(fed.login_with("did:bns:alice", &code, "v-w3", true).await).0,
        DenyReason::AccountState
    );
}

#[tokio::test]
async fn oauth_binding_and_password_issue_the_same_home_account() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let caller = cp_caller().await;
    let target = system_target("control-panel");
    let user = unique_user("oauth");
    let local_did = format!("did:web:{user}.zone.example");
    zone.add_user(&user, UserType::User, Some("stored-password"));
    zone.set_doc(&user, &local_did, Some("did:bns:zone"));
    let google = serde_json::from_value(json!({
        "id":"google", "display_name":"Google", "kind":"google", "enabled":true,
        "client_id":"test", "secret_ref":"fixture", "issuer":"https://accounts.google.com"
    })).unwrap();
    zone.data().sso.oauth_sources.push(google);
    let request = OAuthAccountLogin {
        source_id: "google".into(), issuer: "https://accounts.google.com".into(),
        sub: "verified-test-subject".into(), user_id: user.clone(),
    };
    let login = async |request: OAuthAccountLogin| hub.handle_login_by_oauth_account(Some(&caller),request).await;
    assert!(login(request.clone()).await.is_err());
    zone.data().oauth_bindings.insert((request.issuer.clone(), request.sub.clone()), user.clone());
    let oauth = login(request.clone()).await.unwrap();
    let nonce = login_nonce();
    let password = hub.handle_login_by_password(&user, &password_proof("stored-password", nonce), &target, nonce).await.unwrap();
    for token in [&oauth.session_token, &password.session_token] {
        let claims = decoded(token);
        assert_eq!(claims.sub.as_deref(), Some(user.as_str()));
        assert!(!token_is_external(&claims));
        assert_eq!(ceiling_of(token), SessionCeiling::for_user_type(UserType::User));
        assert!(hub.handle_verify_token(token, Some(target.clone())).await.unwrap());
    }
    assert_eq!(token_auth_method(&decoded(&oauth.session_token)),Some(AuthMethod::OAuth));
    assert_eq!(decoded(&oauth.session_token).extra["oauth_source_id"], "google");
    assert_eq!(token_auth_method(&decoded(&password.session_token)),Some(AuthMethod::Password));
    assert!(login(OAuthAccountLogin {sub:"replacement".into(), ..request.clone()}).await.is_err());
    assert!(login(OAuthAccountLogin {user_id:"another".into(), ..request.clone()}).await.is_err());
    zone.data().sso.oauth_sources[0].enabled = false;
    assert!(login(request.clone()).await.is_err());
    zone.data().sso.oauth_sources[0].enabled = true;
    zone.update_user(&user, |settings| settings.state = UserState::Suspended("test suspension".into()));
    assert!(login(request).await.is_err());
}

#[tokio::test]
async fn share_session_is_revocable_and_bound_to_one_instance() {
    let fed = federation().await;
    let target = app_target("notes@bob");
    let other = app_target("notes@carol");
    let grant = (
        "inv-01".to_owned(),
        "did:bns:alice".to_owned(),
        target.canonical_key(),
    );
    fed.target_zone.data().resource_grants.insert(grant.clone());
    let request = ResourceSessionRequest {
        invite_id: grant.0.clone(),
        did: grant.1.clone(),
        target: target.clone(),
        auth_method: AuthMethod::DidFederation,
        oauth_source_id: None,
        parent_session: None,
    };
    let pair = fed
        .target
        .handle_issue_resource_share_session(Some(&fed.caller), request.clone())
        .await
        .unwrap();
    assert!(token_is_external(&decoded(&pair.session_token)));
    assert_eq!(
        decoded(&pair.session_token).extra["resource_share_did"],
        "did:bns:alice"
    );
    assert!(fed
        .target
        .handle_verify_token(&pair.session_token, Some(target.clone()))
        .await
        .unwrap());
    assert!(fed
        .target
        .handle_verify_token(&pair.session_token, Some(other.clone()))
        .await
        .is_err());
    assert!(fed
        .target
        .handle_issue_resource_share_session(
            Some(&fed.caller),
            ResourceSessionRequest {
                target: other,
                ..request
            }
        )
        .await
        .is_err());
    fed.target_zone.data().resource_grants.remove(&grant);
    assert!(fed
        .target
        .handle_verify_token(&pair.session_token, Some(target))
        .await
        .is_err());
    assert!(fed
        .target
        .handle_refresh_token(&pair.refresh_token)
        .await
        .is_err());
}

#[tokio::test]
async fn delegate_external_workspace_session_preserves_identity_scope_and_lifetime() {
    let fed = federation().await;
    let did = "did:bns:alice";
    // Existing, already authorized restricted source families still delegate within their ceiling.
    let token_pair = fed.target.issue_family(SessionSubject {
        subject:did.into(), principal_kind:SessionPrincipalKind::User, target: system_target("control-panel"),
        session_id: 11001, claims:FamilyClaims::external(AuthMethod::DidFederation),
    },Some(SessionSource::DidFederation{canonical_host:"a.example".into()}),Some(buckyos_get_unix_timestamp()+300)).await.unwrap();
    let workspace = system_target(AIWORKSPACE_UNIQUE_ID);
    let delegate = async |target: &AuthTarget| {
        fed.target
            .handle_delegate_user_session(Some(&fed.caller), &token_pair.session_token, target)
            .await
    };
    assert!(matches!(
        delegate(&app_target("notes@bob")).await.unwrap(),
        DelegateUserSessionResult::AccessDenied
    ));
    assert!(matches!(
        delegate(&system_target("nfs-server")).await,
        Err(RPCErrors::NoPermission(_))
    ));
    let DelegateUserSessionResult::Issued(child) = delegate(&workspace).await.unwrap() else {
        panic!("expected a workspace session");
    };
    let families = fed.target.families();
    let parent = families
        .get(&session_key_of(&token_pair.refresh_token))
        .await
        .unwrap()
        .unwrap();
    let delegated = families
        .get(&session_key_of(&child.refresh_token))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(delegated.parent_key, Some(parent.key()));
    assert_eq!(delegated.absolute_exp, parent.absolute_exp);
    assert_eq!(delegated.source, parent.source);
    let refreshed = fed
        .target
        .handle_refresh_token(&child.refresh_token)
        .await
        .unwrap();
    for pair in [&child, &refreshed] {
        for raw in [&pair.session_token, &pair.refresh_token] {
            let token = decoded(raw);
            assert_eq!(token_auth_target(&token).unwrap(), workspace);
            assert_eq!(token.sub.as_deref(), Some(did));
            assert_eq!(token_auth_method(&token), Some(AuthMethod::DidFederation));
            assert!(token_is_external(&token));
            assert_eq!(
                ceiling_of(raw),
                SessionCeiling::restricted([SessionScope::AiWorkspace])
            );
        }
    }
    assert!(fed
        .target
        .handle_logout(&token_pair.refresh_token)
        .await
        .unwrap());
    assert!(fed
        .target
        .handle_refresh_token(&refreshed.refresh_token)
        .await
        .is_err());
}

#[tokio::test]
async fn delegate_external_workspace_requires_workspace_scope() {
    setup_test_environment().await;
    let (hub, _) = test_hub();
    let session = SessionSubject {
        subject: "did:bns:alice".into(),
        principal_kind: SessionPrincipalKind::User,
        target: system_target("control-panel"),
        session_id: rand::thread_rng().gen(),
        claims: FamilyClaims::external(AuthMethod::DidFederation)
            .narrowed(&SessionCeiling::restricted([SessionScope::MsgGroup])),
    };
    let root = hub.issue_family(session, None, None).await.unwrap();
    let result = hub
        .handle_delegate_user_session(
            Some(&cp_caller().await),
            &root.session_token,
            &system_target(AIWORKSPACE_UNIQUE_ID),
        )
        .await
        .unwrap();
    assert!(matches!(result, DelegateUserSessionResult::AccessDenied));
}

#[tokio::test]
async fn did_login_maps_onboarded_accounts_and_canonical_refuses_ineligible_ones() {
    let fed = federation().await;
    fed.target_zone
        .add_user("alice-b", UserType::Limited, Some("pw"));
    fed.target_zone
        .set_doc("alice-b", "did:bns:alice", Some("did:bns:zonea"));
    fed.target_zone.add_user("root", UserType::Root, Some("pw"));
    fed.target_zone.set_doc("root", "did:bns:alice", None);

    let code = fed.code("v-1").await;
    let LoginByRemoteVerifyHubResult::Issued {
        user_id,
        token_pair,
        ..
    } = fed.login("did:bns:alice", &code, "v-1").await
    else {
        panic!("expected an account session");
    };
    assert_eq!(user_id.as_deref(), Some("alice-b"));
    let session = decoded(&token_pair.session_token);
    assert_eq!(session.sub.as_deref(), Some("alice-b"));
    assert!(!token_is_external(&session));
    assert_eq!(token_auth_method(&session), Some(AuthMethod::DidFederation));
    assert_eq!(
        ceiling_of(&token_pair.session_token),
        SessionCeiling::for_user_type(UserType::Limited)
    );
    assert!(fed
        .target
        .handle_refresh_token(&token_pair.refresh_token)
        .await
        .is_ok());

    // A suspended account is not replaced by an External session.
    fed.target_zone.update_user("alice-b", |user| {
        user.state = UserState::Suspended("t".into())
    });
    let code = fed.code("v-2").await;
    assert_eq!(
        remote_denial(fed.login("did:bns:alice", &code, "v-2").await).0,
        DenyReason::AccountState
    );

    // Canonical side: only Active Admin / User accounts of this zone, for their own DID.
    let refused = |result: Result<IssueFederationCodeResult>| {
        denial_reason(&result.unwrap_err()).unwrap()
    };
    assert_eq!(
        refused(
            fed.issue("carol", "did:bns:carol", "did:bns:zoneb", "v")
                .await
        ),
        (DenyReason::SessionKindNotAllowed, None)
    );
    assert_eq!(
        refused(
            fed.issue("alice", "did:bns:mallory", "did:bns:zoneb", "v")
                .await
        ),
        (
            DenyReason::SessionKindNotAllowed,
            Some("did_mismatch".into())
        )
    );
    fed.canonical_zone
        .set_doc("alice", "did:bns:alice", Some("did:bns:zonec"));
    assert_eq!(
        refused(
            fed.issue("alice", "did:bns:alice", "did:bns:zoneb", "v")
                .await
        ),
        (
            DenyReason::SessionKindNotAllowed,
            Some("not_canonical_zone".into())
        )
    );
    fed.canonical_zone.update_user("alice", |user| {
        user.state = UserState::Suspended("t".into())
    });
    assert_eq!(
        refused(
            fed.issue("alice", "did:bns:alice", "did:bns:zoneb", "v")
                .await
        ),
        (DenyReason::AccountState, None)
    );
    assert!(matches!(
        fed.canonical
            .handle_issue_federation_code(
                None,
                IssueFederationCodeRequest {
                    user_id: "alice".into(),
                    did: "did:bns:alice".into(),
                    client_zone: "did:bns:zoneb".into(),
                    redirect_uri: REDIRECT_URI.into(),
                    nonce: "n".into(),
                    code_challenge: pkce_s256("v"),
                    profile: FederationProfile::default(),
                },
            )
            .await,
        Err(RPCErrors::NoPermission(_))
    ));
}

// ─── cross-Zone login (跨Zone登录断言契约 §4) ──────────────────────────

const PEER_KEY: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const PEER_X: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

fn peer_device_doc(id: &str, zone: &str) -> Value {
    json!({
        "id": id,
        "verificationMethod": [{"type": "Ed25519VerificationKey2020", "id": "#main_key", "controller": id,
            "publicKeyJwk": {"kty": "OKP", "crv": "Ed25519", "x": PEER_X}}],
        "authentication": ["#main_key"],
        "exp": 4102444800u64, "iat": 1,
        "zone_did": zone, "owner": zone, "device_type": "ood", "name": "ood1"
    })
}

fn cross_zone_hub() -> VerifyHubServer {
    cross_zone_hub_with(MemoryDirectory::new("did:web:alice.example"))
}

fn cross_zone_hub_with(zone: Arc<MemoryDirectory>) -> VerifyHubServer {
    let did = |value: &str| DID::from_str(value).unwrap();
    let resolver = StaticCustodyResolver::default()
        .with_doc(&did("did:web:ood1.bob.example"), Some(DidDocType::Device),
            peer_device_doc("did:web:ood1.bob.example", "did:web:bob.example"))
        .with_doc(&did("did:web:gw.bob.example"), Some(DidDocType::Device),
            peer_device_doc("did:web:gw.bob.example", "did:web:bob.example"))
        .with_doc(&did("did:web:ood1.mallory.example"), Some(DidDocType::Device),
            peer_device_doc("did:web:ood1.mallory.example", "did:web:mallory.example"))
        .with_doc(&did("did:web:bob.example"), None,
            json!({"@context": "https://www.buckyos.org/ns/owner", "id": "did:web:bob.example"}));
    VerifyHubServer::with_custody(
        FamilyStore::open_in_memory().unwrap(),
        zone,
        Arc::new(UnreachableCanonical),
        Arc::new(resolver),
    )
}

fn cross_zone_assertion(device: &str, service: &str) -> String {
    let signer = DeviceSigner::new(
        DID::from_str(device).unwrap(),
        EncodingKey::from_ed_pem(PEER_KEY.as_bytes()).unwrap(),
    );
    sign_cross_zone_assertion(
        &signer,
        &DID::from_str("did:web:bob.example").unwrap(),
        &DID::from_str("did:web:alice.example").unwrap(),
        &system_target(service),
        Some("app.example"),
    )
    .unwrap()
}

fn login_error(result: Result<TokenPair>) -> CrossZoneLoginError {
    CrossZoneLoginError::from_rpc_error(&result.unwrap_err()).unwrap()
}

#[tokio::test]
async fn cross_zone_workspace_listing_cannot_open_a_workspace() {
    setup_test_environment().await;
    let hub = cross_zone_hub();
    let request = |scopes| CrossZoneLoginRequest {
        assertion: cross_zone_assertion("did:web:ood1.bob.example", "aiworkspace"),
        scopes,
    };
    let pair = hub.handle_login_by_cross_zone_assertion(request(vec![])).await.unwrap();
    assert_eq!(decoded(&pair.session_token).sub.as_deref(), Some("did:web:bob.example"));
    assert!(token_is_external(&decoded(&pair.session_token)));
    let expected = SessionCeiling::restricted([SessionScope::AiWorkspaceList]);
    assert_eq!(ceiling_of(&pair.session_token), expected);
    let renewed = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();
    assert_eq!(ceiling_of(&renewed.session_token), expected);
    assert_eq!(
        login_error(hub.handle_login_by_cross_zone_assertion(request(vec![SessionScope::AiWorkspace])).await),
        CrossZoneLoginError::TargetNotAllowed
    );
}

#[tokio::test]
async fn cross_zone_assertion_signs_a_narrow_external_family() {
    setup_test_environment().await;
    let hub = cross_zone_hub();
    let request = |assertion: String, scopes: Vec<SessionScope>| CrossZoneLoginRequest { assertion, scopes };
    let assertion = cross_zone_assertion("did:web:ood1.bob.example", "msg-center");
    let pair = hub
        .handle_login_by_cross_zone_assertion(request(assertion.clone(), vec![]))
        .await
        .unwrap();
    let token = decoded(&pair.session_token);
    assert_eq!(token.sub.as_deref(), Some("did:web:bob.example"));
    assert!(token_is_external(&token));
    assert_eq!(token_auth_method(&token), Some(AuthMethod::CrossZoneAssertion));
    assert_eq!(
        ceiling_of(&pair.session_token),
        SessionCeiling::restricted([SessionScope::MsgInbox, SessionScope::MsgGroup])
    );
    assert_eq!(token.extra[TOKEN_SRC_DEVICE_CLAIM], json!("did:web:ood1.bob.example"));
    assert_eq!(token.extra[TOKEN_SRC_APP_CLAIM], json!("app.example"));
    let claims = validate_verify_hub_token_claims(&token, TokenUse::Session).unwrap();
    assert_eq!(claims.target, system_target("msg-center"));
    // The family refreshes as any External one, keeping its claims.
    let refreshed = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();
    let refreshed = decoded(&refreshed.session_token);
    assert_eq!(refreshed.extra[TOKEN_SRC_DEVICE_CLAIM], json!("did:web:ood1.bob.example"));
    assert!(token_is_external(&refreshed));

    // One assertion, one login.
    assert_eq!(
        login_error(hub.handle_login_by_cross_zone_assertion(request(assertion, vec![])).await),
        CrossZoneLoginError::AssertionInvalid
    );
    // Scopes stay within the target's whitelist; other targets are refused.
    let fresh = || cross_zone_assertion("did:web:ood1.bob.example", "msg-center");
    let narrowed = hub
        .handle_login_by_cross_zone_assertion(request(fresh(), vec![SessionScope::MsgInbox]))
        .await
        .unwrap();
    assert_eq!(ceiling_of(&narrowed.session_token), SessionCeiling::restricted([SessionScope::MsgInbox]));
    assert_eq!(
        login_error(hub.handle_login_by_cross_zone_assertion(request(fresh(), vec![SessionScope::AccountSelf])).await),
        CrossZoneLoginError::TargetNotAllowed
    );
    assert_eq!(
        login_error(hub.handle_login_by_cross_zone_assertion(request(
            cross_zone_assertion("did:web:ood1.bob.example", "control-panel"), vec![])).await),
        CrossZoneLoginError::TargetNotAllowed
    );
    // Another Zone's device cannot speak for bob.
    assert_eq!(
        login_error(hub.handle_login_by_cross_zone_assertion(request(
            cross_zone_assertion("did:web:ood1.mallory.example", "msg-center"), vec![])).await),
        CrossZoneLoginError::CustodyRejected
    );
}

/// 方式 L of the AICC Provider TODO: bob's Zone owner DID, bound to an account here, signs
/// in to `aicc` as that account, held to `aicc` whatever its type.
#[tokio::test]
async fn cross_zone_aicc_login_signs_in_the_bound_account_only() {
    setup_test_environment().await;
    let zone = MemoryDirectory::new("did:web:alice.example");
    let hub = cross_zone_hub_with(zone.clone());
    const BOB: &str = "did:web:bob.example";
    let login = |service: &str, scopes: Vec<SessionScope>| {
        let assertion = cross_zone_assertion("did:web:ood1.bob.example", service);
        hub.handle_login_by_cross_zone_assertion(CrossZoneLoginRequest { assertion, scopes })
    };

    // Unknown: no account is bound to the DID, and no External session is issued.
    assert_eq!(login_error(login("aicc", vec![]).await), CrossZoneLoginError::AccountNotBound);

    zone.add_user("zone-b", UserType::Limited, None);
    zone.bind_did(BOB, Some("zone-b"));
    let before = buckyos_get_unix_timestamp();
    let pair = login("aicc", vec![]).await.unwrap();
    let token = decoded(&pair.session_token);
    assert_eq!(token.sub.as_deref(), Some("zone-b"));
    assert!(!token_is_external(&token));
    assert_eq!(token_principal_kind(&token).unwrap(), SessionPrincipalKind::User);
    assert_eq!(token_auth_method(&token), Some(AuthMethod::CrossZoneAssertion));
    assert_eq!(ceiling_of(&pair.session_token), SessionCeiling::restricted([SessionScope::Aicc]));
    assert_eq!(token.extra[TOKEN_SRC_DEVICE_CLAIM], json!("did:web:ood1.bob.example"));
    assert_eq!(token.extra[TOKEN_SRC_APP_CLAIM], json!("app.example"));
    let claims = validate_verify_hub_token_claims(&token, TokenUse::Session).unwrap();
    assert_eq!(claims.target, system_target("aicc"));
    let family = hub.families().get(&session_key_of(&pair.session_token)).await.unwrap().unwrap();
    assert_eq!(family.source, Some(SessionSource::CrossZone { did: BOB.to_string() }));
    let absolute = family.absolute_exp.unwrap();
    assert!(absolute >= before + FEDERATION_SESSION_MAX_SECONDS && absolute <= buckyos_get_unix_timestamp() + FEDERATION_SESSION_MAX_SECONDS);
    assert_eq!(
        login_error(login("aicc", vec![SessionScope::AccountSelf]).await),
        CrossZoneLoginError::TargetNotAllowed
    );

    // Any account type: an ordinary User account still gets `aicc` only.
    zone.update_user("zone-b", |user| user.user_type = UserType::User);
    let user_pair = login("aicc", vec![]).await.unwrap();
    assert_eq!(ceiling_of(&user_pair.session_token), SessionCeiling::restricted([SessionScope::Aicc]));
    // Refresh rechecks the account as every account session does, keeping the claims.
    let refreshed = hub.handle_refresh_token(&user_pair.refresh_token).await.unwrap();
    let refreshed_token = decoded(&refreshed.session_token);
    assert_eq!(refreshed_token.sub.as_deref(), Some("zone-b"));
    assert!(!token_is_external(&refreshed_token));
    assert_eq!(token_auth_method(&refreshed_token), Some(AuthMethod::CrossZoneAssertion));
    assert_eq!(ceiling_of(&refreshed.session_token), SessionCeiling::restricted([SessionScope::Aicc]));
    assert_eq!(refreshed_token.extra[TOKEN_SRC_DEVICE_CLAIM], json!("did:web:ood1.bob.example"));

    // Inactive: a suspended account neither logs in nor refreshes.
    zone.update_user("zone-b", |user| user.state = UserState::Suspended("paused".into()));
    assert_eq!(login_error(login("aicc", vec![]).await), CrossZoneLoginError::AccountState);
    assert_eq!(
        denial_reason(&hub.handle_refresh_token(&refreshed.refresh_token).await.unwrap_err()),
        Some((DenyReason::AccountState, None))
    );
    // The family ended with the refusal.
    assert_eq!(
        denial_reason(&hub.handle_refresh_token(&refreshed.refresh_token).await.unwrap_err()).map(|(reason, _)| reason),
        Some(DenyReason::CredentialState)
    );

    // Removing the binding ends the account's cross-Zone families on their next refresh.
    zone.update_user("zone-b", |user| user.state = UserState::Active);
    let pair = login("aicc", vec![]).await.unwrap();
    zone.bind_did(BOB, None);
    assert_eq!(
        denial_reason(&hub.handle_refresh_token(&pair.refresh_token).await.unwrap_err()),
        Some((DenyReason::AccountState, Some("did_binding_removed".into())))
    );
    assert_eq!(login_error(login("aicc", vec![]).await), CrossZoneLoginError::AccountNotBound);

    // An account whose own document names the DID (onboarded) is bound as well.
    zone.set_doc("zone-b", BOB, None);
    assert_eq!(decoded(&login("aicc", vec![]).await.unwrap().session_token).sub.as_deref(), Some("zone-b"));

    // msg-center and HomeStation keep signing in the DID as an External, bound or not.
    zone.bind_did(BOB, Some("zone-b"));
    for (service, ceiling) in [
        ("msg-center", SessionCeiling::restricted([SessionScope::MsgInbox, SessionScope::MsgGroup])),
        ("homestation", SessionCeiling::restricted([SessionScope::HomeStation])),
    ] {
        let pair = login(service, vec![]).await.unwrap();
        let token = decoded(&pair.session_token);
        assert_eq!(token.sub.as_deref(), Some(BOB), "{service}");
        assert!(token_is_external(&token), "{service}");
        assert_eq!(ceiling_of(&pair.session_token), ceiling, "{service}");
        assert_eq!(hub.families().get(&session_key_of(&pair.session_token)).await.unwrap().unwrap().source, None);
    }
}

#[tokio::test]
async fn cross_zone_login_over_rtcp_requires_a_peer_of_the_same_zone() {
    setup_test_environment().await;
    let hub = cross_zone_hub();
    let through = |peer: &str| VerifyHubServer { rtcp_device: Some(peer.to_string()), ..hub.clone() };
    let login = |server: VerifyHubServer| async move {
        server
            .handle_login_by_cross_zone_assertion(CrossZoneLoginRequest {
                assertion: cross_zone_assertion("did:web:ood1.bob.example", "homestation"),
                scopes: vec![],
            })
            .await
    };
    // The source Zone's gateway device carries its OOD's login.
    let pair = login(through("did:web:gw.bob.example")).await.unwrap();
    assert_eq!(ceiling_of(&pair.session_token), SessionCeiling::restricted([SessionScope::HomeStation]));
    assert!(login(through("did:web:ood1.bob.example")).await.is_ok());
    // A tunnel this Zone dialed to bob's Zone names its peer by the Zone DID.
    assert!(login(through("did:web:bob.example")).await.is_ok());
    assert_eq!(login_error(login(through("did:web:ood1.mallory.example")).await), CrossZoneLoginError::RtcpIdentityMismatch);
    assert_eq!(login_error(login(through("did:web:mallory.example")).await), CrossZoneLoginError::RtcpIdentityMismatch);
    assert_eq!(login_error(login(through("did:web:unknown.example")).await), CrossZoneLoginError::RtcpIdentityMismatch);
}

/// V-11: verify-hub signs in by the shared custody table.
#[tokio::test]
async fn cross_zone_logins_follow_the_shared_custody_table() {
    use buckyos_api::custody_cases::{cases, resolver, Outcome, TARGET_ZONE};
    setup_test_environment().await;
    let hub = VerifyHubServer::with_custody(
        FamilyStore::open_in_memory().unwrap(),
        MemoryDirectory::new(TARGET_ZONE),
        Arc::new(UnreachableCanonical),
        Arc::new(resolver()),
    );
    for case in cases() {
        let signer = DeviceSigner::new(
            DID::from_str(case.device).unwrap(),
            EncodingKey::from_ed_pem(case.key_pem.as_bytes()).unwrap(),
        );
        let assertion = sign_cross_zone_assertion(
            &signer,
            &DID::from_str(case.principal).unwrap(),
            &DID::from_str(TARGET_ZONE).unwrap(),
            &system_target("msg-center"),
            None,
        )
        .unwrap();
        let result = hub
            .handle_login_by_cross_zone_assertion(CrossZoneLoginRequest { assertion, scopes: vec![] })
            .await;
        let outcome = match result {
            Ok(_) => Outcome::Allowed,
            Err(error) if CrossZoneLoginError::from_rpc_error(&error) == Some(CrossZoneLoginError::ZoneUnavailable) => Outcome::Retry,
            Err(_) => Outcome::Refused,
        };
        assert_eq!(outcome, case.outcome, "{} for {}", case.device, case.principal);
    }
}

fn owner_sudo_statement(
    private_key: &EncodingKey,
    sub: &str,
    mutate: impl FnOnce(&mut serde_json::Map<String, Value>),
) -> String {
    let now = buckyos_get_unix_timestamp();
    let mut claims = json!({
        "iss": "root",
        "sub": sub,
        "appid": "control-panel",
        "purpose": "sudo",
        "zone": "did:bns:testzone",
        "jti": rand::thread_rng().gen::<u64>().to_string(),
        "iat": now,
        "exp": now + 300,
    });
    mutate(claims.as_object_mut().unwrap());
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(Algorithm::EdDSA),
        &claims,
        private_key,
    )
    .unwrap()
}

#[tokio::test]
async fn owner_signed_statement_grants_sudo_to_the_zone_owner_only() {
    let private_key = setup_test_environment().await;
    let (hub, zone) = test_hub();
    let target = system_target("control-panel");
    let owner = unique_user("owner");
    let admin = unique_user("admin");
    zone.add_user(&owner, UserType::Admin, Some("forgotten"));
    zone.add_user(&admin, UserType::Admin, Some("stored-admin"));
    zone.data().zone_owner = Some(owner.clone());

    let statement = owner_sudo_statement(&private_key, &owner, |_| {});
    let sudo = hub
        .handle_sudo_by_jwt(&statement, &target, None, None)
        .await
        .unwrap();
    let token = decoded(&sudo.session_token);
    assert!(token.sudo);
    assert_eq!(token.sub.as_deref(), Some(owner.as_str()));
    assert_eq!(token_auth_method(&token), Some(AuthMethod::Assertion));
    let lifetime = token.exp.unwrap() - buckyos_get_unix_timestamp();
    assert!((178..=180).contains(&lifetime), "{lifetime}");

    let denied = |result: Result<SudoByPasswordResponse>| {
        denial_reason(&result.unwrap_err()).and_then(|(_, detail)| detail)
    };
    assert_eq!(
        denied(hub.handle_sudo_by_jwt(&statement, &target, None, None).await).as_deref(),
        Some("owner_sudo_used")
    );

    let now = buckyos_get_unix_timestamp();
    let cases: Vec<(&str, Box<dyn FnOnce(&mut serde_json::Map<String, Value>)>, &str)> = vec![
        (
            "expired",
            Box::new(move |c| {
                c.insert("iat".into(), json!(now - 900));
                c.insert("exp".into(), json!(now - 600));
            }),
            "owner_sudo_expired",
        ),
        (
            "longer than five minutes",
            Box::new(move |c| {
                c.insert("exp".into(), json!(now + 301));
            }),
            "owner_sudo_invalid",
        ),
        (
            "issued in the future",
            Box::new(move |c| {
                c.insert("iat".into(), json!(now + 120));
                c.insert("exp".into(), json!(now + 180));
            }),
            "owner_sudo_invalid",
        ),
        (
            "not a sudo purpose",
            Box::new(|c| {
                c.insert("purpose".into(), json!("login"));
            }),
            "owner_sudo_invalid",
        ),
        (
            "no purpose",
            Box::new(|c| {
                c.remove("purpose");
            }),
            "owner_sudo_invalid",
        ),
        (
            "no jti",
            Box::new(|c| {
                c.remove("jti");
            }),
            "owner_sudo_invalid",
        ),
        (
            "another target",
            Box::new(|c| {
                c.insert("appid".into(), json!("system-config"));
            }),
            "owner_sudo_invalid",
        ),
        (
            "another Zone",
            Box::new(|c| {
                c.insert("zone".into(), json!("did:bns:otherzone"));
            }),
            "owner_sudo_other_zone",
        ),
        (
            "device issuer",
            Box::new(|c| {
                c.insert("iss".into(), json!("ood1"));
            }),
            "owner_sudo_signature_invalid",
        ),
    ];
    for (case, mutate, expected) in cases {
        let statement = owner_sudo_statement(&private_key, &owner, mutate);
        assert_eq!(
            denied(hub.handle_sudo_by_jwt(&statement, &target, None, None).await).as_deref(),
            Some(expected),
            "{case}"
        );
    }

    let statement = owner_sudo_statement(&private_key, &admin, |_| {});
    assert_eq!(
        denied(hub.handle_sudo_by_jwt(&statement, &target, None, None).await).as_deref(),
        Some("owner_sudo_not_owner")
    );

    zone.data().zone_owner = None;
    let statement = owner_sudo_statement(&private_key, &owner, |_| {});
    assert_eq!(
        denied(hub.handle_sudo_by_jwt(&statement, &target, None, None).await).as_deref(),
        Some("owner_sudo_not_owner")
    );
    zone.data().zone_owner = Some(owner.clone());

    zone.update_user(&owner, |user| {
        user.state = UserState::Suspended("test".into())
    });
    let statement = owner_sudo_statement(&private_key, &owner, |_| {});
    assert_eq!(
        denial_reason(
            &hub.handle_sudo_by_jwt(&statement, &target, None, None)
                .await
                .unwrap_err()
        ),
        Some((DenyReason::AccountState, None))
    );
}

#[tokio::test]
async fn login_by_jwt_refuses_an_owner_sudo_statement() {
    let private_key = setup_test_environment().await;
    let (hub, zone) = test_hub();
    let owner = unique_user("owner");
    zone.add_user(&owner, UserType::Admin, Some("stored"));
    zone.data().zone_owner = Some(owner.clone());

    let statement = owner_sudo_statement(&private_key, &owner, |_| {});
    let error = hub
        .handle_login_by_jwt(&statement, &system_target("control-panel"))
        .await
        .unwrap_err();
    assert_eq!(
        denial_reason(&error).and_then(|(_, detail)| detail).as_deref(),
        Some("login_assertion_is_sudo_statement")
    );
    hub.handle_sudo_by_jwt(&statement, &system_target("control-panel"), None, None)
        .await
        .expect("the refused login does not consume the statement");
}

/// A key pair registered for nobody yet.
fn new_key() -> (EncodingKey, jsonwebtoken::jwk::Jwk) {
    let (pem, jwk) = generate_ed25519_key_pair();
    (
        EncodingKey::from_ed_pem(pem.as_bytes()).unwrap(),
        serde_json::from_value(jwk).unwrap(),
    )
}

/// Registers `jwk` for the account, as the hub would have read and cached it.
async fn register_user_key(zone: &MemoryDirectory, user: &str, jwk: &jsonwebtoken::jwk::Jwk) {
    zone.data().user_keys.insert(user.to_string(), jwk.clone());
    cache_trustkey(
        user,
        DecodingKey::from_jwk(jwk).unwrap(),
        TrustedIssuerKind::User,
    )
    .await;
}

/// An active account with its own key.
async fn add_key_user(zone: &MemoryDirectory, prefix: &str, user_type: UserType) -> (String, EncodingKey) {
    let user = unique_user(prefix);
    zone.add_user(&user, user_type, Some("stored"));
    let (private_key, jwk) = new_key();
    register_user_key(zone, &user, &jwk).await;
    (user, private_key)
}

fn cli_assertion(
    private_key: &EncodingKey,
    iss: &str,
    sub: &str,
    mutate: impl FnOnce(&mut serde_json::Map<String, Value>),
) -> String {
    let now = buckyos_get_unix_timestamp();
    let mut claims = json!({
        "iss": iss,
        "sub": sub,
        "appid": "buckycli",
        "jti": rand::thread_rng().gen::<u64>().to_string(),
        "iat": now,
        "exp": now + 60,
    });
    mutate(claims.as_object_mut().unwrap());
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(Algorithm::EdDSA),
        &claims,
        private_key,
    )
    .unwrap()
}

async fn cli_denial(hub: &VerifyHubServer, jwt: &str) -> Option<(DenyReason, Option<String>)> {
    denial_reason(
        &hub.handle_login_by_jwt(jwt, &system_target("buckycli"))
            .await
            .unwrap_err(),
    )
}

#[tokio::test]
async fn an_account_key_opens_one_short_cli_session_without_refresh() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let target = system_target("buckycli");
    for user_type in [UserType::User, UserType::Admin] {
        let (user, private_key) = add_key_user(&zone, "cli", user_type).await;
        let before = buckyos_get_unix_timestamp();
        // The claimed sudo is the client's word and is not signed into the session.
        let jwt = cli_assertion(&private_key, &user, &user, |c| {
            c.insert("sudo".into(), json!(true));
        });
        let pair = hub.handle_login_by_jwt(&jwt, &target).await.unwrap();
        let after = buckyos_get_unix_timestamp();
        assert_eq!(pair.refresh_token, "");
        let token = decoded(&pair.session_token);
        let claims = validate_verify_hub_token_claims(&token, TokenUse::Session).unwrap();
        assert_eq!(claims.principal_kind, SessionPrincipalKind::User);
        assert_eq!(claims.target, target);
        assert_eq!(token.sub.as_deref(), Some(user.as_str()));
        assert_eq!(token_auth_method(&token), Some(AuthMethod::Assertion));
        assert!(!token.sudo);
        assert!((before + 180..=after + 180).contains(&token.exp.unwrap()));
        assert!(!ceiling_of(&pair.session_token).restricted);
        let key = session_key_of(&pair.session_token);
        assert!(hub.families().get(&key).await.unwrap().is_none());
        assert!(hub
            .handle_verify_token(&pair.session_token, Some(target.clone()))
            .await
            .unwrap());

        let again = cli_assertion(&private_key, &user, &user, |_| {});
        let next = hub.handle_login_by_jwt(&again, &target).await.unwrap();
        assert_ne!(session_key_of(&next.session_token), key);
        assert_ne!(decoded(&next.session_token).jti, token.jti);

        let mut expired = token.clone();
        expired.exp = Some(after - 120);
        let expired = signed_verify_hub_token(expired).await;
        assert!(hub
            .handle_verify_token(&expired, Some(target.clone()))
            .await
            .is_err());
    }
}

#[tokio::test]
async fn cli_login_refuses_everyone_but_the_account_itself() {
    let owner_key = setup_test_environment().await;
    let (hub, zone) = test_hub();
    let (alice, alice_key) = add_key_user(&zone, "alice", UserType::Admin).await;
    let (bob, bob_key) = add_key_user(&zone, "bob", UserType::User).await;
    let state = |detail: &str| Some((DenyReason::CredentialState, Some(detail.to_string())));

    let jwt = cli_assertion(&bob_key, &bob, &alice, |_| {});
    assert_eq!(cli_denial(&hub, &jwt).await, state("login_assertion_subject_mismatch"));
    let jwt = cli_assertion(&alice_key, &alice, &alice, |c| {
        c.insert("exp".into(), json!(buckyos_get_unix_timestamp() - 120));
    });
    assert_eq!(cli_denial(&hub, &jwt).await, state("login_assertion_expired"));
    let jwt = cli_assertion(&alice_key, &alice, &alice, |c| {
        c.insert("jti".into(), json!(" "));
    });
    assert_eq!(cli_denial(&hub, &jwt).await, state("login_assertion_invalid"));
    let jwt = cli_assertion(&alice_key, &alice, &alice, |c| {
        c.insert("purpose".into(), json!("sudo"));
    });
    assert_eq!(cli_denial(&hub, &jwt).await, state("login_assertion_is_sudo_statement"));
    let target = system_target("buckycli");
    type Claims = serde_json::Map<String, Value>;
    let malformed: [fn(&mut Claims); 4] = [
        |c| {
            c.remove("jti");
        },
        |c| {
            c.insert("appid".into(), json!("control-panel"));
        },
        |c| {
            c.insert("target_kind".into(), json!("system"));
        },
        |c| {
            c.insert("token_use".into(), json!("session"));
        },
    ];
    for mutate in malformed {
        let jwt = cli_assertion(&alice_key, &alice, &alice, mutate);
        assert!(hub.handle_login_by_jwt(&jwt, &target).await.is_err());
    }
    // The assertion names the target: it opens no other one.
    let jwt = cli_assertion(&alice_key, &alice, &alice, |_| {});
    assert!(hub
        .handle_login_by_jwt(&jwt, &system_target("control-panel"))
        .await
        .is_err());

    // The owner key signs in the Zone owner's own account only.
    let jwt = cli_assertion(&owner_key, "root", &alice, |_| {});
    assert_eq!(cli_denial(&hub, &jwt).await, state("login_assertion_subject_mismatch"));
    zone.data().zone_owner = Some(alice.clone());
    let jwt = cli_assertion(&owner_key, "root", &alice, |_| {});
    let pair = hub.handle_login_by_jwt(&jwt, &target).await.unwrap();
    assert_eq!(pair.refresh_token, "");
    assert_eq!(decoded(&pair.session_token).sub.as_deref(), Some(alice.as_str()));
    let jwt = cli_assertion(&owner_key, "root", &bob, |_| {});
    assert_eq!(cli_denial(&hub, &jwt).await, state("login_assertion_subject_mismatch"));
    let jwt = cli_assertion(&owner_key, "root", "root", |_| {});
    assert!(hub.handle_login_by_jwt(&jwt, &target).await.is_err());

    let (limited, limited_key) = add_key_user(&zone, "limited", UserType::Limited).await;
    let jwt = cli_assertion(&limited_key, &limited, &limited, |_| {});
    assert_eq!(
        cli_denial(&hub, &jwt).await.map(|(reason, _)| reason),
        Some(DenyReason::SessionKindNotAllowed)
    );
    zone.update_user(&bob, |user| user.state = UserState::Suspended("test".into()));
    let jwt = cli_assertion(&bob_key, &bob, &bob, |_| {});
    assert_eq!(cli_denial(&hub, &jwt).await, Some((DenyReason::AccountState, None)));
    zone.data().users.remove(&alice);
    let jwt = cli_assertion(&alice_key, &alice, &alice, |_| {});
    assert!(hub.handle_login_by_jwt(&jwt, &target).await.is_err());
}

#[tokio::test]
async fn cli_login_follows_the_registered_key() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let target = system_target("buckycli");
    let (user, old_key) = add_key_user(&zone, "rotate", UserType::Admin).await;
    let jwt = cli_assertion(&old_key, &user, &user, |_| {});
    hub.handle_login_by_jwt(&jwt, &target).await.unwrap();

    // The account's document now names another key; the hub still has the old one cached.
    let (new_private, new_jwk) = new_key();
    zone.data().user_keys.insert(user.clone(), new_jwk.clone());
    let jwt = cli_assertion(&old_key, &user, &user, |_| {});
    assert_eq!(
        cli_denial(&hub, &jwt).await,
        Some((DenyReason::CredentialState, Some("login_assertion_invalid".into())))
    );
    assert!(load_trustkey_from_cache(&user).await.is_none());

    register_user_key(&zone, &user, &new_jwk).await;
    let jwt = cli_assertion(&new_private, &user, &user, |_| {});
    hub.handle_login_by_jwt(&jwt, &target).await.unwrap();
    zone.data().user_keys.remove(&user);
    let jwt = cli_assertion(&new_private, &user, &user, |_| {});
    assert!(hub.handle_login_by_jwt(&jwt, &target).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cli_assertion_signs_in_once_even_concurrently() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let (user, private_key) = add_key_user(&zone, "replay", UserType::User).await;
    let jwt = cli_assertion(&private_key, &user, &user, |_| {});
    let logins = (0..16).map(|_| {
        let (hub, jwt) = (hub.clone(), jwt.clone());
        tokio::spawn(async move {
            hub.handle_login_by_jwt(&jwt, &system_target("buckycli")).await
        })
    });
    let mut issued = 0;
    for login in logins.collect::<Vec<_>>() {
        match login.await.unwrap() {
            Ok(_) => issued += 1,
            Err(error) => assert_eq!(
                denial_reason(&error),
                Some((DenyReason::CredentialState, Some("login_assertion_used".into())))
            ),
        }
    }
    assert_eq!(issued, 1);
}

#[tokio::test]
async fn a_cli_session_cannot_be_refreshed_or_delegated() {
    setup_test_environment().await;
    let (hub, zone) = test_hub();
    let (user, private_key) = add_key_user(&zone, "norefresh", UserType::Admin).await;
    let jwt = cli_assertion(&private_key, &user, &user, |_| {});
    let pair = hub
        .handle_login_by_jwt(&jwt, &system_target("buckycli"))
        .await
        .unwrap();
    for presented in ["", pair.session_token.as_str()] {
        assert_eq!(
            denial_reason(&hub.handle_refresh_token(presented).await.unwrap_err()),
            Some((DenyReason::CredentialState, Some("refresh_token_invalid".into())))
        );
    }
    assert!(hub
        .handle_delegate_user_session(
            Some(&cp_caller().await),
            &pair.session_token,
            &system_target("aiworkspace"),
        )
        .await
        .is_err());

    // A family another build may have stored answers neither its current nor its previous token.
    let session = |user: &str| SessionSubject {
        subject: user.to_string(),
        principal_kind: SessionPrincipalKind::User,
        target: system_target("buckycli"),
        session_id: rand::thread_rng().gen(),
        claims: FamilyClaims::account(AuthMethod::Assertion, UserType::Admin),
    };
    let ended = Some((
        DenyReason::CredentialState,
        Some("refresh_session_invalidated".to_string()),
    ));
    let current = hub.issue_family(session(&user), None, None).await.unwrap();
    assert_eq!(
        denial_reason(&hub.handle_refresh_token(&current.refresh_token).await.unwrap_err()),
        ended
    );
    let key = session_key_of(&current.refresh_token);
    assert!(hub.families().get(&key).await.unwrap().is_none());

    let now = buckyos_get_unix_timestamp();
    let grace = session(&user);
    let claims = grace.claims.clone();
    let previous = hub.issue_family(grace, None, None).await.unwrap();
    let key = session_key_of(&previous.refresh_token);
    let jti = decoded(&previous.refresh_token).jti.unwrap();
    assert!(matches!(
        hub.families()
            .rotate(&key, &jti, &fresh_stamp(now, None), &claims, now)
            .await
            .unwrap(),
        RefreshCommit::Committed
    ));
    assert_eq!(
        denial_reason(&hub.handle_refresh_token(&previous.refresh_token).await.unwrap_err()),
        ended
    );
    assert!(hub.families().get(&key).await.unwrap().is_none());
}

#[tokio::test]
async fn a_device_keeps_its_refreshable_cli_session() {
    let private_key = setup_test_environment().await;
    let hub = test_server();
    let jwt = cli_assertion(&private_key, "ood1", "ood1", |_| {});
    let pair = hub
        .handle_login_by_jwt(&jwt, &system_target("buckycli"))
        .await
        .unwrap();
    let token = decoded(&pair.session_token);
    assert_eq!(token_principal_kind(&token).unwrap(), SessionPrincipalKind::Device);
    let refreshed = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();
    assert_ne!(refreshed.refresh_token, pair.refresh_token);
    let grace = hub.handle_refresh_token(&pair.refresh_token).await.unwrap();
    assert_eq!(grace.refresh_token, refreshed.refresh_token);
}

#[tokio::test]
async fn no_other_login_opens_an_account_cli_session() {
    let private_key = setup_test_environment().await;
    let (hub, zone) = test_hub();
    let (user, user_key) = add_key_user(&zone, "others", UserType::Admin).await;
    zone.data().zone_owner = Some(user.clone());
    let cli = system_target("buckycli");
    let control_panel = system_target("control-panel");

    let nonce = login_nonce();
    let proof = password_proof("stored", nonce);
    assert!(hub.handle_login_by_password(&user, &proof, &cli, nonce).await.is_err());
    let nonce = login_nonce();
    let proof = password_proof("stored", nonce);
    assert!(hub
        .handle_sudo_by_password(&user, &proof, &cli, None, nonce, Some(180))
        .await
        .is_err());
    let statement = owner_sudo_statement(&private_key, &user, |c| {
        c.insert("appid".into(), json!("buckycli"));
    });
    assert!(hub.handle_sudo_by_jwt(&statement, &cli, None, None).await.is_err());

    let nonce = login_nonce();
    let wrong = password_proof("wrong", nonce);
    assert!(matches!(
        hub.handle_login_by_password(&user, &wrong, &control_panel, nonce).await,
        Err(RPCErrors::InvalidPassword)
    ));
    let nonce = login_nonce();
    let proof = password_proof("stored", nonce);
    let login = hub
        .handle_login_by_password(&user, &proof, &control_panel, nonce)
        .await
        .unwrap();
    assert!(hub
        .handle_delegate_user_session(Some(&cp_caller().await), &login.session_token, &cli)
        .await
        .is_err());
    let refreshed = hub.handle_refresh_token(&login.refresh_token).await.unwrap();
    let token = decoded(&refreshed.session_token);
    let claims = validate_verify_hub_token_claims(&token, TokenUse::Session).unwrap();
    assert_eq!(claims.target, control_panel);
    assert_eq!(token_auth_method(&token), Some(AuthMethod::Password));
    assert!(!token.sudo);

    // An App the account has no installation of still needs one, whoever signs.
    let app = format!("buckycli@{user}");
    let jwt = cli_assertion(&user_key, &user, &user, |_| {});
    assert!(hub.handle_login_by_jwt(&jwt, &app_target(&app)).await.is_err());
}
