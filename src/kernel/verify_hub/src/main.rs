use base64::{engine::general_purpose::STANDARD, Engine as _};
use lazy_static::lazy_static;
use log::*;
use rand::prelude::*;

use async_trait::async_trait;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::env;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};

use ::kRPC::*;
use buckyos_api::*;
use buckyos_kit::*;
use jsonwebtoken::{errors::ErrorKind, Algorithm, DecodingKey, EncodingKey, Validation};
use name_lib::*;

mod directory;
mod family_store;
mod federation;

use directory::{SystemConfigDirectory, ZoneDirectory};
use family_store::{
    classify_refresh_presentation, family_key, FamilyClaims, FamilyRecord, FamilyStore, PairStamp,
    RefreshCommit, RefreshPresentation, SessionSubject,
};
use federation::{
    FederationCode, FederationCodes, FederationPeer, NameFederationPeer,
    FEDERATION_CODE_TTL_SECONDS, FEDERATION_SESSION_MAX_SECONDS,
};

// Token expiration time constants
// Session token: short-lived, used for API requests
const SUDO_SESSION_TOKEN_EXPIRE_SECONDS: u64 = 3 * 60;
const SUDO_SESSION_TOKEN_MAX_EXPIRE_SECONDS: u64 = 30 * 60;
/// An owner-signed sudo statement lives at most this long (`exp - iat`).
const OWNER_SUDO_STATEMENT_MAX_TTL_SECONDS: u64 = 5 * 60;
const OWNER_SUDO_STATEMENT_LEEWAY_SECONDS: u64 = 30;
const OWNER_SUDO_PURPOSE: &str = "sudo";
const LOGIN_NONCE_WINDOW_HOURS: u64 = 8;
const LOGIN_NONCE_WINDOW_MS: u64 = LOGIN_NONCE_WINDOW_HOURS * 60 * 60 * 1_000;
const FAMILY_GC_INTERVAL_SECONDS: u64 = 60;
/// Clock skew allowed on a trusted JWT's `exp`.
const TRUSTED_JWT_LEEWAY_SECONDS: u64 = 60;
/// Resolving the canonical zone and exchanging the code; a slower peer reads
/// as `canonical_unavailable`, well before Control Panel's own call times out.
const FEDERATION_PEER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);
use buckyos_http_server::*;
use buckyos_http_server::{
    serve_http_by_rpc_handler, server_err, HttpServer, ServerError, ServerErrorCode, ServerResult,
    StreamInfo,
};
use bytes::Bytes;
use http::{Method, Version};
use http_body_util::combinators::BoxBody;

type Result<T> = std::result::Result<T, RPCErrors>;
const SESSION_FIELD: &str = "session";

#[derive(Clone, Debug, PartialEq)]
struct VerifyServiceConfig {
    zone_document: ZoneDocument,
    device_id: String,
    node_did: DID,
    start_time: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrustedIssuerKind {
    VerifyHub,
    Root,
    User,
    Device,
    Agent,
}

#[derive(Clone)]
struct TrustedKey {
    key: DecodingKey,
    issuer_kind: TrustedIssuerKind,
}

struct PresentedRefresh {
    session_key: String,
    jti: String,
}

struct DelegationSource {
    user_id: String,
    session_key: String,
}

type SessionPrincipalKind = TokenPrincipalKind;

const VERIFY_HUB_ISSUER: &str = "verify-hub";
const VERIFY_HUB_SERVICE_MAIN_PORT: u16 = 3300;
const ROOT_USER_ID: &str = "root";

lazy_static! {
    static ref VERIFY_HUB_PRIVATE_KEY: Arc<RwLock<EncodingKey>> = {
        let private_key_pem = r#"
-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEIMDp9endjUnT2o4ImedpgvhVFyZEunZqG+ca0mka8oRp
-----END PRIVATE KEY-----
"#;
        let private_key = EncodingKey::from_ed_pem(private_key_pem.as_bytes()).unwrap();
        Arc::new(RwLock::new(private_key))
    };
    // Login nonces and LoginAssertions already used, with the time the mark may be dropped.
    static ref TOKEN_CACHE: Arc<Mutex<HashMap<String, u64>>> =
        Arc::new(Mutex::new(HashMap::new()));
    static ref TRUSTKEY_CACHE: Arc<Mutex<HashMap<String, TrustedKey>>> =
        Arc::new(Mutex::new(HashMap::new()));
    static ref VERIFY_SERVICE_CONFIG: Arc<Mutex<Option<VerifyServiceConfig>>> =
        Arc::new(Mutex::new(None));
    static ref MY_RPC_TOKEN: Arc<Mutex<Option<RPCSessionToken>>> =  Arc::new(Mutex::new(None)) ;
}

fn set_token_session_id(token: &mut RPCSessionToken, session_id: u64) {
    token
        .extra
        .insert(SESSION_FIELD.to_string(), Value::from(session_id));
}

fn set_token_principal_kind(token: &mut RPCSessionToken, principal_kind: SessionPrincipalKind) {
    bind_token_principal_kind(token, principal_kind);
}

fn get_token_session_id(token: &RPCSessionToken) -> Result<u64> {
    let session = token
        .extra
        .get(SESSION_FIELD)
        .ok_or(RPCErrors::ReasonError("Missing session".to_string()))?;

    if let Some(session) = session.as_u64() {
        return Ok(session);
    }

    if let Some(session) = session.as_str() {
        return session
            .parse::<u64>()
            .map_err(|_| RPCErrors::ReasonError("Invalid session".to_string()));
    }

    Err(RPCErrors::ReasonError("Invalid session".to_string()))
}

fn is_root_userid(userid: &str) -> bool {
    userid.trim().eq_ignore_ascii_case(ROOT_USER_ID)
}

fn reject_root_session_subject(userid: &str) -> Result<()> {
    if is_root_userid(userid) {
        return Err(RPCErrors::NoPermission(
            "verify-hub does not issue session tokens for root".to_string(),
        ));
    }
    Ok(())
}

fn reject_root_user_settings(user_settings: &UserSettings) -> Result<()> {
    reject_root_session_subject(user_settings.user_id.as_str())?;
    if matches!(user_settings.user_type, UserType::Root) {
        return Err(RPCErrors::NoPermission(
            "verify-hub does not issue session tokens for root".to_string(),
        ));
    }
    Ok(())
}

fn account_state_denied() -> RPCErrors {
    AccessDenial::new(DenyReason::AccountState).into_rpc_error()
}

fn check_login_nonce_time(login_nonce_ms: u64, now_ms: u64) -> Result<()> {
    let diff_ms = now_ms.abs_diff(login_nonce_ms);
    if diff_ms <= LOGIN_NONCE_WINDOW_MS {
        return Ok(());
    }

    let (detail, direction) = if login_nonce_ms < now_ms {
        ("login_nonce_too_old", "behind")
    } else {
        ("login_nonce_in_future", "ahead of")
    };
    let denial = AccessDenial::new(DenyReason::CredentialState).with_detail(detail);
    Err(RPCErrors::Detailed(RPCErrorDetail::new(
        ACCESS_DENIED_ERROR_CODE,
        format!(
            "Request timestamp is more than {LOGIN_NONCE_WINDOW_HOURS} hours {direction} server time \
             ({diff_ms} ms). Check the clocks on this device and the server, then retry."
        ),
        Some(serde_json::json!(denial)),
    )))
}

fn require_active_user_settings(user_settings: &UserSettings) -> Result<()> {
    if user_is_active(user_settings) {
        Ok(())
    } else if !user_settings.user_type.can_login() {
        Err(RPCErrors::NoPermission(format!(
            "user '{}' cannot log in",
            user_settings.user_id
        )))
    } else {
        Err(account_state_denied())
    }
}

fn refresh_credential_denied(detail: &str) -> RPCErrors {
    AccessDenial::new(DenyReason::CredentialState)
        .at(VERIFY_HUB_UNIQUE_ID, "refresh_token")
        .with_detail(detail)
        .into_rpc_error()
}

fn login_assertion_denied(detail: &str) -> RPCErrors {
    AccessDenial::new(DenyReason::CredentialState)
        .at(VERIFY_HUB_UNIQUE_ID, "login_by_jwt")
        .with_detail(detail)
        .into_rpc_error()
}

/// An account's command line session: opened with the account's own private key, never refreshed.
fn is_account_cli(principal_kind: SessionPrincipalKind, target: &AuthTarget) -> bool {
    principal_kind == SessionPrincipalKind::User && target.canonical_key() == CLI_SESSION_TARGET
}

fn owner_sudo_denied(detail: &str) -> RPCErrors {
    AccessDenial::new(DenyReason::CredentialState)
        .at(VERIFY_HUB_UNIQUE_ID, "sudo_by_jwt")
        .with_detail(detail)
        .into_rpc_error()
}

/// Claims of an owner-signed sudo statement (`sudo_by_jwt`).
#[derive(serde::Deserialize)]
struct OwnerSudoStatement {
    sub: String,
    appid: String,
    purpose: String,
    zone: String,
    jti: String,
    iat: u64,
    exp: u64,
}

fn family_invalidated() -> RPCErrors {
    refresh_credential_denied("refresh_session_invalidated")
}

fn sudo_session_expire_seconds(requested: Option<u64>) -> u64 {
    match requested {
        None | Some(0) => SUDO_SESSION_TOKEN_EXPIRE_SECONDS,
        Some(secs) => secs.min(SUDO_SESSION_TOKEN_MAX_EXPIRE_SECONDS),
    }
}

/// Sign one token of a family's pair, or a sudo token, for `session`.
async fn sign_session_token(
    session: &SessionSubject,
    token_use: TokenUse,
    jti: &str,
    exp: u64,
    aud: Option<String>,
    sudo: bool,
) -> Result<RPCSessionToken> {
    reject_root_session_subject(&session.subject)?;
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::Normal,
        appid: None,
        jti: Some(jti.to_string()),
        aud,
        sub: Some(session.subject.clone()),
        token: None,
        iss: Some(VERIFY_HUB_ISSUER.to_string()),
        exp: Some(exp),
        sudo,
        extra: HashMap::new(),
    };
    set_token_session_id(&mut token, session.session_id);
    set_token_principal_kind(&mut token, session.principal_kind);
    session.claims.bind(&mut token);
    bind_token_target(&mut token, &session.target, token_use)?;
    if let Some(zone) = issuer_zone().await {
        bind_token_zone(&mut token, &zone);
    }

    {
        let private_key = VERIFY_HUB_PRIVATE_KEY.read().await;
        let jwt = token.generate_jwt(Some(VERIFY_HUB_ISSUER.to_string()), &private_key)?;
        token.token = Some(jwt);
    }

    Ok(token)
}

/// The Zone this hub signs for, written into every token (`zone` claim) so services of
/// other Zones refuse it whatever key they hold.
async fn issuer_zone() -> Option<String> {
    VERIFY_SERVICE_CONFIG
        .lock()
        .await
        .as_ref()
        .map(|config| config.zone_document.id.to_string())
}

/// New identifiers for a pair: session token 15 minutes, refresh token 7 days, neither past
/// the family's absolute expiry.
fn fresh_stamp(now: u64, absolute_exp: Option<u64>) -> PairStamp {
    let cap = |exp: u64| absolute_exp.map_or(exp, |limit| exp.min(limit));
    let mut rng = rand::thread_rng();
    PairStamp {
        session_jti: rng.gen::<u64>().to_string(),
        session_exp: cap(now + SESSION_TOKEN_EXPIRE_SECONDS),
        refresh_jti: rng.gen::<u64>().to_string(),
        refresh_exp: cap(now + REFRESH_TOKEN_EXPIRE_SECONDS),
    }
}

/// The pair a family record describes. Re-signing the same record yields the same pair, which
/// is how a grace answer is rebuilt without storing tokens.
async fn sign_pair(session: &SessionSubject, stamp: &PairStamp) -> Result<TokenPair> {
    let session_token = sign_session_token(
        session,
        TokenUse::Session,
        &stamp.session_jti,
        stamp.session_exp,
        None,
        false,
    )
    .await?;
    let refresh_token = sign_session_token(
        session,
        TokenUse::Refresh,
        &stamp.refresh_jti,
        stamp.refresh_exp,
        Some(VERIFY_HUB_UNIQUE_ID.to_string()), //refresh token audience is verify-hub
        false,
    )
    .await?;
    Ok(TokenPair {
        session_token: session_token.to_string(),
        refresh_token: refresh_token.to_string(),
    })
}

async fn verify_presented_refresh(refresh_jwt: &str) -> Result<PresentedRefresh> {
    let jwt_payload = verify_verify_hub_jwt(refresh_jwt, None).await?;

    let rpc_session_token: RPCSessionToken =
        serde_json::from_value(jwt_payload).map_err(|error| {
            error!(
                "Failed to parse RPCSessionToken from JWT payload: {}",
                error
            );
            RPCErrors::InvalidToken("Failed to parse RPCSessionToken from JWT payload".to_string())
        })?;

    let userid = rpc_session_token
        .sub
        .clone()
        .ok_or(RPCErrors::InvalidToken("Missing sub".to_string()))?;
    reject_root_session_subject(userid.as_str())?;
    let claims = validate_verify_hub_token_claims(&rpc_session_token, TokenUse::Refresh)?;
    let session_id = get_token_session_id(&rpc_session_token)
        .map_err(|error| RPCErrors::InvalidToken(error.to_string()))?;
    let session_key = family_key(&userid, &claims.target, session_id);
    let jti = rpc_session_token
        .jti
        .clone()
        .ok_or(RPCErrors::InvalidToken("Missing jti".to_string()))?;

    Ok(PresentedRefresh { session_key, jti })
}

/// Family key of a verified session token of this hub.
/// The family a session token belongs to; an expired token still names it
/// (`revoke_families` spares the caller's family even if its access just expired).
async fn session_family_key(session_token: &str) -> Result<String> {
    let payload = decode_verify_hub_jwt(session_token, None, false).await?;
    let token: RPCSessionToken = serde_json::from_value(payload)
        .map_err(|_| RPCErrors::InvalidToken("not a session token".to_string()))?;
    let claims = validate_verify_hub_token_claims(&token, TokenUse::Session)?;
    let subject = token
        .sub
        .as_deref()
        .ok_or_else(|| RPCErrors::InvalidToken("session token missing sub".to_string()))?;
    Ok(family_key(
        subject,
        &claims.target,
        get_token_session_id(&token)?,
    ))
}

fn control_panel_target() -> Result<AuthTarget> {
    Ok(AuthTarget::system(
        SystemServiceId::parse(CONTROL_PANEL_SERVICE_UNIQUE_ID).map_err(RPCErrors::ReasonError)?,
    ))
}

/// Sessions issued on Control Panel's behalf (exclusive invite, DID login) open on its target.
fn require_control_panel_target(target: &AuthTarget, method: &str) -> Result<AuthTarget> {
    let control_panel = control_panel_target()?;
    if *target != control_panel {
        return Err(RPCErrors::ParseRequestError(format!(
            "{method} only issues the control-panel target"
        )));
    }
    Ok(control_panel)
}

/// Only the Control Panel service may call `method`: /kapi/verify-hub is reachable from
/// browsers, and these methods return token pairs or revoke sessions on CP's decision.
async fn authorize_control_panel_caller(caller_token: Option<&str>, method: &str) -> Result<()> {
    let denied = || RPCErrors::NoPermission(format!("only control-panel may call {method}"));
    let caller_token = caller_token.ok_or_else(denied)?;
    let payload = verify_verify_hub_jwt(caller_token, None)
        .await
        .map_err(|error| {
            warn!("{} caller token rejected: {}", method, error);
            denied()
        })?;
    let caller: RPCSessionToken = serde_json::from_value(payload).map_err(|_| denied())?;
    let claims =
        validate_verify_hub_token_claims(&caller, TokenUse::Session).map_err(|_| denied())?;
    if caller.sudo
        || !matches!(
            claims.principal_kind,
            SessionPrincipalKind::System | SessionPrincipalKind::Device
        )
        || claims.target != control_panel_target()?
    {
        return Err(denied());
    }
    Ok(())
}

/// `None` when the source cannot prove a session (bad signature, expired, malformed):
/// the caller should report it as an inactive source rather than an error.
async fn verify_delegation_source(source_session_token: &str) -> Result<Option<DelegationSource>> {
    let payload = match verify_verify_hub_jwt(source_session_token, None).await {
        Ok(payload) => payload,
        Err(error) => {
            info!("delegation source token rejected: {}", error);
            return Ok(None);
        }
    };
    let source: RPCSessionToken = serde_json::from_value(payload).map_err(|_| {
        RPCErrors::InvalidToken("delegation source is not a session token".to_string())
    })?;
    let claims = validate_verify_hub_token_claims(&source, TokenUse::Session)?;
    let control_panel = control_panel_target()?;
    if claims.principal_kind != SessionPrincipalKind::User
        || claims.target != control_panel
        || source.sudo
    {
        return Err(RPCErrors::InvalidToken(
            "delegation source must be a Control Panel user session".to_string(),
        ));
    }
    let user_id = source
        .sub
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RPCErrors::InvalidToken("delegation source missing sub".to_string()))?
        .to_string();
    reject_root_session_subject(user_id.as_str())?;
    let session_id = get_token_session_id(&source)
        .map_err(|_| RPCErrors::InvalidToken("delegation source missing session".to_string()))?;
    Ok(Some(DelegationSource {
        session_key: family_key(&user_id, &control_panel, session_id),
        user_id,
    }))
}

/// The agent still has its AgentDID key.
async fn validate_agent_principal(subject: &str) -> Result<()> {
    let trusted = load_trust_public_key_from_source(subject).await?;
    if trusted.issuer_kind != TrustedIssuerKind::Agent {
        return Err(RPCErrors::InvalidToken(
            "agent token subject is not an AgentDID".to_string(),
        ));
    }
    Ok(())
}

async fn check_app_principal_target(
    zone: &dyn ZoneDirectory,
    subject: &str,
    target: &AuthTarget,
) -> Result<()> {
    if let AuthTarget::App { app_instance_id } = target {
        if subject != app_instance_id.owner_user_id() {
            return Err(AccessDenial::new(DenyReason::EntryUnavailable)
                .with_detail("app_subject_owner_mismatch")
                .into_rpc_error());
        }
        zone.require_app_runtime(app_instance_id)
            .await
            .map_err(|error| {
                warn!("App session refused for {}: {}", app_instance_id, error);
                error
            })?;
    }
    Ok(())
}

async fn get_my_krpc_token() -> Result<RPCSessionToken> {
    let now = buckyos_get_unix_timestamp();
    let device_id = VERIFY_SERVICE_CONFIG
        .lock()
        .await
        .as_ref()
        .unwrap()
        .device_id
        .clone();

    let my_rpc_token = MY_RPC_TOKEN.lock().await;
    if let Some(token) = my_rpc_token.as_ref() {
        if let Some(exp) = token.exp {
            if exp - 30 > now {
                return Ok(token.clone());
            }
        }
    }
    drop(my_rpc_token);

    let exp = now + VERIFY_HUB_TOKEN_EXPIRE_TIME;

    let mut session_token = RPCSessionToken {
        token_type: RPCSessionTokenType::Normal,
        appid: None,
        jti: None,
        aud: None,
        sub: Some(device_id),
        token: None,
        iss: Some(VERIFY_HUB_ISSUER.to_string()),
        exp: Some(exp),
        sudo: false,
        extra: HashMap::new(),
    };
    set_token_principal_kind(&mut session_token, SessionPrincipalKind::System);
    bind_token_target(
        &mut session_token,
        &AuthTarget::system(
            SystemServiceId::parse(VERIFY_HUB_UNIQUE_ID).map_err(RPCErrors::ReasonError)?,
        ),
        TokenUse::Session,
    )?;
    if let Some(zone) = issuer_zone().await {
        bind_token_zone(&mut session_token, &zone);
    }

    {
        let private_key = VERIFY_HUB_PRIVATE_KEY.read().await;
        let jwt = session_token.generate_jwt(Some(VERIFY_HUB_ISSUER.to_string()), &private_key)?;
        session_token.token = Some(jwt);
    }

    let mut my_rpc_token = MY_RPC_TOKEN.lock().await;
    *my_rpc_token = Some(session_token.clone());
    Ok(session_token)
}

async fn get_system_config_client() -> Result<SystemConfigClient> {
    let rpc_token = get_my_krpc_token().await?;
    let rpc_token_str = rpc_token.to_string();
    Ok(SystemConfigClient::new(None, Some(&rpc_token_str)))
}

async fn report_service_instance_info() -> Result<()> {
    let service_config =
        VERIFY_SERVICE_CONFIG
            .lock()
            .await
            .as_ref()
            .cloned()
            .ok_or(RPCErrors::ReasonError(
                "verify_hub service config not loaded".to_string(),
            ))?;

    let mut service_ports = HashMap::new();
    service_ports.insert("www".to_string(), VERIFY_HUB_SERVICE_MAIN_PORT);

    let now = buckyos_get_unix_timestamp();
    let instance_epoch = env::var("BUCKYOS_INSTANCE_EPOCH")
        .unwrap_or_else(|_| format!("process:{}", std::process::id()));
    let node_session_id = env::var("BUCKYOS_NODE_SESSION_ID")
        .unwrap_or_else(|_| format!("device:{}", service_config.device_id));
    let instance_info = ServiceInstanceReportInfo {
        node_id: service_config.device_id.clone(),
        node_did: service_config.node_did.clone(),
        state: ServiceInstanceState::Started,
        service_ports,
        last_update_time: now,
        start_time: service_config.start_time,
        pid: std::process::id(),
        deployment: None,
        instance_epoch,
        node_session_id,
        observed_at: now,
        expires_at: now.saturating_add(SERVICE_INSTANCE_INFO_UPDATE_INTERVAL * 3),
        health: DeploymentHealth::Healthy,
        deployment_error: None,
    };

    let system_config_client = get_system_config_client().await?;
    let control_panel_client = ControlPanelClient::new(system_config_client);
    control_panel_client
        .update_service_instance_info(
            VERIFY_HUB_UNIQUE_ID,
            service_config.device_id.as_str(),
            &instance_info,
        )
        .await?;
    info!(
        "verify_hub reported service instance info,node_id:{}",
        service_config.device_id
    );
    Ok(())
}

fn start_service_instance_reporter() {
    tokio::task::spawn(async move {
        if let Err(error) = report_service_instance_info().await {
            warn!(
                "verify_hub initial service instance report failed: {:?}",
                error
            );
        }

        let start = tokio::time::Instant::now()
            + std::time::Duration::from_secs(SERVICE_INSTANCE_INFO_UPDATE_INTERVAL);
        let mut timer = tokio::time::interval_at(
            start,
            std::time::Duration::from_secs(SERVICE_INSTANCE_INFO_UPDATE_INTERVAL),
        );
        loop {
            timer.tick().await;
            if let Err(error) = report_service_instance_info().await {
                warn!("verify_hub service instance report failed: {:?}", error);
            }
        }
    });
}

async fn load_trustkey_from_cache(kid: &str) -> Option<TrustedKey> {
    let cache = TRUSTKEY_CACHE.lock().await;
    cache.get(kid).cloned()
}

async fn cache_trustkey(kid: &str, key: DecodingKey, issuer_kind: TrustedIssuerKind) {
    TRUSTKEY_CACHE
        .lock()
        .await
        .insert(kid.to_string(), TrustedKey { key, issuer_kind });
}

async fn remove_trustkey_from_cache(kid: &str) {
    TRUSTKEY_CACHE.lock().await.remove(kid);
}

async fn load_trust_public_key_from_source(iss: &str) -> Result<TrustedKey> {
    let result_key: DecodingKey;
    let issuer_kind: TrustedIssuerKind;
    if iss.starts_with("did:") {
        let agent_did = DID::from_str(iss)
            .map_err(|error| RPCErrors::ReasonError(format!("invalid AgentDID issuer: {error}")))?;
        let agent_id = AgentId::from_agent_did(&agent_did).map_err(RPCErrors::ReasonError)?;
        let system_config_client = get_system_config_client().await?;
        let users = system_config_client
            .list("users")
            .await
            .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;
        let mut resolved = None;
        for owner in users {
            let path = agent_spec_key(&owner, &agent_id);
            let Ok(value) = system_config_client.get(&path).await else {
                continue;
            };
            let spec: AgentSpec = serde_json::from_str(&value.value).map_err(|error| {
                RPCErrors::ReasonError(format!("invalid AgentSpec at {path}: {error}"))
            })?;
            spec.validate().map_err(RPCErrors::ReasonError)?;
            if spec.agent_did != agent_did {
                continue;
            }
            let jwk = spec.agent_doc.get_default_key().ok_or_else(|| {
                RPCErrors::ReasonError("AgentDocument public key not found".to_string())
            })?;
            resolved = Some(
                DecodingKey::from_jwk(&jwk)
                    .map_err(|error| RPCErrors::ReasonError(error.to_string()))?,
            );
            break;
        }
        result_key = resolved.ok_or_else(|| {
            RPCErrors::ReasonError(format!("AgentSpec not found for issuer {iss}"))
        })?;
        issuer_kind = TrustedIssuerKind::Agent;
    } else if iss == "root" {
        //load zone config from system config service
        let owner_auth_key = VERIFY_SERVICE_CONFIG
            .lock()
            .await
            .as_ref()
            .unwrap()
            .zone_document
            .get_auth_key(None)
            .ok_or(RPCErrors::ReasonError(
                "Owner public key not found".to_string(),
            ))?;
        result_key = owner_auth_key.0;
        issuer_kind = TrustedIssuerKind::Root;
        info!("load owner public key from zone config");
    } else {
        let system_config_client = get_system_config_client().await?;
        let control_panel_client = ControlPanelClient::new(system_config_client);
        match control_panel_client.get_user_config(iss).await {
            Ok(user_config) => {
                let owner_key = user_config.get_default_key().ok_or(RPCErrors::ReasonError(
                    "User public key not found".to_string(),
                ))?;
                result_key = DecodingKey::from_jwk(&owner_key)
                    .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
                issuer_kind = TrustedIssuerKind::User;
                info!("load user public key from system config for iss={}", iss);
            }
            Err(RPCErrors::KeyNotExist(_)) => {
                //load device config from system config service(not from name-lib)
                let device_config = match control_panel_client.get_device_config(iss).await {
                    Ok(device_config) => device_config,
                    Err(RPCErrors::KeyNotExist(_)) => {
                        warn!("user/device {} config not found in system config", iss);
                        return Err(RPCErrors::ReasonError(
                            "User or device config not found".to_string(),
                        ));
                    }
                    Err(err) => {
                        warn!(
                            "load device {} doc from system config service failed: {}",
                            iss, err
                        );
                        return Err(err);
                    }
                };
                let result_device_key =
                    device_config
                        .get_auth_key(None)
                        .ok_or(RPCErrors::ReasonError(
                            "Device public key not found".to_string(),
                        ))?;
                result_key = result_device_key.0;
                issuer_kind = TrustedIssuerKind::Device;
                info!("load device public key from system config for iss={}", iss);
            }
            Err(err) => {
                warn!(
                    "load user {} doc from system config service failed: {}",
                    iss, err
                );
                return Err(err);
            }
        }
    }

    let trusted_key = TrustedKey {
        key: result_key,
        issuer_kind,
    };
    cache_trustkey(iss, trusted_key.key.clone(), issuer_kind).await;
    Ok(trusted_key)
}

async fn get_trust_public_key(iss: &str, _kid: &Option<String>) -> Result<TrustedKey> {
    let cached_key = load_trustkey_from_cache(iss).await;
    if let Some(cached_key) = cached_key {
        return Ok(cached_key);
    }

    load_trust_public_key_from_source(iss).await
}

fn trusted_jwt_validation() -> Validation {
    let mut validation = Validation::new(Algorithm::EdDSA);
    // We don't have an expected audience for generic trusted JWTs.
    validation.validate_aud = false;
    validation.leeway = TRUSTED_JWT_LEEWAY_SECONDS;
    validation
}

// return (kid, payload)
async fn verify_trusted_jwt(jwt: &str) -> Result<(Value, TrustedIssuerKind)> {
    let header: jsonwebtoken::Header = jsonwebtoken::decode_header(jwt).map_err(|error| {
        error!("JWT decode header error: {}", error);
        login_assertion_denied("login_assertion_invalid")
    })?;

    if header.alg != Algorithm::EdDSA {
        return Err(login_assertion_denied("login_assertion_invalid"));
    }

    let validation = trusted_jwt_validation();

    // Get iss from claims by decoding the payload part (without signature verification)
    // JWT format: header.payload.signature
    let claims = decode_jwt_claim_without_verify(jwt).map_err(|error| {
        error!("decode_jwt_claim_without_verify error: {}", error);
        login_assertion_denied("login_assertion_invalid")
    })?;

    let iss = claims
        .get("iss")
        .and_then(|v| v.as_str())
        .unwrap_or(VERIFY_HUB_ISSUER);

    // try get public key from header.kid
    let trusted_key = get_trust_public_key(iss, &header.kid).await?;

    // verify jwt
    let decoded_token = match jsonwebtoken::decode::<Value>(jwt, &trusted_key.key, &validation) {
        Ok(decoded_token) => decoded_token,
        Err(error) => {
            let should_retry = matches!(error.kind(), ErrorKind::InvalidSignature);
            if should_retry && iss != VERIFY_HUB_ISSUER {
                warn!(
                    "JWT verify failed for iss={}, retrying after trust-key reload: {}",
                    iss, error
                );
                remove_trustkey_from_cache(iss).await;
                let refreshed_key = load_trust_public_key_from_source(iss).await?;
                jsonwebtoken::decode::<Value>(jwt, &refreshed_key.key, &validation).map_err(
                    |retry_error| {
                        error!(
                            "JWT verify error after trust-key reload for iss={}: {}",
                            iss, retry_error
                        );
                        login_assertion_denied("login_assertion_invalid")
                    },
                )?
            } else {
                error!("JWT verify error: {}", error);
                return Err(login_assertion_denied(match error.kind() {
                    ErrorKind::ExpiredSignature => "login_assertion_expired",
                    _ => "login_assertion_invalid",
                }));
            }
        }
    };

    Ok((decoded_token.claims, trusted_key.issuer_kind))
}

async fn verify_verify_hub_jwt(jwt: &str, expected_audience: Option<&str>) -> Result<Value> {
    decode_verify_hub_jwt(jwt, expected_audience, true).await
}

/// `check_exp: false` only identifies a token this hub signed (e.g. which
/// family to spare); it never authorizes anything.
async fn decode_verify_hub_jwt(
    jwt: &str,
    expected_audience: Option<&str>,
    check_exp: bool,
) -> Result<Value> {
    let header: jsonwebtoken::Header = jsonwebtoken::decode_header(jwt).map_err(|error| {
        error!("JWT decode header error: {}", error);
        RPCErrors::InvalidToken("JWT decode header error".to_string())
    })?;

    if header.alg != Algorithm::EdDSA {
        return Err(RPCErrors::InvalidToken(
            "JWT algorithm not allowed".to_string(),
        ));
    }

    let claims = decode_jwt_claim_without_verify(jwt).map_err(|error| {
        error!("decode_jwt_claim_without_verify error: {}", error);
        RPCErrors::InvalidToken("decode_jwt_claim_without_verify error".to_string())
    })?;

    let iss = claims
        .get("iss")
        .and_then(|v| v.as_str())
        .unwrap_or(VERIFY_HUB_ISSUER);

    if iss != VERIFY_HUB_ISSUER {
        return Err(RPCErrors::InvalidToken("JWT kid not allowed".to_string()));
    }

    // Always verify verify-hub issued tokens by verify-hub public key
    let public_key = get_trust_public_key(VERIFY_HUB_ISSUER, &None).await?;

    let mut validation = Validation::new(Algorithm::EdDSA);
    validation.set_issuer(&[VERIFY_HUB_ISSUER]);
    validation.set_required_spec_claims(&["exp", "iss"]);
    validation.validate_exp = check_exp;

    if let Some(aud) = expected_audience {
        validation.set_audience(&[aud]);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
    } else {
        validation.validate_aud = false;
    }

    let decoded_token =
        jsonwebtoken::decode::<Value>(jwt, &public_key.key, &validation).map_err(|error| {
            error!("JWT verify error: {}", error);
            match error.kind() {
                ErrorKind::ExpiredSignature => RPCErrors::TokenExpired("JWT expired".to_string()),
                _ => RPCErrors::InvalidToken("JWT verify error".to_string()),
            }
        })?;

    Ok(decoded_token.claims)
}

async fn mark_used(key: &str, until: u64) {
    TOKEN_CACHE.lock().await.insert(key.to_string(), until);
}

async fn is_used(key: &str) -> bool {
    TOKEN_CACHE.lock().await.contains_key(key)
}

async fn claim_login_nonce(key: &str, login_nonce_ms: u64) -> Result<()> {
    let until_secs = login_nonce_ms.saturating_add(LOGIN_NONCE_WINDOW_MS) / 1_000 + 1;
    if !claim_unused(key.to_string(), until_secs).await {
        return Err(RPCErrors::ReasonError("Login nonce already used".to_string()));
    }
    Ok(())
}

/// Marks `key` used; `false` when it already was, so of concurrent callers only one gets `true`.
async fn claim_unused(key: String, until: u64) -> bool {
    match TOKEN_CACHE.lock().await.entry(key) {
        Entry::Occupied(_) => false,
        Entry::Vacant(entry) => {
            entry.insert(until);
            true
        }
    }
}

/**
curl -X POST http://127.0.0.1/kapi/verify_hub -H "Content-Type: application/json" -d '{"method": "login","params":{"type":"jwt","jwt":"eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJodHRwczovL3d3dy53aGl0ZS5ib3Vjay5pbyIsImF1ZCI6Imh0dHBzOi8vd3d3LndoaXRlLmJvdWNrLmlvIiwiZXhwIjoxNzI3NzIwMDAwLCJpYXQiOjE3Mjc3MTY0MDAsInVzZXJpZCI6ImRpZDpleGFtcGxlOjEyMzQ1Njc4OTAiLCJhcHBpZCI6InN5c3RvbSIsInVzZXJuYW1lIjoiYWxpY2UifQ.6XQ56XQ56XQ56XQ56XQ56XQ56XQ56XQ56XQ56XQ5"}}'
curl -X POST http://127.0.0.1:3300/kapi/verify_hub -H "Content-Type: application/json" -d '{"method": "login","params":{"type":"password","username":"eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJodHRwczovL3d3dy53aGl0ZS5ib3Vjay5pbyIsImF1ZCI6Imh0dHBzOi8vd3d3LndoaXRlLmJvdWNrLmlvIiwiZXhwIjoxNzI3NzIwMDAwLCJpYXQiOjE3Mjc3MTY0MDAsInVzZXJpZCI6ImRpZDpleGFtcGxlOjEyMzQ1Njc4OTAiLCJhcHBpZCI6InN5c3RvbSIsInVzZXJuYW1lIjoiYWxpY2UifQ.6XQ56XQ56XQ56XQ56XQ56XQ56XQ56XQ56XQ56XQ5"}}'
 */
struct HubState {
    families: FamilyStore,
    zone: Arc<dyn ZoneDirectory>,
    federation: Arc<dyn FederationPeer>,
    /// Documents behind cross-Zone login assertions (name service in production).
    custody: Arc<dyn CustodyResolver>,
    federation_codes: FederationCodes,
    app_login_codes: AppLoginCodes,
    last_family_gc: AtomicU64,
}

/// App login codes already exchanged (EXT-09): one exchange per code; a retry with the
/// same nonce gets the pair already issued, another nonce is refused. In memory, kept for
/// the code's lifetime; Control Panel also marks the record consumed.
#[derive(Default)]
struct AppLoginCodes {
    consumed: std::sync::Mutex<HashMap<String, ConsumedAppLoginCode>>,
}

#[derive(Clone)]
struct ConsumedAppLoginCode {
    nonce: String,
    user_id: String,
    token_pair: TokenPair,
    at: u64,
}

impl AppLoginCodes {
    fn lookup(&self, invite_id: &str, now: u64) -> Option<ConsumedAppLoginCode> {
        let mut consumed = self
            .consumed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        consumed.retain(|_, entry| entry.at + APP_LOGIN_CODE_TTL_SECS > now);
        consumed.get(invite_id).cloned()
    }

    fn record(&self, invite_id: &str, entry: ConsumedAppLoginCode) {
        self.consumed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(invite_id.to_string(), entry);
    }
}

#[derive(Clone)]
struct VerifyHubServer {
    state: Arc<HubState>,
    /// The RTCP-verified device the current request came through (`X-Cyfs-Rtcp-Device`,
    /// written only by the gateway); none for HTTPS and in-Zone callers.
    rtcp_device: Option<String>,
}

/// Whether a family may answer again after the D-5 recheck.
enum FamilyRecheck {
    Allowed(FamilyClaims),
    /// The family no longer stands and was removed; the error to report.
    Ended(RPCErrors),
}

enum DidAccount {
    Active(UserSettings),
    Inactive,
    Unknown,
}

impl VerifyHubServer {
    fn new(
        families: FamilyStore,
        zone: Arc<dyn ZoneDirectory>,
        federation: Arc<dyn FederationPeer>,
    ) -> Self {
        Self::with_custody(families, zone, federation, Arc::new(NameServiceResolver))
    }

    fn with_custody(
        families: FamilyStore,
        zone: Arc<dyn ZoneDirectory>,
        federation: Arc<dyn FederationPeer>,
        custody: Arc<dyn CustodyResolver>,
    ) -> Self {
        VerifyHubServer {
            rtcp_device: None,
            state: Arc::new(HubState {
                families,
                zone,
                federation,
                custody,
                federation_codes: FederationCodes::default(),
                app_login_codes: AppLoginCodes::default(),
                last_family_gc: AtomicU64::new(0),
            }),
        }
    }

    fn families(&self) -> &FamilyStore {
        &self.state.families
    }

    async fn gc(&self) {
        let now = buckyos_get_unix_timestamp();
        TOKEN_CACHE.lock().await.retain(|_, until| *until > now);
        let last = self.state.last_family_gc.load(Ordering::Relaxed);
        if now >= last + FAMILY_GC_INTERVAL_SECONDS
            && self
                .state
                .last_family_gc
                .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            if let Err(error) = self.families().gc(now).await {
                warn!("session family gc failed: {}", error);
            }
        }
    }

    async fn revoke_family(&self, session_key: &str) {
        if let Err(error) = self.families().remove(session_key).await {
            error!("revoke session family {} failed: {}", session_key, error);
        }
    }

    async fn issue_family(
        &self,
        session: SessionSubject,
        source: Option<SessionSource>,
        absolute_exp: Option<u64>,
    ) -> Result<TokenPair> {
        let now = buckyos_get_unix_timestamp();
        let stamp = fresh_stamp(now, absolute_exp);
        let token_pair = sign_pair(&session, &stamp).await?;
        self.families()
            .insert(&FamilyRecord {
                session,
                stamp,
                source,
                parent_key: None,
                absolute_exp,
                created_at: now,
                previous: None,
            })
            .await?;
        Ok(token_pair)
    }

    /// The account a user session is issued for or refreshed as: it exists and is Active.
    async fn active_account(&self, user_id: &str) -> Result<UserSettings> {
        let user_settings = self
            .state
            .zone
            .user_settings(user_id)
            .await?
            .ok_or_else(account_state_denied)?;
        reject_root_user_settings(&user_settings)?;
        require_active_user_settings(&user_settings)?;
        Ok(user_settings)
    }

    async fn resolve_user_auth_target(
        &self,
        user_id: &str,
        target: &AuthTarget,
    ) -> Result<AuthTarget> {
        match target {
            AuthTarget::App { app_instance_id } => {
                let decision = self
                    .state
                    .zone
                    .app_availability(user_id, app_instance_id)
                    .await
                    .map_err(|error| {
                        warn!(
                            "app availability check failed user={} app_instance_id={}: {}",
                            user_id, app_instance_id, error
                        );
                        match error {
                            RPCErrors::KeyNotExist(_) | RPCErrors::NoPermission(_) => {
                                RPCErrors::NoPermission("AppAccessDenied".to_string())
                            }
                            error => error,
                        }
                    })?;
                if !decision.allowed {
                    warn!(
                        "app availability denied user={} app_instance_id={} reason={}",
                        user_id, app_instance_id, decision.reason
                    );
                    return Err(RPCErrors::NoPermission("AppAccessDenied".to_string()));
                }
                Ok(AuthTarget::app(decision.app_instance_id))
            }
            AuthTarget::System { service_id } => {
                if !is_system_login_target(service_id.as_str()) {
                    return Err(RPCErrors::NoPermission(format!(
                        "system service '{}' does not allow interactive user login",
                        service_id
                    )));
                }
                Ok(target.clone())
            }
        }
    }

    async fn validate_password_login(
        &self,
        username: &str,
        password: &str,
        target: &AuthTarget,
        login_nonce: u64,
    ) -> Result<(UserSettings, String)> {
        check_login_nonce_time(login_nonce, current_login_nonce_millis()).inspect_err(|error| {
            warn!(
                "login_nonce outside allowed window user={} target={} limit_ms={}: {}",
                username,
                target.canonical_key(),
                LOGIN_NONCE_WINDOW_MS,
                error
            );
        })?;

        let session_key = family_key(username, target, login_nonce);
        if is_used(session_key.as_str()).await {
            warn!(
                "{} login nonce {} already used, this is a REPLAY ATTACK!",
                username, login_nonce
            );
            warn!(
                "Revoking session {} due to replay attack detection",
                session_key
            );
            self.revoke_family(session_key.as_str()).await;
            return Err(RPCErrors::ReasonError(
                "Login nonce already used".to_string(),
            ));
        }

        let user_settings = self
            .state
            .zone
            .user_settings(username)
            .await?
            .ok_or(RPCErrors::InvalidPassword)?;
        reject_root_user_settings(&user_settings)?;

        if user_settings.password_state == PasswordState::Unset {
            info!("{} has not set a password yet", username);
            return Err(AccessDenial::new(DenyReason::CredentialState)
                .with_detail("password_unset")
                .into_rpc_error());
        }
        if user_settings.password.is_empty() {
            warn!(
                "{} has no stored password and cannot log in by password",
                username
            );
            return Err(RPCErrors::InvalidPassword);
        }

        let password_hash_input = STANDARD
            .decode(password)
            .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;

        let salt = format!("{}{}", user_settings.password, login_nonce);
        let hash = Sha256::digest(salt.clone()).to_vec();
        if hash != password_hash_input {
            warn!("{} login by password failed, password is wrong!", username);
            return Err(RPCErrors::InvalidPassword);
        }

        Ok((user_settings, session_key))
    }

    /// D-5: before a family answers again (refresh, grace, delegation) its principal, ceiling,
    /// source and parent are checked anew. A denial or an ended parent removes the family.
    async fn recheck_family(&self, family: &FamilyRecord) -> Result<FamilyRecheck> {
        let key = family.key();
        let now = buckyos_get_unix_timestamp();
        let parent_ended = match family.parent_key.as_deref() {
            Some(parent) => !self.families().is_live(parent, now).await?,
            None => false,
        };
        if parent_ended || !family.is_live(now) {
            info!(
                "session family {} ended with its parent or absolute expiry",
                key
            );
            self.revoke_family(&key).await;
            return Ok(FamilyRecheck::Ended(family_invalidated()));
        }
        if is_account_cli(family.session.principal_kind, &family.session.target) {
            warn!("session family {} is an account's command line, which never has one", key);
            self.revoke_family(&key).await;
            return Ok(FamilyRecheck::Ended(family_invalidated()));
        }
        match self.recheck_principal(family).await {
            Ok(claims) => Ok(FamilyRecheck::Allowed(claims)),
            Err(error) if AccessDenial::from_rpc_error(&error).is_some() => {
                warn!("session family {} refused on recheck: {}", key, error);
                self.revoke_family(&key).await;
                Ok(FamilyRecheck::Ended(error))
            }
            Err(error) => Err(error),
        }
    }

    /// The claims the family may carry now: never wider than the account's current type.
    async fn recheck_principal(&self, family: &FamilyRecord) -> Result<FamilyClaims> {
        let session = &family.session;
        let mut claims = session.claims.clone();
        match session.principal_kind {
            SessionPrincipalKind::User if claims.external => {}
            SessionPrincipalKind::User => {
                let user_settings = self.active_account(&session.subject).await?;
                claims = claims.narrowed(&SessionCeiling::for_user_type(user_settings.user_type));
                // An App-signed-in session targeting the App that vouched for the account:
                // its availability is the App login source check below, not the policy.
                // The same App's customer link targets the Zone root and keeps the policy.
                let vouched_by_app = matches!(family.source, Some(SessionSource::AppLogin { .. } | SessionSource::ResourceShare { .. }))
                    && matches!(session.target, AuthTarget::App { .. });
                // A cross-Zone account family targets a service no one signs in to
                // interactively; its binding is checked below.
                let cross_zone = matches!(family.source, Some(SessionSource::CrossZone { .. }));
                if !vouched_by_app && !cross_zone {
                    self.resolve_user_auth_target(&session.subject, &session.target)
                        .await?;
                }
            }
            SessionPrincipalKind::Device => {
                self.require_registered_device(&session.subject).await?
            }
            SessionPrincipalKind::Agent => validate_agent_principal(&session.subject).await?,
            SessionPrincipalKind::App => {
                check_app_principal_target(self.state.zone.as_ref(), &session.subject, &session.target).await?
            }
            SessionPrincipalKind::System => {}
        }
        match &family.source {
            Some(SessionSource::ResourceShare { invite_id, did }) => {
                if !self.state.zone.has_share_acceptance(invite_id, did, &session.target).await? {
                    return Err(AccessDenial::new(DenyReason::ResourceGrantMissing).into_rpc_error());
                }
            }
            Some(SessionSource::ExclusiveInvite { invite_id, .. }) => {
                self.require_active_invite(invite_id).await?;
            }
            Some(SessionSource::CrossZone { did }) => {
                // Still the account the DID is bound to, for a target that signs in accounts.
                let bound = match DID::from_str(did) {
                    Ok(did) => matches!(self.account_for_did(&did).await?,
                        DidAccount::Active(user) if user.user_id == session.subject),
                    Err(_) => false,
                };
                if !bound || cross_zone_session_kind(&session.target) != Some(CrossZoneSessionKind::Account) {
                    return Err(AccessDenial::new(DenyReason::AccountState)
                        .with_detail("did_binding_removed")
                        .into_rpc_error());
                }
            }
            Some(SessionSource::AppLogin {
                app_instance_id,
                invite_id,
                ..
            }) => {
                self.require_active_invite(invite_id).await?;
                let instance = app_instance_id.parse::<AppInstanceId>().map_err(|error| {
                    RPCErrors::ReasonError(format!("family app instance: {error}"))
                })?;
                if let Err(denial) = self.state.zone.app_login_available(&instance).await? {
                    return Err(denial.into_rpc_error());
                }
            }
            _ => {}
        }
        Ok(claims)
    }

    /// Who may open an account's command line session: the account with its registered key, or the
    /// Zone owner with the owner key for their own account.
    async fn authorize_account_cli(
        &self,
        jwt: &str,
        assertion: &RPCSessionToken,
        issuer_kind: TrustedIssuerKind,
        claims: &FamilyClaims,
    ) -> Result<()> {
        let user_id = assertion.sub.as_deref().unwrap_or_default();
        if assertion.jti.as_deref().is_none_or(|jti| jti.trim().is_empty()) {
            return Err(login_assertion_denied("login_assertion_invalid"));
        }
        if claims.restricted {
            return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed)
                .with_detail("buckycli")
                .into_rpc_error());
        }
        match issuer_kind {
            TrustedIssuerKind::User if assertion.iss.as_deref() == Some(user_id) => {
                // The trust key cache never expires: a replaced key must not sign in again.
                let current = self.state.zone.user_auth_key(user_id).await?;
                if !current.is_some_and(|key| {
                    jsonwebtoken::decode::<Value>(jwt, &key, &trusted_jwt_validation()).is_ok()
                }) {
                    remove_trustkey_from_cache(user_id).await;
                    return Err(login_assertion_denied("login_assertion_invalid"));
                }
                Ok(())
            }
            TrustedIssuerKind::Root
                if self.state.zone.zone_owner_user_id().await?.as_deref() == Some(user_id) =>
            {
                Ok(())
            }
            _ => Err(login_assertion_denied("login_assertion_subject_mismatch")),
        }
    }

    /// Devices log in again by themselves: one the Zone removed is refused
    /// although its key is still cached here.
    async fn require_registered_device(&self, device: &str) -> Result<()> {
        if self.state.zone.device_registered(device).await? {
            return Ok(());
        }
        Err(AccessDenial::new(DenyReason::AccountState)
            .with_detail("device_not_registered")
            .into_rpc_error())
    }

    async fn require_active_invite(&self, invite_id: &str) -> Result<()> {
        let active = self
            .state
            .zone
            .exclusive_invite(invite_id)
            .await?
            .is_some_and(|invite| invite.state == InviteState::Active);
        if !active {
            return Err(AccessDenial::new(DenyReason::SourceRevoked)
                .with_detail("invite_revoked")
                .into_rpc_error());
        }
        Ok(())
    }

    async fn refuse_presented_refresh(
        &self,
        presented: &PresentedRefresh,
        presentation: RefreshPresentation,
    ) -> RPCErrors {
        if presentation == RefreshPresentation::Missing {
            warn!(
                "Refresh reuse detected (cache-miss), revoking session: {}",
                presented.session_key
            );
            self.revoke_family(presented.session_key.as_str()).await;
            family_invalidated()
        } else {
            warn!(
                "Refresh reuse detected (jti-mismatch), revoking session: {}",
                presented.session_key
            );
            self.revoke_family(presented.session_key.as_str()).await;
            refresh_credential_denied("refresh_token_reused")
        }
    }

    /// The local account `did` belongs to: `users/<id>/doc` names it. Root never maps.
    async fn account_for_did(&self, did: &DID) -> Result<DidAccount> {
        if let Some(user_id) = self.state.zone.native_login_binding(did).await? {
            let settings = self.state.zone.user_settings(&user_id).await?;
            return Ok(match settings {
                Some(account) if !is_root_userid(&user_id) && account.user_id == user_id
                    && account.user_type.can_login() && user_is_active(&account) => DidAccount::Active(account),
                _ => DidAccount::Inactive,
            });
        }
        let mut inactive = false;
        for user_id in self.state.zone.list_users().await? {
            if is_root_userid(&user_id) {
                continue;
            }
            let Some(doc) = self.state.zone.user_doc(&user_id).await? else {
                continue;
            };
            if doc.did != *did {
                continue;
            }
            let Some(user_settings) = self.state.zone.user_settings(&user_id).await? else {
                continue;
            };
            if !user_settings.user_type.can_login() {
                continue;
            }
            if user_is_active(&user_settings) {
                return Ok(DidAccount::Active(user_settings));
            }
            inactive = true;
        }
        Ok(if inactive {
            DidAccount::Inactive
        } else {
            DidAccount::Unknown
        })
    }
}

/// Login decision for an exclusive invite link (contract §5.3), in order: invite missing or
/// revoked, credential of another kind (a code presented as a link or the reverse), account
/// not Active (or not Limited), password already set, then the credential.
fn exclusive_invite_decision<'a>(
    invite: Option<&'a ExclusiveInvite>,
    account: Option<&'a UserSettings>,
    secret_digest: &str,
    kind: InviteCredentialKind,
    now: u64,
) -> std::result::Result<(&'a ExclusiveInvite, &'a UserSettings), AccessDenial> {
    let Some(invite) = invite.filter(|invite| invite.state == InviteState::Active) else {
        return Err(InviteLoginRefusal::Revoked.denial());
    };
    if invite.credential.kind != kind {
        return Err(AccessDenial::new(DenyReason::EntryUnavailable).with_detail("credential_kind"));
    }
    let Some(account) =
        account.filter(|account| account.user_id == invite.user_id && user_is_active(account))
    else {
        return Err(InviteLoginRefusal::AccountInactive.denial());
    };
    if account.password_state == PasswordState::Set {
        return Err(InviteLoginRefusal::PasswordRequired.denial());
    }
    if account.user_type != UserType::Limited {
        return Err(InviteLoginRefusal::AccountInactive
            .denial()
            .with_detail("not_limited"));
    }
    invite
        .check_credential(secret_digest, now)
        .map_err(InviteLoginRefusal::denial)?;
    Ok((invite, account))
}

fn revoke_request_matches(request: &RevokeFamiliesRequest, family: &FamilyRecord) -> bool {
    let method_matches = request.auth_method.map_or(true, |method| {
        family.session.claims.auth_method == Some(method)
    });
    let source_matches = match (request.source_invite_id.as_deref(), &family.source) {
        (None, _) => true,
        (Some(id), Some(SessionSource::ExclusiveInvite { invite_id, .. }))
        | (Some(id), Some(SessionSource::AppLogin { invite_id, .. })) => invite_id == id,
        (Some(_), _) => false,
    };
    let app_matches = match (request.source_app_instance_id.as_deref(), &family.source) {
        (None, _) => true,
        (Some(id), Some(SessionSource::AppLogin { app_instance_id, .. })) => app_instance_id == id,
        (Some(_), _) => false,
    };
    method_matches && source_matches && app_matches
}

fn valid_record_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn require_field(method: &str, name: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(RPCErrors::ParseRequestError(format!(
            "{method}: {name} is required"
        )));
    }
    Ok(())
}

fn parse_did_field(method: &str, name: &str, value: &str) -> Result<DID> {
    DID::from_str(value)
        .map_err(|error| RPCErrors::ParseRequestError(format!("{method}: invalid {name}: {error}")))
}

#[async_trait]
impl VerifyHubApiHandler for VerifyHubServer {
    async fn handle_login_by_jwt(&self, jwt: &str, target: &AuthTarget) -> Result<TokenPair> {
        self.gc().await;

        // Step 1: Verify JWT signature (include exp) and extract payload
        // The incoming JWT is signed by a trusted entity (device/owner)
        let (jwt_payload, issuer_kind) = verify_trusted_jwt(jwt).await?;
        if issuer_kind == TrustedIssuerKind::VerifyHub {
            return Err(RPCErrors::InvalidToken(
                "verify-hub session tokens cannot be exchanged as LoginAssertions".to_string(),
            ));
        }

        // Step 2: Extract required fields from JWT payload
        let rpc_session_token: RPCSessionToken =
            serde_json::from_value(jwt_payload).map_err(|error| {
                error!(
                    "Failed to parse RPCSessionToken from JWT payload: {}",
                    error
                );
                RPCErrors::ReasonError(
                    "Failed to parse RPCSessionToken from JWT payload".to_string(),
                )
            })?;
        let userid = rpc_session_token
            .sub
            .clone()
            .ok_or(RPCErrors::ReasonError("Missing sub".to_string()))?;
        reject_root_session_subject(userid.as_str())?;
        let appid = rpc_session_token
            .appid
            .clone()
            .ok_or(RPCErrors::ReasonError("Missing appid".to_string()))?;
        let token_jti = rpc_session_token
            .jti
            .clone()
            .ok_or(RPCErrors::ReasonError("Missing jti".to_string()))?;
        if rpc_session_token.extra.get("purpose").and_then(Value::as_str)
            == Some(OWNER_SUDO_PURPOSE)
        {
            return Err(login_assertion_denied("login_assertion_is_sudo_statement"));
        }
        if rpc_session_token.extra.contains_key(TOKEN_USE_CLAIM)
            || rpc_session_token
                .extra
                .contains_key(TOKEN_TARGET_KIND_CLAIM)
        {
            return Err(RPCErrors::InvalidToken(
                "LoginAssertion cannot contain session target/use claims".to_string(),
            ));
        }
        if appid != target.appid_claim() {
            return Err(RPCErrors::InvalidToken(
                "LoginAssertion appid does not match requested target".to_string(),
            ));
        }
        let principal_kind = if issuer_kind == TrustedIssuerKind::Device {
            if matches!(target, AuthTarget::App { .. }) {
                SessionPrincipalKind::App
            } else if rpc_session_token.iss.as_deref() == Some(userid.as_str()) {
                SessionPrincipalKind::Device
            } else {
                SessionPrincipalKind::System
            }
        } else if issuer_kind == TrustedIssuerKind::Agent {
            if userid != rpc_session_token.iss.as_deref().unwrap_or_default() {
                return Err(RPCErrors::InvalidToken(
                    "Agent token sub and iss must both be the canonical AgentDID".to_string(),
                ));
            }
            SessionPrincipalKind::Agent
        } else {
            SessionPrincipalKind::User
        };
        let claims = if principal_kind == SessionPrincipalKind::User {
            let user_settings = self.active_account(&userid).await?;
            FamilyClaims::account(AuthMethod::Assertion, user_settings.user_type)
        } else {
            FamilyClaims::default()
        };
        let account_cli = is_account_cli(principal_kind, target);
        let target = if account_cli {
            self.authorize_account_cli(jwt, &rpc_session_token, issuer_kind, &claims)
                .await?;
            target.clone()
        } else if principal_kind == SessionPrincipalKind::User {
            self.resolve_user_auth_target(&userid, target).await?
        } else {
            target.clone()
        };
        match principal_kind {
            SessionPrincipalKind::App => {
                check_app_principal_target(self.state.zone.as_ref(), &userid, &target).await?
            }
            SessionPrincipalKind::Device => self.require_registered_device(&userid).await?,
            _ => {}
        }

        // ============================================================
        // FIRST LOGIN FLOW: Using trusted device/owner JWT
        // The incoming JWT is signed by a trusted entity (device/owner)
        // ============================================================
        info!(
            "Handle LoginAssertion exchange for sub: {}, target: {}",
            userid,
            target.canonical_key()
        );

        let assertion_issuer = rpc_session_token
            .iss
            .as_deref()
            .ok_or_else(|| RPCErrors::InvalidToken("LoginAssertion missing issuer".to_string()))?;
        let assertion_key = format!("assertion:{assertion_issuer}:{userid}:{token_jti}");

        // Step 4: Mark this login JWT used, refusing one that already was (replay protection)
        let now = buckyos_get_unix_timestamp();
        let used_until = rpc_session_token
            .exp
            .unwrap_or(0)
            .saturating_add(TRUSTED_JWT_LEEWAY_SECONDS)
            .max(now + SESSION_TOKEN_EXPIRE_SECONDS);
        if !claim_unused(assertion_key, used_until).await {
            return Err(login_assertion_denied("login_assertion_used"));
        }

        // Step 5: Generate new session_id for this login session
        let session_id = if principal_kind == SessionPrincipalKind::App {
            app_login_session_id(jwt)
        } else {
            rand::thread_rng().gen()
        };
        let session = SessionSubject {
            subject: userid.clone(),
            principal_kind,
            target,
            session_id,
            claims,
        };
        let session_key = session.family_key();

        // Step 6: Open the family; an account's command line gets one short session and no family
        let token_pair = if account_cli {
            let jti = rand::thread_rng().gen::<u64>().to_string();
            let session_token = sign_session_token(
                &session,
                TokenUse::Session,
                &jti,
                now + SUDO_SESSION_TOKEN_EXPIRE_SECONDS,
                None,
                false,
            )
            .await?;
            TokenPair {
                session_token: session_token.to_string(),
                refresh_token: String::new(),
            }
        } else {
            self.issue_family(session, None, None).await?
        };

        info!(
            "Login successful for user: {}. Session: {}. Token pair generated.",
            userid, session_key
        );

        Ok(token_pair)
    }

    async fn handle_refresh_token(&self, refresh_jwt: &str) -> Result<TokenPair> {
        self.gc().await;
        let presented =
            verify_presented_refresh(refresh_jwt)
                .await
                .map_err(|error| match error {
                    RPCErrors::TokenExpired(_) => {
                        refresh_credential_denied("refresh_token_expired")
                    }
                    RPCErrors::InvalidToken(_) => {
                        refresh_credential_denied("refresh_token_invalid")
                    }
                    other => other,
                })?;
        let now = buckyos_get_unix_timestamp();
        let family = self.families().get(presented.session_key.as_str()).await?;
        let presentation = classify_refresh_presentation(family.as_ref(), &presented.jti, now);
        let family = match (family, presentation) {
            (Some(family), RefreshPresentation::Current | RefreshPresentation::Grace) => family,
            (_, presentation) => {
                return Err(self
                    .refuse_presented_refresh(&presented, presentation)
                    .await)
            }
        };
        let claims = match self.recheck_family(&family).await? {
            FamilyRecheck::Allowed(claims) => claims,
            FamilyRecheck::Ended(error) => return Err(error),
        };

        if presentation == RefreshPresentation::Grace {
            if claims != family.session.claims {
                self.families()
                    .update_claims(presented.session_key.as_str(), &claims)
                    .await?;
            }
            info!(
                "Refresh within grace period for session: {}, returning current token pair",
                presented.session_key
            );
            let session = SessionSubject {
                claims,
                ..family.session
            };
            return sign_pair(&session, &family.stamp).await;
        }

        info!(
            "Handle refresh token request for session: {}",
            presented.session_key
        );

        let session = SessionSubject {
            claims: claims.clone(),
            ..family.session.clone()
        };
        let stamp = fresh_stamp(now, family.absolute_exp);
        let token_pair = sign_pair(&session, &stamp).await?;

        match self.families().rotate(
            presented.session_key.as_str(),
            presented.jti.as_str(),
            &stamp,
            &claims,
            now,
        )
        .await?
        {
            RefreshCommit::Committed => {
                info!(
                    "Refresh successful for session: {}. New token pair generated.",
                    presented.session_key
                );
                Ok(token_pair)
            }
            RefreshCommit::Grace(current) => {
                info!(
                    "Concurrent refresh for session: {} already rotated, returning current token pair",
                    presented.session_key
                );
                sign_pair(&current.session, &current.stamp).await
            }
            RefreshCommit::LoggedOut => {
                warn!(
                    "Refresh for session: {} lost to a logout, not committing",
                    presented.session_key
                );
                Err(family_invalidated())
            }
            RefreshCommit::Reused => {
                warn!(
                    "Refresh reuse detected (concurrent rotation), revoking session: {}",
                    presented.session_key
                );
                self.revoke_family(presented.session_key.as_str()).await;
                Err(refresh_credential_denied("refresh_token_reused"))
            }
        }
    }

    async fn handle_logout(&self, refresh_jwt: &str) -> Result<bool> {
        self.gc().await;
        let presented = verify_presented_refresh(refresh_jwt).await?;
        let now = buckyos_get_unix_timestamp();
        let family = self.families().get(presented.session_key.as_str()).await?;
        match classify_refresh_presentation(family.as_ref(), &presented.jti, now) {
            RefreshPresentation::Current | RefreshPresentation::Grace => {}
            presentation => {
                return Err(self
                    .refuse_presented_refresh(&presented, presentation)
                    .await)
            }
        }

        info!(
            "Handle logout request for session: {}",
            presented.session_key
        );
        self.revoke_family(presented.session_key.as_str()).await;
        info!("Logout successful for session: {}", presented.session_key);

        Ok(true)
    }

    async fn handle_login_by_password(
        &self,
        username: &str,
        password: &str,
        target: &AuthTarget,
        login_nonce: u64,
    ) -> Result<LoginByPasswordResponse> {
        self.gc().await;
        reject_root_session_subject(username)?;

        let (user_settings, nonce_key) = self
            .validate_password_login(username, password, target, login_nonce)
            .await?;
        require_active_user_settings(&user_settings)?;
        let target = self.resolve_user_auth_target(username, target).await?;

        info!(
            "Password login successful for user: {}. Generating token pair.",
            username
        );

        let session = SessionSubject {
            subject: username.to_string(),
            principal_kind: SessionPrincipalKind::User,
            target,
            session_id: login_nonce,
            claims: FamilyClaims::account(AuthMethod::Password, user_settings.user_type),
        };
        // The nonce replay cache is memory only; a family of this nonce surviving
        // a restart still marks the login as already used.
        if self
            .families()
            .get(session.family_key().as_str())
            .await?
            .is_some()
        {
            warn!(
                "{} login nonce {} already opened a family",
                username, login_nonce
            );
            return Err(RPCErrors::ReasonError(
                "Login nonce already used".to_string(),
            ));
        }
        claim_login_nonce(&nonce_key, login_nonce).await?;
        let token_pair = self.issue_family(session, None, None).await?;

        info!("Session family opened: {}", nonce_key);

        Ok(LoginByPasswordResponse {
            user_info: user_settings.to_user_info(),
            session_token: token_pair.session_token,
            refresh_token: token_pair.refresh_token,
        })
    }

    async fn handle_sudo_by_password(
        &self,
        username: &str,
        password: &str,
        target: &AuthTarget,
        aud: Option<String>,
        login_nonce: u64,
        expires_in_secs: Option<u64>,
    ) -> Result<SudoByPasswordResponse> {
        self.gc().await;
        reject_root_session_subject(username)?;

        let (user_settings, nonce_key) = self
            .validate_password_login(username, password, target, login_nonce)
            .await?;
        require_active_user_settings(&user_settings)?;
        let ceiling = SessionCeiling::for_user_type(user_settings.user_type);
        if ceiling.restricted {
            return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed)
                .with_detail("sudo")
                .into_rpc_error());
        }
        let target = self.resolve_user_auth_target(username, target).await?;

        let session = SessionSubject {
            subject: username.to_string(),
            principal_kind: SessionPrincipalKind::User,
            target,
            session_id: login_nonce,
            claims: FamilyClaims::account(AuthMethod::Password, user_settings.user_type),
        };
        let exp = buckyos_get_unix_timestamp() + sudo_session_expire_seconds(expires_in_secs);
        let jti = rand::thread_rng().gen::<u64>().to_string();
        let session_token =
            sign_session_token(&session, TokenUse::Session, &jti, exp, aud, true).await?;

        claim_login_nonce(&nonce_key, login_nonce).await?;
        info!("Sudo session token issued for session: {}", nonce_key);

        Ok(SudoByPasswordResponse {
            session_token: session_token.to_string(),
        })
    }

    async fn handle_sudo_by_jwt(
        &self,
        jwt: &str,
        target: &AuthTarget,
        aud: Option<String>,
        expires_in_secs: Option<u64>,
    ) -> Result<SudoByPasswordResponse> {
        self.gc().await;
        let (claims, issuer_kind) = verify_trusted_jwt(jwt).await.map_err(|error| {
            match AccessDenial::from_rpc_error(&error).and_then(|denial| denial.detail) {
                Some(detail) if detail == "login_assertion_expired" => {
                    owner_sudo_denied("owner_sudo_expired")
                }
                Some(_) => owner_sudo_denied("owner_sudo_signature_invalid"),
                None => error,
            }
        })?;
        if issuer_kind != TrustedIssuerKind::Root {
            return Err(owner_sudo_denied("owner_sudo_signature_invalid"));
        }
        let statement: OwnerSudoStatement = serde_json::from_value(claims)
            .map_err(|_| owner_sudo_denied("owner_sudo_invalid"))?;
        let now = buckyos_get_unix_timestamp();
        if statement.purpose != OWNER_SUDO_PURPOSE
            || statement.jti.trim().is_empty()
            || statement.exp < statement.iat
            || statement.exp - statement.iat > OWNER_SUDO_STATEMENT_MAX_TTL_SECONDS
            || statement.iat > now + OWNER_SUDO_STATEMENT_LEEWAY_SECONDS
            || statement.appid != target.appid_claim()
        {
            return Err(owner_sudo_denied("owner_sudo_invalid"));
        }
        if statement.zone != self.state.zone.zone_did().await?.to_string() {
            return Err(owner_sudo_denied("owner_sudo_other_zone"));
        }
        let owner = self
            .state
            .zone
            .zone_owner_user_id()
            .await?
            .ok_or_else(|| owner_sudo_denied("owner_sudo_not_owner"))?;
        if statement.sub != owner {
            return Err(owner_sudo_denied("owner_sudo_not_owner"));
        }
        let replay_key = format!("owner_sudo:{}:{}", statement.sub, statement.jti);
        if is_used(replay_key.as_str()).await {
            return Err(owner_sudo_denied("owner_sudo_used"));
        }

        let user_settings = self.active_account(&statement.sub).await?;
        if SessionCeiling::for_user_type(user_settings.user_type).restricted {
            return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed)
                .with_detail("sudo")
                .into_rpc_error());
        }
        let target = self
            .resolve_user_auth_target(&statement.sub, target)
            .await?;
        let session = SessionSubject {
            subject: statement.sub.clone(),
            principal_kind: SessionPrincipalKind::User,
            target,
            session_id: rand::thread_rng().gen(),
            claims: FamilyClaims::account(AuthMethod::Assertion, user_settings.user_type),
        };
        mark_used(
            replay_key.as_str(),
            statement.exp + OWNER_SUDO_STATEMENT_LEEWAY_SECONDS,
        )
        .await;
        let exp = now + sudo_session_expire_seconds(expires_in_secs);
        let jti = rand::thread_rng().gen::<u64>().to_string();
        let session_token =
            sign_session_token(&session, TokenUse::Session, &jti, exp, aud, true).await?;
        info!("Owner-signed sudo session token issued for {}", statement.sub);

        Ok(SudoByPasswordResponse {
            session_token: session_token.to_string(),
        })
    }

    async fn handle_delegate_user_session(
        &self,
        caller_token: Option<&str>,
        source_session_token: &str,
        target: &AuthTarget,
    ) -> Result<DelegateUserSessionResult> {
        self.gc().await;
        authorize_control_panel_caller(caller_token, "delegate_user_session").await?;
        let delegable = match target {
            AuthTarget::App { .. } => true,
            AuthTarget::System { service_id } => is_system_delegation_target(service_id.as_str()),
        };
        if !delegable {
            return Err(RPCErrors::NoPermission(
                "delegate_user_session only issues App targets and delegable system services".to_string(),
            ));
        }
        let Some(source) = verify_delegation_source(source_session_token).await? else {
            return Ok(DelegateUserSessionResult::SourceInactive);
        };
        let now = buckyos_get_unix_timestamp();
        let Some(source_family) = self
            .families()
            .get(source.session_key.as_str())
            .await?
            .filter(|family| family.is_live(now))
        else {
            info!(
                "delegation source session is not active: {}",
                source.session_key
            );
            return Ok(DelegateUserSessionResult::SourceInactive);
        };
        let mut claims = match self.recheck_family(&source_family).await? {
            FamilyRecheck::Allowed(claims) => claims,
            FamilyRecheck::Ended(_) => return Ok(DelegateUserSessionResult::SourceInactive),
        };
        if claims.external {
            if !matches!(target, AuthTarget::System { service_id } if service_id.as_str() == AIWORKSPACE_UNIQUE_ID)
                || !claims.restricted
                || !claims.scopes.contains(&SessionScope::AiWorkspace)
            {
                return Ok(DelegateUserSessionResult::AccessDenied);
            }
            claims = claims.narrowed(&SessionCeiling::restricted([SessionScope::AiWorkspace]));
        }
        let target = match self
            .resolve_user_auth_target(source.user_id.as_str(), target)
            .await
        {
            Ok(target) => target,
            Err(RPCErrors::NoPermission(_)) => {
                return Ok(DelegateUserSessionResult::AccessDenied);
            }
            Err(error) => return Err(error),
        };

        // A restricted delegation keeps the source's ceiling and dies with the source family;
        // an unrestricted one stays independent. Both keep the source and its absolute expiry.
        let session = SessionSubject {
            subject: source.user_id.clone(),
            principal_kind: SessionPrincipalKind::User,
            target,
            session_id: rand::thread_rng().gen(),
            claims,
        };
        let session_key = session.family_key();
        let stamp = fresh_stamp(now, source_family.absolute_exp);
        let token_pair = sign_pair(&session, &stamp).await?;
        let parent_key = session
            .claims
            .restricted
            .then(|| source.session_key.clone());
        let family = FamilyRecord {
            session,
            stamp,
            source: source_family.source.clone(),
            parent_key,
            absolute_exp: source_family.absolute_exp,
            created_at: now,
            previous: None,
        };
        if !self
            .families()
            .insert_delegated(source.session_key.as_str(), &family, now)
            .await?
        {
            info!(
                "delegation source session ended before commit: {}",
                source.session_key
            );
            return Ok(DelegateUserSessionResult::SourceInactive);
        }
        info!(
            "Delegated session of {} to {}. Session: {}",
            source.session_key,
            family.session.target.canonical_key(),
            session_key
        );
        Ok(DelegateUserSessionResult::Issued(token_pair))
    }

    async fn handle_verify_token(
        &self,
        session_token: &str,
        expected_target: Option<AuthTarget>,
    ) -> Result<bool> {
        self.gc().await;
        let first_dot = session_token.find('.');
        if first_dot.is_none() {
            //this is not a jwt token, use token-store to verify
            return Err(RPCErrors::InvalidToken("not a jwt token".to_string()));
        } else {
            let json_body = verify_verify_hub_jwt(session_token, None).await?;
            let rpc_session_token: RPCSessionToken =
                serde_json::from_value(json_body).map_err(|error| {
                    error!(
                        "Failed to parse RPCSessionToken from JWT payload: {}",
                        error
                    );
                    RPCErrors::ReasonError(
                        "Failed to parse RPCSessionToken from JWT payload".to_string(),
                    )
                })?;

            if let Some(userid) = rpc_session_token.sub.as_deref() {
                reject_root_session_subject(userid)?;
            }

            let claims = validate_verify_hub_token_claims(&rpc_session_token, TokenUse::Session)?;
            token_session_ceiling(&rpc_session_token)?;
            if let Some(expected_target) = expected_target {
                if claims.target != expected_target {
                    return Err(RPCErrors::InvalidToken(
                        "authentication target mismatch".to_string(),
                    ));
                }
            }

            if let Some(invite) = rpc_session_token
                .extra
                .get("resource_share")
                .and_then(|v| v.as_str())
            {
                let key = family_key(
                    rpc_session_token.sub.as_deref().unwrap_or_default(),
                    &claims.target,
                    get_token_session_id(&rpc_session_token)?,
                );
                let family = self
                    .families()
                    .get(&key)
                    .await?
                    .ok_or_else(family_invalidated)?;
                if !matches!(&family.source,Some(SessionSource::ResourceShare { invite_id,.. }) if invite_id == invite)
                {
                    return Err(family_invalidated());
                }
                if let FamilyRecheck::Ended(err) = self.recheck_family(&family).await? {
                    return Err(err);
                }
            }
            Ok(true)
        }
    }

    async fn handle_session_active(&self, session_token: &str) -> Result<bool> {
        let token: RPCSessionToken =
            serde_json::from_value(verify_verify_hub_jwt(session_token, None).await?)
                .map_err(|error| RPCErrors::InvalidToken(error.to_string()))?;
        let claims = validate_verify_hub_token_claims(&token, TokenUse::Session)?;
        let key = family_key(
            token.sub.as_deref().unwrap_or_default(),
            &claims.target,
            get_token_session_id(&token)?,
        );
        let Some(family) = self.families().get(&key).await? else {
            return Ok(false);
        };
        Ok(matches!(
            self.recheck_family(&family).await?,
            FamilyRecheck::Allowed(_)
        ))
    }

    async fn handle_login_by_exclusive_invite(
        &self,
        caller_token: Option<&str>,
        request: ExclusiveInviteLoginRequest,
    ) -> Result<ExclusiveInviteLoginResult> {
        const METHOD: &str = "login_by_exclusive_invite";
        self.gc().await;
        authorize_control_panel_caller(caller_token, METHOD).await?;
        let target = request.target.clone();

        let invite = if valid_record_id(&request.invite_id) {
            self.state.zone.exclusive_invite(&request.invite_id).await?
        } else {
            None
        };
        if invite.as_ref().is_some_and(|i| matches!(&i.issuer, InviteIssuer::User { .. })) {
            require_control_panel_target(&target, METHOD)?;
        }
        let account = match invite
            .as_ref()
            .filter(|invite| invite.state == InviteState::Active)
        {
            Some(invite) => self.state.zone.user_settings(&invite.user_id).await?,
            None => None,
        };
        let now = buckyos_get_unix_timestamp();
        let (invite, account) = match exclusive_invite_decision(
            invite.as_ref(),
            account.as_ref(),
            &invite_secret_digest(&request.secret),
            InviteCredentialKind::Link,
            now,
        ) {
            Ok(granted) => granted,
            Err(denial) => {
                info!(
                    "exclusive invite {} refused: {:?}",
                    request.invite_id, denial.detail
                );
                return Ok(ExclusiveInviteLoginResult::Denied { denial });
            }
        };
        // A link an App issued (EXT-11) stays tied to that App: switch, runtime and
        // revocation by instance apply to the family like to the App's code sessions.
        let mut claims = FamilyClaims::account(AuthMethod::ExclusiveInvite, UserType::Limited);
        let mut absolute_exp = None;
        let source = match &invite.issuer {
            InviteIssuer::App { app_instance_id } => {
                let instance = app_instance_id.parse::<AppInstanceId>().map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "invite {} app instance: {error}",
                        invite.invite_id
                    ))
                })?;
                if target != AuthTarget::app(instance.clone()) {
                    return Ok(ExclusiveInviteLoginResult::Denied { denial: AccessDenial::new(DenyReason::EntryUnavailable).with_detail("target_mismatch") });
                }
                let Some(InviteResource::GroupSession {group_did,session_id,..}) = &invite.resource else {
                    return Ok(ExclusiveInviteLoginResult::Denied {denial: AccessDenial::new(DenyReason::ResourceGrantMissing)});
                };
                claims = FamilyClaims::restricted(AuthMethod::ExclusiveInvite,app_login_scopes());
                claims.support_ticket = Some(SupportTicket{ group_did:group_did.clone(), session_id:session_id.clone() });
                absolute_exp = Some(invite.credential.expires_at);
                if let Err(denial) = self.state.zone.app_login_available(&instance).await? {
                    info!(
                        "exclusive invite {} of app {} refused: {:?}",
                        invite.invite_id, app_instance_id, denial.detail
                    );
                    return Ok(ExclusiveInviteLoginResult::Denied { denial });
                }
                SessionSource::AppLogin {
                    app_instance_id: app_instance_id.clone(),
                    invite_id: invite.invite_id.clone(),
                    version: invite.credential.version,
                }
            }
            InviteIssuer::User { .. } => SessionSource::ExclusiveInvite {
                invite_id: invite.invite_id.clone(),
                version: invite.credential.version,
            },
        };

        let session = SessionSubject {
            subject: account.user_id.clone(),
            principal_kind: SessionPrincipalKind::User,
            target,
            session_id: rand::thread_rng().gen(),
            claims,
        };
        let token_pair = self.issue_family(session, Some(source), absolute_exp).await?;
        info!(
            "exclusive invite {} v{} signed in {}",
            invite.invite_id, invite.credential.version, account.user_id
        );
        Ok(ExclusiveInviteLoginResult::Issued {
            user_id: account.user_id.clone(),
            token_pair,
        })
    }

    /// EXT-09 / D-7: an App page presents the one-time code its backend got from Control
    /// Panel. Same decision table as an exclusive invite, then: the record must have been
    /// issued by an App, `target` must be that App instance, and the owner's App login
    /// switch must be on. The code is consumed by its first exchange.
    async fn handle_login_by_app_access_token(
        &self,
        caller_token: Option<&str>,
        request: AppAccessTokenLoginRequest,
    ) -> Result<AppAccessTokenLoginResult> {
        const METHOD: &str = "login_by_app_access_token";
        self.gc().await;
        authorize_control_panel_caller(caller_token, METHOD).await?;
        if request.nonce.trim().is_empty() || request.nonce.len() > 128 {
            return Err(RPCErrors::ParseRequestError(format!(
                "{METHOD} needs a nonce of at most 128 characters"
            )));
        }
        let denied = |denial: AccessDenial| Ok(AppAccessTokenLoginResult::Denied { denial });
        let Some((invite_id, secret)) =
            split_app_login_code(&request.code).filter(|(id, _)| valid_record_id(id))
        else {
            return denied(InviteLoginRefusal::Revoked.denial());
        };
        let now = buckyos_get_unix_timestamp();
        if let Some(consumed) = self.state.app_login_codes.lookup(invite_id, now) {
            if constant_time_eq(consumed.nonce.as_bytes(), request.nonce.as_bytes()) {
                return Ok(AppAccessTokenLoginResult::Issued {
                    user_id: consumed.user_id,
                    token_pair: consumed.token_pair,
                });
            }
            return denied(
                AccessDenial::new(DenyReason::CredentialState).with_detail("nonce_mismatch"),
            );
        }
        let invite = self.state.zone.exclusive_invite(invite_id).await?;
        let account = match invite
            .as_ref()
            .filter(|invite| invite.state == InviteState::Active)
        {
            Some(invite) => self.state.zone.user_settings(&invite.user_id).await?,
            None => None,
        };
        let (invite, account) = match exclusive_invite_decision(
            invite.as_ref(),
            account.as_ref(),
            &invite_secret_digest(secret),
            InviteCredentialKind::Code,
            now,
        ) {
            Ok(granted) => granted,
            Err(denial) => {
                info!("app login code {} refused: {:?}", invite_id, denial.detail);
                return denied(denial);
            }
        };
        let InviteIssuer::App { app_instance_id } = &invite.issuer else {
            return denied(
                AccessDenial::new(DenyReason::EntryUnavailable).with_detail("target_mismatch"),
            );
        };
        let instance = app_instance_id.parse::<AppInstanceId>().map_err(|error| {
            RPCErrors::ReasonError(format!("invite {} app instance: {error}", invite.invite_id))
        })?;
        if request.target != AuthTarget::app(instance.clone()) {
            return denied(
                AccessDenial::new(DenyReason::EntryUnavailable).with_detail("target_mismatch"),
            );
        }
        if let Err(denial) = self.state.zone.app_login_available(&instance).await? {
            info!("app login for {} refused: {:?}", app_instance_id, denial.detail);
            return denied(denial);
        }
        let session = SessionSubject {
            subject: account.user_id.clone(),
            principal_kind: SessionPrincipalKind::User,
            target: request.target,
            session_id: rand::thread_rng().gen(),
            claims: FamilyClaims::restricted(AuthMethod::AppAccessToken, app_login_scopes()),
        };
        let token_pair = self
            .issue_family(
                session,
                Some(SessionSource::AppLogin {
                    app_instance_id: app_instance_id.clone(),
                    invite_id: invite.invite_id.clone(),
                    version: invite.credential.version,
                }),
                None,
            )
            .await?;
        self.state.app_login_codes.record(
            invite_id,
            ConsumedAppLoginCode {
                nonce: request.nonce,
                user_id: account.user_id.clone(),
                token_pair: token_pair.clone(),
                at: now,
            },
        );
        info!(
            "app {} signed in {} through code {}",
            app_instance_id, account.user_id, invite.invite_id
        );
        Ok(AppAccessTokenLoginResult::Issued {
            user_id: account.user_id.clone(),
            token_pair,
        })
    }

    async fn handle_revoke_families(
        &self,
        caller_token: Option<&str>,
        request: RevokeFamiliesRequest,
    ) -> Result<RevokeFamiliesResult> {
        const METHOD: &str = "revoke_families";
        self.gc().await;
        authorize_control_panel_caller(caller_token, METHOD).await?;
        require_field(METHOD, "subject", &request.subject)?;
        let keep = match request.except_session_token.as_deref() {
            Some(token) => Some(session_family_key(token).await?),
            None => None,
        };
        let matching = request.clone();
        let revoked = self
            .families()
            .revoke_matching(&request.subject, keep.as_deref(), move |family| {
                revoke_request_matches(&matching, family)
            })
            .await?;
        info!(
            "revoked {} session families of {} (auth_method {:?}, invite {:?})",
            revoked, request.subject, request.auth_method, request.source_invite_id
        );
        Ok(RevokeFamiliesResult { revoked })
    }

    async fn handle_issue_federation_code(
        &self,
        caller_token: Option<&str>,
        request: IssueFederationCodeRequest,
    ) -> Result<IssueFederationCodeResult> {
        const METHOD: &str = "issue_federation_code";
        authorize_control_panel_caller(caller_token, METHOD).await?;
        for (name, value) in [
            ("user_id", &request.user_id),
            ("redirect_uri", &request.redirect_uri),
            ("nonce", &request.nonce),
            ("code_challenge", &request.code_challenge),
        ] {
            require_field(METHOD, name, value)?;
        }
        let did = parse_did_field(METHOD, "did", &request.did)?;
        parse_did_field(METHOD, "client_zone", &request.client_zone)?;

        let user_settings = self
            .state
            .zone
            .user_settings(&request.user_id)
            .await?
            .filter(user_is_active)
            .ok_or_else(account_state_denied)?;
        if !user_settings.user_type.can_federate_out() {
            return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed).into_rpc_error());
        }
        let doc = self
            .state
            .zone
            .user_doc(&request.user_id)
            .await?
            .ok_or_else(account_state_denied)?;
        if doc.did != did {
            return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed)
                .with_detail("did_mismatch")
                .into_rpc_error());
        }
        if doc.default_zone.as_ref() != Some(&self.state.zone.zone_did().await?) {
            return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed)
                .with_detail("not_canonical_zone")
                .into_rpc_error());
        }

        let now = buckyos_get_unix_timestamp();
        let code = self.state.federation_codes.issue(
            FederationCode {
                did: request.did,
                client_zone: request.client_zone.clone(),
                redirect_uri: request.redirect_uri,
                nonce: request.nonce,
                code_challenge: request.code_challenge,
                profile: request.profile,
                issued_at: now,
            },
            now,
        );
        info!(
            "issued federation code for {} to {}",
            request.user_id, request.client_zone
        );
        Ok(IssueFederationCodeResult {
            code,
            expires_in: FEDERATION_CODE_TTL_SECONDS,
        })
    }

    async fn handle_exchange_federation_code(
        &self,
        request: ExchangeFederationCodeRequest,
    ) -> Result<ExchangeFederationCodeResult> {
        let result = self
            .state
            .federation_codes
            .exchange(&request, buckyos_get_unix_timestamp());
        if result == ExchangeFederationCodeResult::InvalidCode {
            info!(
                "federation code exchange refused for {}",
                request.client_zone
            );
        }
        Ok(result)
    }

    async fn handle_login_by_oauth_account(
        &self,
        caller: Option<&str>,
        request: OAuthAccountLogin,
    ) -> Result<TokenPair> {
        authorize_control_panel_caller(caller, "login_by_oauth_account").await?;
        let settings = self.state.zone.sso_settings().await?;
        if !settings
            .oauth_sources
            .iter()
            .any(|s| s.enabled && s.id == request.source_id && s.issuer == request.issuer)
            || self
                .state
                .zone
                .oauth_binding(&request.issuer, &request.sub)
                .await?
                .as_deref()
                != Some(&request.user_id)
        {
            return Err(RPCErrors::NoPermission(
                "OAuth account binding unavailable".into(),
            ));
        }
        let account = self
            .state
            .zone
            .user_settings(&request.user_id)
            .await?
            .filter(|s| s.is_active() && s.user_type.can_federate_out())
            .ok_or_else(|| RPCErrors::NoPermission("OAuth account unavailable".into()))?;
        reject_root_user_settings(&account)?;
        let mut claims = FamilyClaims::account(AuthMethod::OAuth, account.user_type);
        claims.oauth_source_id = Some(request.source_id);
        let session = SessionSubject {
            subject: account.user_id,
            principal_kind: SessionPrincipalKind::User,
            target: AuthTarget::system(
                CONTROL_PANEL_SERVICE_UNIQUE_ID
                    .parse()
                    .map_err(|_| RPCErrors::ReasonError("invalid control-panel target".into()))?,
            ),
            session_id: rand::thread_rng().gen(),
            claims,
        };
        self.issue_family(session, None, None).await
    }

    async fn handle_login_by_remote_verify_hub(
        &self,
        caller_token: Option<&str>,
        request: LoginByRemoteVerifyHubRequest,
    ) -> Result<LoginByRemoteVerifyHubResult> {
        const METHOD: &str = "login_by_remote_verify_hub";
        self.gc().await;
        authorize_control_panel_caller(caller_token, METHOD).await?;
        let target = require_control_panel_target(&request.target, METHOD)?;
        let did = parse_did_field(METHOD, "did", &request.did)?;
        let denied = |denial: AccessDenial| Ok(LoginByRemoteVerifyHubResult::Denied { denial });

        let sso_settings = self.state.zone.sso_settings().await?;
        if !sso_settings.did_login_enabled
            || external_source_for_did(&sso_settings, &did.to_string()).is_some()
        {
            return denied(AccessDenial::new(DenyReason::ZoneMethodDisabled));
        }
        let canonical_host = match tokio::time::timeout(
            FEDERATION_PEER_TIMEOUT,
            self.state.federation.canonical_host(&did),
        )
        .await
        .unwrap_or_else(|_| {
            Err(RPCErrors::ReasonError(
                "canonical zone resolution timed out".to_string(),
            ))
        }) {
            Ok(host) => host,
            Err(error) => {
                warn!(
                    "canonical zone of {} unavailable: {}",
                    did.to_string(),
                    error
                );
                return Ok(LoginByRemoteVerifyHubResult::CanonicalUnavailable);
            }
        };
        let zone_did = self.state.zone.zone_did().await?.to_string();
        let exchange = ExchangeFederationCodeRequest {
            code: request.code,
            code_verifier: request.code_verifier,
            client_zone: zone_did.clone(),
            redirect_uri: request.redirect_uri,
        };
        let assertion = match tokio::time::timeout(
            FEDERATION_PEER_TIMEOUT,
            self.state.federation.exchange(
                &canonical_host,
                sso_settings.dev_federation_http,
                exchange,
            ),
        )
        .await
        .unwrap_or_else(|_| {
            Err(RPCErrors::ReasonError(
                "federation code exchange timed out".to_string(),
            ))
        }) {
            Ok(ExchangeFederationCodeResult::Ok { assertion }) => assertion,
            Ok(ExchangeFederationCodeResult::InvalidCode) => {
                return denied(
                    AccessDenial::new(DenyReason::CredentialState).with_detail("invalid_code"),
                );
            }
            Err(error) => {
                warn!(
                    "federation code exchange with {} failed: {}",
                    canonical_host, error
                );
                return Ok(LoginByRemoteVerifyHubResult::CanonicalUnavailable);
            }
        };
        if DID::from_str(&assertion.did).ok().as_ref() != Some(&did)
            || assertion.client_zone != zone_did
            || assertion.nonce != request.nonce
            || assertion.purpose != FEDERATION_PURPOSE_LOGIN
        {
            warn!(
                "federation assertion from {} does not match the login of {}",
                canonical_host,
                did.to_string()
            );
            return denied(
                AccessDenial::new(DenyReason::CredentialState).with_detail("assertion_mismatch"),
            );
        }

        let account = match self.account_for_did(&did).await? {
            DidAccount::Active(user) => Some(user),
            DidAccount::Unknown => None,
            DidAccount::Inactive => return denied(AccessDenial::new(DenyReason::AccountState)),
        };
        if request.proof_only {
            return Ok(LoginByRemoteVerifyHubResult::Verified {
                did: did.to_string(),
                user_id: account.map(|user| user.user_id),
                profile: assertion.profile,
            });
        }
        let Some(user) = account else {
            if request.proof_if_unknown {
                return Ok(LoginByRemoteVerifyHubResult::Verified {
                    did: did.to_string(),
                    user_id: None,
                    profile: assertion.profile,
                });
            }
            return denied(
                AccessDenial::new(DenyReason::ResourceGrantMissing)
                    .with_detail("system_login_required"),
            );
        };
        let user_id = Some(user.user_id.clone());
        let session = SessionSubject {
            subject: user.user_id,
            principal_kind: SessionPrincipalKind::User,
            target,
            session_id: rand::thread_rng().gen(),
            claims: FamilyClaims::account(AuthMethod::DidFederation, user.user_type),
        };
        let absolute_exp = buckyos_get_unix_timestamp() + FEDERATION_SESSION_MAX_SECONDS;
        let token_pair = self
            .issue_family(
                session,
                Some(SessionSource::DidFederation {
                    canonical_host: canonical_host.clone(),
                }),
                Some(absolute_exp),
            )
            .await?;
        info!(
            "DID login of {} via {} as {}",
            did.to_string(),
            canonical_host,
            user_id.as_deref().unwrap_or("External")
        );
        Ok(LoginByRemoteVerifyHubResult::Issued {
            user_id,
            token_pair,
            profile: assertion.profile,
        })
    }

    async fn handle_issue_resource_share_session(
        &self,
        caller: Option<&str>,
        request: ResourceSessionRequest,
    ) -> Result<TokenPair> {
        authorize_control_panel_caller(caller, "issue_resource_share_session").await?;
        let deny = || AccessDenial::new(DenyReason::ResourceGrantMissing).into_rpc_error();
        let scopes = match &request.target {
            AuthTarget::App { .. } => vec![],
            AuthTarget::System { service_id } if service_id.as_str() == AIWORKSPACE_UNIQUE_ID => {
                vec![SessionScope::AiWorkspace]
            }
            AuthTarget::System { service_id } if service_id.as_str() == "msg-center" => {
                vec![SessionScope::MsgGroup]
            }
            _ => return Err(deny()),
        };
        if !self
            .state
            .zone
            .has_share_acceptance(&request.invite_id, &request.did, &request.target)
            .await?
        {
            return Err(deny());
        }
        let did = parse_did_field("issue_resource_share_session", "did", &request.did)?;
        let (subject, mut claims) = match self.account_for_did(&did).await? {
            DidAccount::Active(user) => (
                user.user_id,
                FamilyClaims::account(request.auth_method, user.user_type),
            ),
            DidAccount::Unknown => (
                request.did.clone(),
                FamilyClaims::external(request.auth_method),
            ),
            DidAccount::Inactive => return Err(account_state_denied()),
        };
        claims = claims.narrowed(&SessionCeiling::restricted(scopes));
        if request.auth_method == AuthMethod::OAuth {
            let enabled = self
                .state
                .zone
                .sso_settings()
                .await?
                .oauth_sources
                .iter()
                .any(|p| p.enabled && Some(&p.id) == request.oauth_source_id.as_ref());
            if !enabled {
                return Err(AccessDenial::new(DenyReason::ZoneMethodDisabled).into_rpc_error());
            }
        } else if request.oauth_source_id.is_some() {
            return Err(deny());
        }
        claims.resource_share = Some(request.invite_id.clone());
        claims.resource_share_did = Some(request.did.clone());
        claims.oauth_source_id = request.oauth_source_id;
        let now = buckyos_get_unix_timestamp();
        let mut expires = now + FEDERATION_SESSION_MAX_SECONDS;
        let mut parent_key = None;
        if let Some(token) = &request.parent_session {
            let parent = verify_delegation_source(token).await?.ok_or_else(deny)?;
            if parent.user_id != subject {
                return Err(deny());
            }
            let family = self
                .families()
                .get(&parent.session_key)
                .await?
                .ok_or_else(deny)?;
            match self.recheck_family(&family).await? {
                FamilyRecheck::Allowed(parent_claims) => {
                    claims = claims.narrowed(&parent_claims.ceiling())
                }
                FamilyRecheck::Ended(_) => return Err(deny()),
            }
            expires = expires.min(family.absolute_exp.unwrap_or(expires));
            parent_key = Some(family.key());
        } else if !matches!(
            request.auth_method,
            AuthMethod::DidFederation | AuthMethod::OAuth
        ) {
            return Err(deny());
        }
        let session = SessionSubject {
            subject,
            target: request.target,
            principal_kind: SessionPrincipalKind::User,
            session_id: rand::thread_rng().gen(),
            claims,
        };
        let stamp = fresh_stamp(now, Some(expires));
        let pair = sign_pair(&session, &stamp).await?;
        self.families()
            .insert(&FamilyRecord {
                session,
                stamp,
                source: Some(SessionSource::ResourceShare {
                    invite_id: request.invite_id,
                    did: request.did,
                }),
                absolute_exp: Some(expires),
                parent_key,
                created_at: now,
                previous: None,
            })
            .await?;
        Ok(pair)
    }

    /// A device of another Zone vouches for its user or Agent (跨Zone登录断言契约 §4): the
    /// assertion and its custody verify, the RTCP peer (if any) is of the same Zone, and the
    /// result is a family for the asserted target and scopes: an External one, or for an
    /// account target (`aicc`) the account of this Zone the DID is bound to.
    async fn handle_login_by_cross_zone_assertion(
        &self,
        request: CrossZoneLoginRequest,
    ) -> Result<TokenPair> {
        use CrossZoneLoginError::*;
        self.gc().await;
        let zone = self.state.zone.zone_did().await?;
        let hostname = self.state.zone.zone_hostname().await?;
        let now = buckyos_get_unix_timestamp();
        let settings = self.state.zone.sso_settings().await?;
        if name_lib::decode_jwt_claim_without_verify(&request.assertion).ok().and_then(|v|v.get("sub").and_then(Value::as_str).map(str::to_owned)).is_some_and(|sub|external_source_for_did(&settings,&sub).is_some()) {
            return Err(AssertionInvalid.into_rpc_error("external OAuth identity cannot federate"));
        }
        let resolver = self.state.custody.as_ref();
        let verified = match tokio::time::timeout(
            FEDERATION_PEER_TIMEOUT,
            verify_signed_assertion(resolver, &request.assertion, &zone, &hostname, now),
        )
        .await
        {
            Ok(Ok(verified)) => verified,
            Ok(Err(failure)) => {
                info!("cross-zone login refused: {}", failure.detail);
                return Err(failure.into_rpc_error());
            }
            Err(_) => return Err(ZoneUnavailable.into_rpc_error("resolution timed out")),
        };
        let (allowed, kind) = cross_zone_target_scopes(&verified.target)
            .zip(cross_zone_session_kind(&verified.target))
            .ok_or_else(|| TargetNotAllowed.into_rpc_error(verified.target.canonical_key()))?;
        if let Some(scope) = request.scopes.iter().find(|scope| !allowed.contains(scope)) {
            return Err(TargetNotAllowed.into_rpc_error(scope.as_str()));
        }
        let scopes = if request.scopes.is_empty() {
            allowed.to_vec()
        } else {
            request.scopes.clone()
        };
        if let Some(rtcp_device) = self.rtcp_device.as_deref() {
            self.check_rtcp_peer(rtcp_device, &verified).await?;
        }
        let requester = verified.requester.to_string();
        let replay_key = format!("assertion:{requester}:{requester}:{}", verified.jti);
        if is_used(&replay_key).await {
            return Err(AssertionInvalid.into_rpc_error("assertion already used"));
        }
        mark_used(&replay_key, verified.exp).await;

        let device = verified.device.to_string();
        let (subject, claims, source) = match kind {
            CrossZoneSessionKind::External => (
                requester.clone(),
                FamilyClaims::cross_zone(scopes, device.clone(), verified.app),
                None,
            ),
            CrossZoneSessionKind::Account => match self.account_for_did(&verified.requester).await? {
                DidAccount::Active(user) => (
                    user.user_id,
                    FamilyClaims::cross_zone_account(user.user_type, scopes, device.clone(), verified.app),
                    Some(SessionSource::CrossZone { did: requester.clone() }),
                ),
                DidAccount::Inactive => {
                    info!("cross-zone login of {requester} refused: its account is not active");
                    return Err(AccountState.into_rpc_error("the account bound to this DID is not active"));
                }
                DidAccount::Unknown => {
                    info!("cross-zone login of {requester} refused: no account is bound to it");
                    return Err(AccountNotBound.into_rpc_error("no account of this Zone is bound to this DID"));
                }
            },
        };
        let session = SessionSubject {
            subject: subject.clone(),
            principal_kind: SessionPrincipalKind::User,
            target: verified.target.clone(),
            session_id: rand::thread_rng().gen(),
            claims,
        };
        let token_pair = self
            .issue_family(session, source, Some(now + FEDERATION_SESSION_MAX_SECONDS))
            .await?;
        info!(
            "cross-zone login of {} by {} ({:?}) for {} as {}",
            requester,
            device,
            verified.custody,
            verified.target.canonical_key(),
            if subject == requester { "External" } else { subject.as_str() }
        );
        Ok(token_pair)
    }
}

impl VerifyHubServer {
    /// The tunnel peer must be of the Zone the assertion's device (else its principal) is in:
    /// an RTCP stream from one Zone cannot carry another Zone's login.
    async fn check_rtcp_peer(&self, rtcp_device: &str, verified: &VerifiedRequester) -> Result<()> {
        use CrossZoneLoginError::*;
        let resolver = self.state.custody.as_ref();
        let peer = DID::from_str(rtcp_device)
            .map_err(|_| RtcpIdentityMismatch.into_rpc_error("RTCP peer is not a DID"))?;
        if peer == verified.device {
            return Ok(());
        }
        let unavailable = |error: ResolveFailure| ZoneUnavailable.into_rpc_error(error);
        let expected = match &verified.device_zone {
            Some(zone) => Some(zone.clone()),
            None => canonical_zone_of(resolver, &verified.requester, None)
                .await
                .map_err(unavailable)?,
        };
        // A stream opened back over a tunnel this Zone dialed names its peer by the Zone DID it
        // was dialed as (the gateway verified that Zone's gateway key).
        if expected.as_ref().is_some_and(|zone| same_zone(&peer, zone)) {
            return Ok(());
        }
        let peer_zone = device_zone_of(resolver, &peer).await.map_err(unavailable)?;
        match (peer_zone, expected) {
            (Some(peer_zone), Some(expected)) if same_zone(&peer_zone, &expected) => Ok(()),
            _ => Err(RtcpIdentityMismatch.into_rpc_error(rtcp_device)),
        }
    }
}

#[async_trait]
impl HttpServer for VerifyHubServer {
    async fn serve_request(
        &self,
        req: http::Request<BoxBody<Bytes, ServerError>>,
        info: StreamInfo,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        if *req.method() == Method::POST {
            // Only the gateway writes this header, and only on RTCP-sourced streams.
            let rtcp_device = req
                .headers()
                .get(RTCP_DEVICE_HEADER)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let rpc_handler = VerifyHubRpcHandler::new(VerifyHubServer {
                rtcp_device,
                ..self.clone()
            });
            return serve_http_by_rpc_handler(req, info, &rpc_handler).await;
        }
        return Err(server_err!(
            ServerErrorCode::BadRequest,
            "Method not allowed"
        ));
    }

    fn id(&self) -> String {
        "verify-hub-server".to_string()
    }

    fn http_version(&self) -> Version {
        Version::HTTP_11
    }

    fn http3_port(&self) -> Option<u16> {
        None
    }
}

async fn load_service_config() -> Result<()> {
    info!("start load config from system config service.");
    let session_token = env::var("VERIFY_HUB_SESSION_TOKEN")
        .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;
    let device_rpc_token = RPCSessionToken::from_string(session_token.as_str())?;
    let device_id = device_rpc_token
        .sub
        .ok_or(RPCErrors::ReasonError("device id not found".to_string()))?;
    info!("This device_id:{}", device_id);

    let system_config_client = SystemConfigClient::new(None, Some(session_token.as_str()));

    //load verify-hub private key from system config service
    let private_key_str = system_config_client.get("security/verify-hub/key").await;
    if let Ok(private_key_str) = private_key_str {
        let private_key = private_key_str.value;
        let private_key = EncodingKey::from_ed_pem(private_key.as_bytes());
        if let Ok(private_key) = private_key {
            let mut verify_hub_private_key = VERIFY_HUB_PRIVATE_KEY.write().await;
            *verify_hub_private_key = private_key;
        } else {
            warn!("verify_hub private key format error!");
            return Err(RPCErrors::ReasonError(
                "verify_hub private key format error".to_string(),
            ));
        }
    } else {
        warn!("verify_hub private key cann't load from system config service!");
        return Err(RPCErrors::ReasonError(
            "verify_hub private key cann't load from system config service".to_string(),
        ));
    }
    info!("verify_hub private key loaded from system config service OK!");

    let control_panel_client = ControlPanelClient::new(system_config_client);
    let zone_config = control_panel_client.load_zone_config().await;
    if zone_config.is_err() {
        warn!(
            "zone config cann't load from system config service,use default zone config for test!"
        );
        return Err(RPCErrors::ReasonError(
            "zone config cann't load from system config service".to_string(),
        ));
    }
    let zone_config = zone_config.unwrap();
    if zone_config.verify_hub_info.is_none() {
        warn!("zone config verify_hub_info not found!");
        return Err(RPCErrors::ReasonError(
            "zone config verify_hub_info not found".to_string(),
        ));
    }
    let verify_hub_info = zone_config.verify_hub_info.as_ref().unwrap();
    let verify_hub_pub_key = DecodingKey::from_jwk(&verify_hub_info.public_key)
        .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;
    cache_trustkey(
        "verify-hub",
        verify_hub_pub_key,
        TrustedIssuerKind::VerifyHub,
    )
    .await;
    info!("verify_hub public key loaded from system config service OK!");
    let zone_document = zone_config
        .zone_document()
        .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;

    let device_info = control_panel_client
        .get_device_info(device_id.as_str())
        .await?;
    let new_service_config = VerifyServiceConfig {
        zone_document,
        device_id,
        node_did: device_info.id.clone(),
        start_time: buckyos_get_unix_timestamp(),
    };

    {
        let mut service_config = VERIFY_SERVICE_CONFIG.lock().await;
        if service_config.is_some() {
            return Ok(());
        }
        service_config.replace(new_service_config);
    }

    info!("verify_hub load_service_config success!");
    Ok(())
}

fn load_web3_bridge_config() -> HashMap<String, String> {
    let path = get_buckyos_system_etc_dir().join("machine.json");
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<BuckyOSMachineConfig>(&raw).ok())
        .unwrap_or_default()
        .web3_bridge
}

async fn service_main() -> i32 {
    init_logging("verify_hub", true);
    info!("Starting verify_hub service...");
    //init service config from system config service and env
    let mut service_config_loaded = true;
    if let Err(error) = load_service_config().await {
        service_config_loaded = false;
        error!("load service config failed:{}", error);
        if !cfg!(test) {
            return -1;
        }
        warn!("cfg(test) enabled: continue running with test defaults");
    }
    //load cache from service_cache@dfs:// and service_local_cache@fs://

    if service_config_loaded {
        start_service_instance_reporter();
    }

    if let Err(error) = name_client::init_name_lib(&load_web3_bridge_config()).await {
        warn!("name lib init failed, DID login cannot resolve canonical zones: {error}");
    }
    let families_path = get_buckyos_service_data_dir(VERIFY_HUB_SERVICE_NAME).join("sessions.db");
    let families = match FamilyStore::open(&families_path) {
        Ok(families) => families,
        Err(error) => {
            error!(
                "open session family store {} failed: {}",
                families_path.display(),
                error
            );
            return -1;
        }
    };

    let server = VerifyHubServer::new(
        families,
        Arc::new(SystemConfigDirectory),
        Arc::new(NameFederationPeer),
    );
    info!(
        "verify_hub service initialized, running on port {}",
        VERIFY_HUB_SERVICE_MAIN_PORT
    );
    let runner = Runner::new(VERIFY_HUB_SERVICE_MAIN_PORT);
    let _ = runner.add_http_server("/kapi/verify-hub".to_string(), Arc::new(server));
    let _ = runner.run().await;
    0
}

#[tokio::main]
async fn main() {
    service_main().await;
}

#[cfg(test)]
mod test;
