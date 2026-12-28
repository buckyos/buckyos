use system_config::{kv_provider, sled_provider};
mod foreign_profile;
mod install_info;
mod klog_provider;
mod zone_did_resolver;

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use jsonwebtoken::{Algorithm, DecodingKey};
use log::*;

use async_trait::async_trait;
use lazy_static::lazy_static;
use serde_json::Value;
use tokio::sync::{Mutex, RwLock};
use tokio::time::{sleep, Duration};

use ::kRPC::*;
use buckyos_api::{
    build_current_rbac_config, token_is_external, token_session_ceiling, user_did_from_doc_value,
    validate_verify_hub_token_claims, AccessDenial, DenyReason, SessionScope, SystemServiceId,
    TokenPrincipalKind, TokenUse, ZoneConfig, BUCKYOS_DEV_CONFIG_KEY, RBAC_POLICY_KEY,
    SYSTEM_CONFIG_BOOTSTRAP_AUDIENCE, VERIFY_HUB_TOKEN_ISSUER,
};
use buckyos_http_server::*;
use buckyos_http_server::{
    serve_http_by_rpc_handler_with_limit, server_err, HttpServer, ServerError, ServerErrorCode,
    ServerResult, StreamInfo, DEFAULT_MAX_RPC_BODY_SIZE,
};
use buckyos_kit::*;
use bytes::Bytes;
use http::{Method, Version};
use http_body_util::combinators::BoxBody;
use klog_provider::KLogStore;
use kv_provider::KVStoreProvider;
use name_lib::*;
use rbac::*;
use sled_provider::SledStore;

use crate::zone_did_resolver::ZoneDidResolver;

const SYS_CONFIG_URI_PERFIX: &str = "obj://config/";
const NODE_DAEMON_SERVICE_ID: &str = "node-daemon";
const SYSTEM_CONFIG_SERVICE_NAME: &str = "system-config";

// A brand-new zone needs the boot scheduler to populate System Config before
// Verify Hub can start. The mode closes permanently when bootstrap explicitly
// refreshes trust keys or the first valid Verify Hub session arrives.
static BOOTSTRAP_CONFIG_MODE: AtomicBool = AtomicBool::new(false);

type TrustKeys = HashMap<String, DecodingKey>;

static SECURITY_RELOAD_PENDING: RwLock<Option<TrustReload>> = RwLock::const_new(None);

// Set once a reload has seen both boot/config and the RBAC policy in the store.
static SECURITY_CONFIG_LOADED: AtomicBool = AtomicBool::new(false);

lazy_static! {
    static ref TRUST_KEYS: Mutex<TrustKeys> = Mutex::new(TrustKeys::new());
    pub(crate) static ref SYS_STORE: Arc<Mutex<dyn KVStoreProvider>> = create_sys_store();
}

const INTERNAL_META_PREFIX: &str = "__meta/";
const RESOLVER_CACHE_KEY_PREFIX: &str = "resolver/cache/";

// resolver/cache/* 是 zone 解析控制面（zone_did_resolver 消费的 override 登记，
// 见 zone_did_resolver.rs 文件头）。写权限由 RBAC allow-list 承担（kernel/system
// 角色与 root/su_admin），这里补需求要求的审计日志；强负状态（revoked/tombstoned/
// missing）会屏蔽该名字的后续解析，用 warn 级别突出。
fn value_carries_strong_negative_status(value: &str) -> bool {
    serde_json::from_str::<Value>(value)
        .ok()
        .and_then(|v| {
            v.get("document_status")
                .and_then(|s| s.as_str())
                .map(|s| matches!(s, "revoked" | "tombstoned" | "missing"))
        })
        .unwrap_or(false)
}

fn audit_resolver_cache_write(
    op: &str,
    real_key_path: &str,
    value: Option<&str>,
    userid: &str,
    appid: &str,
) {
    if !real_key_path.starts_with(RESOLVER_CACHE_KEY_PREFIX) {
        return;
    }
    if value
        .map(value_carries_strong_negative_status)
        .unwrap_or(false)
    {
        warn!(
            "AUDIT resolver-cache {} (strong negative document_status): key={} userid={} appid={}",
            op, real_key_path, userid, appid
        );
    } else {
        info!(
            "AUDIT resolver-cache {}: key={} userid={} appid={}",
            op, real_key_path, userid, appid
        );
    }
}

fn strip_config_key_prefix(key_path: &str) -> &str {
    buckyos_api::config_key_from_url(key_path)
}

// Optional. Selects the system_config storage backend.
// Supported values: "sled" (default) or "klog".
const ENV_SYSTEM_CONFIG_STORE: &str = "BUCKYOS_SYSTEM_CONFIG_STORE";

// Optional. Overrides the service listen port for isolated DV/test processes.
// Default: 3200.
const ENV_SYSTEM_CONFIG_PORT: &str = "BUCKYOS_SYSTEM_CONFIG_PORT";
const DEFAULT_SYSTEM_CONFIG_SERVICE_MAIN_PORT: u16 = 3200;

// Optional. One-shot bootstrap helper for the first klog backend rollout.
// When true, system_config copies existing local sled data into klog only if
// klog has no visible system_config keys yet.
const ENV_KLOG_BOOTSTRAP_FROM_SLED: &str = "BUCKYOS_SYSTEM_CONFIG_KLOG_BOOTSTRAP_FROM_SLED";

const SYSTEM_CONFIG_BOOTSTRAP_PREFIXES: &[&str] = &[
    "boot/",
    "devices/",
    "users/",
    "services/",
    "system/",
    "nodes/",
];

const SECURITY_RELOAD_FAST_RETRY_ATTEMPTS: u64 = 30;
const SECURITY_RELOAD_FAST_RETRY_SECS: u64 = 2;
const SECURITY_RELOAD_SLOW_RETRY_SECS: u64 = 10;

fn normalize_system_config_store_kind(raw: Option<String>) -> String {
    raw.unwrap_or_else(|| "sled".to_string())
        .trim()
        .to_ascii_lowercase()
}

fn system_config_store_kind() -> String {
    normalize_system_config_store_kind(std::env::var(ENV_SYSTEM_CONFIG_STORE).ok())
}

fn system_config_uses_klog() -> bool {
    system_config_store_kind() == "klog"
}

fn resolve_system_config_port(raw: Option<String>) -> u16 {
    let Some(raw) = raw else {
        return DEFAULT_SYSTEM_CONFIG_SERVICE_MAIN_PORT;
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return DEFAULT_SYSTEM_CONFIG_SERVICE_MAIN_PORT;
    }

    raw.parse::<u16>()
        .unwrap_or(DEFAULT_SYSTEM_CONFIG_SERVICE_MAIN_PORT)
}

fn selected_system_config_port() -> u16 {
    let raw = std::env::var(ENV_SYSTEM_CONFIG_PORT).ok();
    let port = resolve_system_config_port(raw.clone());
    if raw
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .is_some_and(|v| v.parse::<u16>().is_err())
    {
        warn!(
            "invalid {}, fallback to default port {}",
            ENV_SYSTEM_CONFIG_PORT, DEFAULT_SYSTEM_CONFIG_SERVICE_MAIN_PORT
        );
    }
    port
}

fn env_flag_enabled_value(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn env_flag_enabled(key: &str) -> bool {
    std::env::var(key)
        .ok()
        .map(|value| env_flag_enabled_value(&value))
        .unwrap_or(false)
}

fn security_reload_retry_delay_secs(attempt: u64) -> u64 {
    if attempt <= SECURITY_RELOAD_FAST_RETRY_ATTEMPTS {
        SECURITY_RELOAD_FAST_RETRY_SECS
    } else {
        SECURITY_RELOAD_SLOW_RETRY_SECS
    }
}

fn create_sys_store() -> Arc<Mutex<dyn KVStoreProvider>> {
    if system_config_uses_klog() {
        info!("system_config store provider: klog");
        return Arc::new(Mutex::new(KLogStore::new_from_env()));
    }

    info!("system_config store provider: sled");
    Arc::new(Mutex::new(SledStore::new().unwrap()))
}

// First-rollout helper: copy local sled state only when klog is still empty.
async fn bootstrap_klog_from_sled_if_enabled() -> std::result::Result<(), String> {
    if !system_config_uses_klog() || !env_flag_enabled(ENV_KLOG_BOOTSTRAP_FROM_SLED) {
        return Ok(());
    }

    info!(
        "system_config klog bootstrap requested by {}",
        ENV_KLOG_BOOTSTRAP_FROM_SLED
    );
    let source = SledStore::new().map_err(|err| format!("open sled store failed: {}", err))?;
    let target = KLogStore::new_from_env();

    for prefix in SYSTEM_CONFIG_BOOTSTRAP_PREFIXES {
        let existing = target
            .list_keys(prefix)
            .await
            .map_err(|err| format!("query klog prefix {} failed: {}", prefix, err))?;
        if !existing.is_empty() {
            info!(
                "system_config klog bootstrap skipped: prefix {} already has {} keys",
                prefix,
                existing.len()
            );
            return Ok(());
        }
    }

    let mut entries = BTreeMap::new();
    for prefix in SYSTEM_CONFIG_BOOTSTRAP_PREFIXES {
        let prefix_entries = source
            .list_data(prefix)
            .await
            .map_err(|err| format!("read sled prefix {} failed: {}", prefix, err))?;
        entries.extend(prefix_entries);
    }

    if entries.is_empty() {
        warn!("system_config klog bootstrap found no sled data to copy");
        return Ok(());
    }

    let copied = entries.len();
    let tx_actions = entries
        .into_iter()
        .map(|(key, value)| (key, KVAction::Create(value)))
        .collect();
    target
        .exec_tx(tx_actions, None)
        .await
        .map_err(|err| format!("write klog bootstrap transaction failed: {}", err))?;

    info!(
        "system_config klog bootstrap copied {} keys atomically",
        copied
    );
    Ok(())
}

fn is_internal_meta_key(key_path: &str) -> bool {
    strip_config_key_prefix(key_path).starts_with(INTERNAL_META_PREFIX)
}

fn get_full_res_path(key_path: &str) -> Result<(String, String)> {
    let key = strip_config_key_prefix(key_path);
    let normalized_path = normalize_path(key);

    return Ok((
        format!("{}{}", SYS_CONFIG_URI_PERFIX, normalized_path),
        normalized_path,
    ));
}

fn get_sudo_mode(session_token: &RPCSessionToken, userid: &str) -> Option<SudoMode> {
    if session_token.sudo {
        Some(SudoMode::Sudo(RPCSessionToken::get_default_sudo_userid(
            userid,
        )))
    } else {
        None
    }
}

fn require_session_identity(session_token: &RPCSessionToken) -> Result<(&str, String)> {
    let userid = session_token
        .sub
        .as_deref()
        .filter(|userid| !userid.trim().is_empty())
        .ok_or_else(|| RPCErrors::ParseRequestError("Missing userid".to_string()))?;
    match validate_verify_hub_token_claims(session_token, TokenUse::Session) {
        Ok(claims) => Ok((userid, claims.target.authorization_key())),
        Err(session_error) => {
            let device_name = current_bootstrap_device()?.name;
            validate_system_config_bootstrap_assertion(session_token, device_name.as_str())
                .map_err(|_| session_error)?;
            let service_id =
                SystemServiceId::parse(session_token.appid.as_deref().unwrap_or_default())
                    .map_err(RPCErrors::InvalidToken)?;
            Ok((userid, format!("system:{service_id}")))
        }
    }
}

fn current_bootstrap_device() -> Result<DeviceDocument> {
    let raw = std::env::var("BUCKYOS_THIS_DEVICE").map_err(|_| {
        RPCErrors::InvalidToken("system config bootstrap device is unavailable".to_string())
    })?;
    let device: DeviceDocument = serde_json::from_str(raw.as_str()).map_err(|error| {
        RPCErrors::InvalidToken(format!(
            "invalid system config bootstrap device document: {error}"
        ))
    })?;
    Ok(device)
}

fn validate_system_config_bootstrap_assertion(
    token: &RPCSessionToken,
    expected_device_name: &str,
) -> Result<()> {
    let service_id_is_valid = token
        .appid
        .as_deref()
        .is_some_and(|appid| SystemServiceId::parse(appid).is_ok());
    let valid = token.iss.as_deref() == Some(expected_device_name)
        && token
            .sub
            .as_deref()
            .is_some_and(|subject| subject == "kernel" || subject == expected_device_name)
        && service_id_is_valid
        && token.aud.as_deref() == Some(SYSTEM_CONFIG_BOOTSTRAP_AUDIENCE)
        && token.exp.is_some()
        && token
            .jti
            .as_deref()
            .is_some_and(|jti| !jti.trim().is_empty())
        && !token.sudo
        && token.extra.is_empty();
    if !valid {
        return Err(RPCErrors::InvalidToken(
            "invalid system config bootstrap assertion".to_string(),
        ));
    }
    Ok(())
}

fn request_key(params: &Value) -> Option<&str> {
    params.get("key").and_then(Value::as_str)
}

fn request_writes_key(method: &str, params: &Value, matches: impl Fn(&str) -> bool) -> bool {
    match method {
        "sys_config_create"
        | "sys_config_set"
        | "sys_config_set_by_json_path"
        | "sys_config_delete"
        | "sys_config_append" => request_key(params).is_some_and(matches),
        "sys_config_exec_tx" => params
            .get("actions")
            .and_then(Value::as_object)
            .is_some_and(|actions| actions.keys().any(|key| matches(key))),
        _ => false,
    }
}

fn require_sudo_for_protected_write(
    method: &str,
    params: &Value,
    token: &RPCSessionToken,
) -> Result<()> {
    if !token.sudo
        && request_writes_key(method, params, |key| {
            strip_config_key_prefix(key) == BUCKYOS_DEV_CONFIG_KEY
        })
    {
        return Err(RPCErrors::NoPermission(
            "sudo permission is required to write system/buckyos_dev_config".to_string(),
        ));
    }
    Ok(())
}

/// Restricted sessions (contract §3.3) reach only the `account_self` keys: their own
/// settings and profile to read, their own profile to write; RBAC still applies.
/// External sessions have no account here and reach nothing.
fn authorize_restricted_session(
    method: &str,
    params: &Value,
    token: &RPCSessionToken,
) -> Result<()> {
    let ceiling = token_session_ceiling(token)?;
    if !ceiling.restricted {
        return Ok(());
    }
    let denied = |reason| {
        AccessDenial::new(reason)
            .at(SYSTEM_CONFIG_SERVICE_NAME, method)
            .into_rpc_error()
    };
    let user_id = token.sub.as_deref().unwrap_or_default();
    if token_is_external(token) || user_id.is_empty() {
        return Err(denied(DenyReason::SessionKindNotAllowed));
    }
    let key = match request_key(params) {
        Some(key) => Some(get_full_res_path(key)?.1),
        None => None,
    };
    let own = |name: &str| key.as_deref() == Some(format!("users/{user_id}/{name}").as_str());
    let opened = match method {
        "sys_config_get" => own("settings") || own("profile"),
        "sys_config_set" | "sys_config_set_by_json_path" => own("profile"),
        _ => false,
    };
    if !opened {
        return Err(denied(DenyReason::SessionKindNotAllowed));
    }
    if !ceiling.allows(SessionScope::AccountSelf) {
        return Err(denied(DenyReason::SessionCeilingExceeded));
    }
    Ok(())
}

/// `users/<id>/profile` → `<id>`.
fn profile_owner(real_key_path: &str) -> Option<&str> {
    let user_id = real_key_path
        .strip_prefix("users/")?
        .strip_suffix("/profile")?;
    (!user_id.is_empty() && !user_id.contains('/')).then_some(user_id)
}

/// The value `action` leaves at a key now holding `current` (`None`: removed), computed
/// as the store does.
fn preview_kv_action(key: &str, current: Option<&str>, action: &KVAction) -> Result<Option<String>> {
    let existing = || current.ok_or_else(|| RPCErrors::KeyNotExist(key.to_string()));
    Ok(match action {
        KVAction::Create(value) | KVAction::Update(value) => Some(value.clone()),
        KVAction::Append(value) => Some(format!("{}{}", existing()?, value)),
        KVAction::SetByJsonPath(paths) => {
            let mut value: Value = serde_json::from_str(existing()?)
                .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
            for (path, sub_value) in paths.iter() {
                set_json_by_path(&mut value, path, sub_value.as_ref());
            }
            Some(value.to_string())
        }
        KVAction::Remove => None,
    })
}

/// The profile names `bound` in `did`, and has no `id` a reader could take for it.
fn profile_keeps_did(profile: &str, bound: &DID) -> bool {
    let Ok(Value::Object(profile)) = serde_json::from_str::<Value>(profile) else {
        return false;
    };
    !profile.contains_key("id")
        && profile
            .get("did")
            .and_then(Value::as_str)
            .and_then(|did| DID::from_str(did).ok())
            .as_ref()
            == Some(bound)
}

async fn user_is_privileged(store: &dyn KVStoreProvider, user_name: &str) -> Result<bool> {
    let user_settings = store
        .get(format!("users/{}/settings", user_name))
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    if let Some(user_settings) = user_settings.as_ref() {
        let user_settings_json: Value = serde_json::from_str(user_settings).map_err(|err| {
            RPCErrors::ReasonError(format!("parse user settings failed: {}", err))
        })?;
        if user_settings_json
            .get("type")
            .and_then(|value| value.as_str())
            .is_some_and(is_privileged_user_type)
        {
            return Ok(true);
        }
    }
    Ok(store
        .get("system/rbac/policy".to_string())
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?
        .is_some_and(|policy| user_has_privileged_role_in_policy(&policy, user_name)))
}

/// Identity managers (contract §3.5): kernel, system and frame services, devices, root and
/// admins. Only the node's own bootstrap assertion arrives without a verify-hub session.
async fn writer_manages_identities(
    store: &dyn KVStoreProvider,
    token: &RPCSessionToken,
    userid: &str,
) -> Result<bool> {
    let Ok(claims) = validate_verify_hub_token_claims(token, TokenUse::Session) else {
        return Ok(true);
    };
    match claims.principal_kind {
        TokenPrincipalKind::System | TokenPrincipalKind::Device => Ok(true),
        TokenPrincipalKind::App | TokenPrincipalKind::Agent => Ok(false),
        TokenPrincipalKind::User => {
            if token_session_ceiling(token)?.restricted {
                return Ok(false);
            }
            user_is_privileged(store, userid).await
        }
    }
}

async fn guard_config_write(
    store: &dyn KVStoreProvider,
    token: &RPCSessionToken,
    userid: &str,
    real_key_path: &str,
    action: &KVAction,
) -> Result<()> {
    if matches!(real_key_path, "boot/config" | RBAC_POLICY_KEY) {
        let current = match action {
            KVAction::Append(_) | KVAction::SetByJsonPath(_) => store
                .get(real_key_path.to_string())
                .await
                .map_err(|err| RPCErrors::ReasonError(err.to_string()))?,
            _ => None,
        };
        let next = preview_kv_action(real_key_path, current.as_deref(), action)?;
        if real_key_path == "boot/config" {
            let raw = next
                .ok_or_else(|| RPCErrors::ReasonError("cannot remove boot/config".to_string()))?;
            build_trust_keys(Some(&raw))?;
        } else if let Some(policy) = next {
            validate_policy_rules(&policy)?;
        }
        return Ok(());
    }
    guard_profile_write(store, token, userid, real_key_path, action).await
}

/// PRE-02: whoever does not manage identities must leave a profile carrying the DID that
/// `users/<id>/doc` binds, the only trusted account→DID binding, and cannot remove it.
async fn guard_profile_write(
    store: &dyn KVStoreProvider,
    token: &RPCSessionToken,
    userid: &str,
    real_key_path: &str,
    action: &KVAction,
) -> Result<()> {
    let Some(owner) = profile_owner(real_key_path) else {
        return Ok(());
    };
    if writer_manages_identities(store, token, userid).await? {
        return Ok(());
    }
    let current = store
        .get(real_key_path.to_string())
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    let Some(profile) = preview_kv_action(real_key_path, current.as_deref(), action)? else {
        return Err(RPCErrors::NoPermission(format!(
            "only an identity manager may remove {}",
            real_key_path
        )));
    };
    let doc_key = format!("users/{}/doc", owner);
    let bound = store
        .get(doc_key.clone())
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?
        .and_then(|doc| user_did_from_doc_value(&doc_key, &doc).ok())
        .ok_or_else(|| RPCErrors::NoPermission(format!("{} binds no DID", doc_key)))?;
    if !profile_keeps_did(&profile, &bound) {
        warn!(
            "profile write denied: userid={} key={} must keep did {}",
            userid,
            real_key_path,
            bound.to_string()
        );
        return Err(RPCErrors::NoPermission(format!(
            "{} must keep the DID of {}",
            real_key_path, doc_key
        )));
    }
    Ok(())
}

fn bootstrap_request_allowed_after_boot(
    method: &str,
    params: &Value,
    device_name: &str,
    service_id: &str,
) -> bool {
    let key = request_key(params).map(strip_config_key_prefix);
    let own_device_doc = format!("devices/{device_name}/doc");
    let own_device_info = format!("devices/{device_name}/info");
    match method {
        "sys_config_get" | "sys_config_list" => true,
        "sys_config_set" if service_id == NODE_DAEMON_SERVICE_ID => {
            key.is_some_and(|key| key == own_device_doc || key == own_device_info)
        }
        _ => false,
    }
}

fn bootstrap_request_allowed_during_boot(method: &str, service_id: &str) -> bool {
    service_id == NODE_DAEMON_SERVICE_ID
        && matches!(
            method,
            "sys_config_create"
                | "sys_config_get"
                | "sys_config_set"
                | "sys_config_set_by_json_path"
                | "sys_config_exec_tx"
                | "sys_config_delete"
                | "sys_config_append"
                | "sys_config_list"
                | "dump_configs_for_scheduler"
                | "sys_refresh_trust_keys"
        )
}

async fn authorize_bootstrap_request(
    method: &str,
    params: &Value,
    token: &RPCSessionToken,
) -> Result<()> {
    let device_name = current_bootstrap_device()?.name;
    validate_system_config_bootstrap_assertion(token, device_name.as_str())?;
    let service_id = token.appid.as_deref().unwrap_or_default();

    let allowed = (BOOTSTRAP_CONFIG_MODE.load(Ordering::Acquire)
        && bootstrap_request_allowed_during_boot(method, service_id))
        || bootstrap_request_allowed_after_boot(method, params, device_name.as_str(), service_id);
    if allowed {
        return Ok(());
    }

    Err(RPCErrors::NoPermission(
        "system config bootstrap assertion is not authorized for this request".to_string(),
    ))
}

async fn handle_get(params: Value, session_token: &RPCSessionToken) -> Result<Value> {
    let key = params.get("key");
    if key.is_none() {
        return Err(RPCErrors::ReasonError("Missing key".to_string()));
    }

    let key = key.unwrap();
    let key = key.as_str();
    if key.is_none() {
        return Err(RPCErrors::ReasonError("Missing key".to_string()));
    }
    let key = key.unwrap();

    if is_internal_meta_key(key) {
        return Err(RPCErrors::ReasonError(
            "internal metadata key is reserved".to_string(),
        ));
    }

    let (userid, appid) = require_session_identity(session_token)?;

    let (full_res_path, real_key_path) = get_full_res_path(key)?;
    // Reads are most of the traffic (tens a second): writes are logged at info, reads at debug.
    debug!(
        "GET: full_res_path:{},real_key_path:{:?},appid:{},userid:{}",
        full_res_path, real_key_path, appid, userid
    );
    let is_allowed = enforce(
        userid,
        appid.as_str(),
        full_res_path.as_str(),
        "read",
        get_sudo_mode(session_token, userid),
    )
    .await;
    if !is_allowed {
        warn!("No read permission");
        return Err(RPCErrors::NoPermission("No read permission".to_string()));
    };

    let store = SYS_STORE.lock().await;
    if real_key_path == buckyos_api::BUCKYOS_INFO_KEY {
        install_info::refresh(&get_buckyos_root_dir(), &*store)
            .await
            .map_err(RPCErrors::ReasonError)?;
    }
    let result = store
        .get_with_revision(real_key_path)
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    let Some((value, version)) = result else {
        return Ok(Value::Null);
    };
    Ok(serde_json::json!({
        "value": value,
        "version": version,
    }))
}

async fn handle_set(params: Value, session_token: &RPCSessionToken) -> Result<Value> {
    //check params
    let key = params.get("key");
    if key.is_none() {
        return Err(RPCErrors::ReasonError("Missing key".to_string()));
    }
    let key = key.unwrap();
    let key = key.as_str().unwrap();

    let new_value = params.get("value");
    if new_value.is_none() {
        return Err(RPCErrors::ReasonError("Missing value".to_string()));
    }
    let new_value = new_value.unwrap();
    let new_value = new_value.as_str().unwrap();
    if is_internal_meta_key(key) {
        return Err(RPCErrors::ReasonError(
            "internal metadata key is reserved".to_string(),
        ));
    }

    //check access control
    let (userid, appid) = require_session_identity(session_token)?;
    let (full_res_path, real_key_path) = get_full_res_path(key)?;
    if !enforce(
        userid,
        appid.as_str(),
        full_res_path.as_str(),
        "write",
        get_sudo_mode(session_token, userid),
    )
    .await
    {
        warn!(
            "set denied: appid={} userid={} key={}",
            appid, userid, full_res_path
        );
        return Err(RPCErrors::NoPermission(format!(
            "No write permission for key: {}",
            &real_key_path
        )));
    }

    //do business logic
    audit_resolver_cache_write(
        "set",
        real_key_path.as_str(),
        Some(new_value),
        userid,
        appid.as_str(),
    );
    let store = SYS_STORE.lock().await;
    guard_config_write(
        &*store,
        session_token,
        userid,
        &real_key_path,
        &KVAction::Update(new_value.to_string()),
    )
    .await?;
    info!("Set key:[{}], value_len={}", key, new_value.len());
    store
        .set(real_key_path, String::from(new_value))
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;

    return Ok(Value::Null);
}

async fn handle_create(params: Value, session_token: &RPCSessionToken) -> Result<Value> {
    //check params
    let key = params.get("key");
    if key.is_none() {
        return Err(RPCErrors::ReasonError("Missing key".to_string()));
    }
    let key = key.unwrap();
    let key = key.as_str().unwrap();

    let new_value = params.get("value");
    if new_value.is_none() {
        return Err(RPCErrors::ReasonError("Missing value".to_string()));
    }
    let new_value = new_value.unwrap();
    let new_value = new_value.as_str().unwrap();
    if is_internal_meta_key(key) {
        return Err(RPCErrors::ReasonError(
            "internal metadata key is reserved".to_string(),
        ));
    }

    //check access control
    let (userid, appid) = require_session_identity(session_token)?;
    let (full_res_path, real_key_path) = get_full_res_path(key)?;
    if !enforce(
        userid,
        appid.as_str(),
        full_res_path.as_str(),
        "write",
        get_sudo_mode(session_token, userid),
    )
    .await
    {
        warn!(
            "create denied: appid={} userid={} key={}",
            appid, userid, full_res_path
        );
        return Err(RPCErrors::NoPermission(format!(
            "No write permission for key: {}",
            &real_key_path
        )));
    }

    //do business logic
    audit_resolver_cache_write(
        "create",
        real_key_path.as_str(),
        Some(new_value),
        userid,
        appid.as_str(),
    );
    let store = SYS_STORE.lock().await;
    guard_config_write(
        &*store,
        session_token,
        userid,
        &real_key_path,
        &KVAction::Create(new_value.to_string()),
    )
    .await?;
    info!("Create key:[{}], value_len={}", key, new_value.len());
    store
        .create(&real_key_path, new_value)
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;

    return Ok(Value::Null);
}

async fn handle_delete(params: Value, session_token: &RPCSessionToken) -> Result<Value> {
    //check params
    let key = params.get("key");
    if key.is_none() {
        return Err(RPCErrors::ReasonError("Missing key".to_string()));
    }
    let key = key.unwrap();
    let key = key.as_str().unwrap();
    if is_internal_meta_key(key) {
        return Err(RPCErrors::ReasonError(
            "internal metadata key is reserved".to_string(),
        ));
    }

    //check access control
    let (userid, appid) = require_session_identity(session_token)?;
    let (full_res_path, real_key_path) = get_full_res_path(key)?;
    if !enforce(
        userid,
        appid.as_str(),
        full_res_path.as_str(),
        "write",
        get_sudo_mode(session_token, userid),
    )
    .await
    {
        warn!(
            "delete denied: appid={} userid={} key={}",
            appid, userid, full_res_path
        );
        return Err(RPCErrors::NoPermission(format!(
            "No write permission for key: {}",
            &real_key_path
        )));
    }

    //do business logic
    audit_resolver_cache_write(
        "delete",
        real_key_path.as_str(),
        None,
        userid,
        appid.as_str(),
    );
    let store = SYS_STORE.lock().await;
    guard_config_write(
        &*store,
        session_token,
        userid,
        &real_key_path,
        &KVAction::Remove,
    )
    .await?;
    info!("Delete key:[{}]", key);
    store
        .delete(&real_key_path)
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;

    return Ok(Value::Null);
}

async fn handle_append(params: Value, session_token: &RPCSessionToken) -> Result<Value> {
    let key = params.get("key");
    if key.is_none() {
        return Err(RPCErrors::ReasonError("Missing key".to_string()));
    }
    let key = key.unwrap();
    let key = key.as_str().unwrap();

    let append_value = params.get("append_value");
    if append_value.is_none() {
        return Err(RPCErrors::ReasonError("Missing append_value".to_string()));
    }
    let append_value = append_value.unwrap();
    let append_value = append_value.as_str().unwrap();
    if is_internal_meta_key(key) {
        return Err(RPCErrors::ReasonError(
            "internal metadata key is reserved".to_string(),
        ));
    }

    //check access control
    let (userid, appid) = require_session_identity(session_token)?;
    let (full_res_path, real_key_path) = get_full_res_path(key)?;
    if !enforce(
        userid,
        appid.as_str(),
        full_res_path.as_str(),
        "write",
        get_sudo_mode(session_token, userid),
    )
    .await
    {
        warn!(
            "append denied: appid={} userid={} key={}",
            appid, userid, full_res_path
        );
        return Err(RPCErrors::NoPermission(format!(
            "No write permission for key: {}",
            &real_key_path
        )));
    }

    //read and append
    audit_resolver_cache_write(
        "append",
        real_key_path.as_str(),
        Some(append_value),
        userid,
        appid.as_str(),
    );
    let store = SYS_STORE.lock().await;
    guard_config_write(
        &*store,
        session_token,
        userid,
        &real_key_path,
        &KVAction::Append(append_value.to_string()),
    )
    .await?;
    let result = store
        .get(real_key_path.clone())
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    if result.is_none() {
        warn!("key:[{}] not exist,cann't append", key);
        return Err(RPCErrors::KeyNotExist(key.to_string()));
    } else {
        let old_value = result.unwrap();
        let new_value = format!("{}{}", old_value, append_value);
        store
            .set(real_key_path, new_value)
            .await
            .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
        return Ok(Value::Null);
    }
}

async fn handle_set_by_json_path(params: Value, session_token: &RPCSessionToken) -> Result<Value> {
    //check params
    let key = params.get("key");
    if key.is_none() {
        return Err(RPCErrors::ReasonError("Missing key".to_string()));
    }
    let key = key.unwrap();
    let key = key.as_str().unwrap();

    let new_value = params.get("value");
    if new_value.is_none() {
        return Err(RPCErrors::ReasonError("Missing value".to_string()));
    }
    let new_value = new_value.unwrap();
    let new_value = new_value.as_str().unwrap();
    if is_internal_meta_key(key) {
        return Err(RPCErrors::ReasonError(
            "internal metadata key is reserved".to_string(),
        ));
    }
    let new_value: Value =
        serde_json::from_str(new_value).map_err(|err| RPCErrors::ReasonError(err.to_string()))?;

    let json_path = params.get("json_path");
    if json_path.is_none() {
        return Err(RPCErrors::ReasonError("Missing json_path".to_string()));
    }
    let json_path = json_path.unwrap();
    let json_path = json_path.as_str().unwrap();

    //check access control
    let (userid, appid) = require_session_identity(session_token)?;
    let (full_res_path, real_key_path) = get_full_res_path(key)?;
    if !enforce(
        userid,
        appid.as_str(),
        full_res_path.as_str(),
        "write",
        get_sudo_mode(session_token, userid),
    )
    .await
    {
        warn!(
            "set_by_json_path denied: appid={} userid={} key={}",
            appid, userid, full_res_path
        );
        return Err(RPCErrors::NoPermission(format!(
            "No write permission for key: {}",
            &real_key_path
        )));
    }

    //do business logic
    audit_resolver_cache_write(
        "set_by_json_path",
        real_key_path.as_str(),
        None,
        userid,
        appid.as_str(),
    );
    let store = SYS_STORE.lock().await;
    guard_config_write(
        &*store,
        session_token,
        userid,
        &real_key_path,
        &KVAction::SetByJsonPath(HashMap::from([(
            json_path.to_string(),
            Some(new_value.clone()),
        )])),
    )
    .await?;
    store
        .set_by_path(real_key_path, String::from(json_path), &new_value)
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    Ok(Value::Null)
}

fn should_reload_security_state(full_res_path: &str) -> bool {
    if let Some(key) = full_res_path.strip_prefix(SYS_CONFIG_URI_PERFIX) {
        return key == "boot/config" || key.starts_with("system/rbac/");
    }
    false
}

fn needs_security_reload_retry(uses_klog_store: bool, security_config_loaded: bool) -> bool {
    // klog is shared by every OOD: it can be unreachable while this process
    // starts, and boot/config with the RBAC policy can be committed by another
    // OOD later on. The sled store is local, so its startup load is final.
    uses_klog_store && !security_config_loaded
}

async fn retry_security_reload() {
    info!("start background security reload until klog serves boot/config and RBAC policy");
    let mut attempt = 0;
    loop {
        attempt += 1;
        sleep(Duration::from_secs(security_reload_retry_delay_secs(
            attempt,
        )))
        .await;

        // Same lock as a security write, so a reload never interleaves with one.
        let mut pending = SECURITY_RELOAD_PENDING.write().await;
        if !needs_security_reload_retry(true, SECURITY_CONFIG_LOADED.load(Ordering::Acquire)) {
            break;
        }
        match handle_refresh_trust_keys(TrustReload::Startup).await {
            Ok(()) => *pending = None,
            Err(err) if attempt == 1 || attempt % 10 == 0 => {
                warn!("background security reload failed, attempts={attempt}: {err}");
            }
            Err(_) => {}
        }
        if SECURITY_CONFIG_LOADED.load(Ordering::Acquire) {
            break;
        }
    }
    info!("background security reload finished after {attempt} attempts");
}

async fn handle_exec_tx(params: Value, session_token: &RPCSessionToken) -> Result<Value> {
    // Check params
    let actions = params.get("actions");
    if actions.is_none() {
        return Err(RPCErrors::ReasonError("Missing actions".to_string()));
    }
    let actions = actions.unwrap();
    if !actions.is_object() {
        return Err(RPCErrors::ReasonError(
            "Actions must be an object".to_string(),
        ));
    }

    // Check access control for all keys
    let (userid, appid) = require_session_identity(session_token)?;

    let mut tx_actions = HashMap::new();

    // Process each action into KVAction
    for (key, action) in actions.as_object().unwrap() {
        if is_internal_meta_key(key) {
            return Err(RPCErrors::ReasonError(format!(
                "internal metadata key is reserved: {}",
                key
            )));
        }
        let (full_res_path, real_key_path) = get_full_res_path(key)?;
        if !enforce(
            userid,
            appid.as_str(),
            full_res_path.as_str(),
            "write",
            get_sudo_mode(session_token, userid),
        )
        .await
        {
            warn!(
                "exec_tx denied: appid={} userid={} key={}",
                appid, userid, full_res_path
            );
            return Err(RPCErrors::NoPermission(format!(
                "No write permission for key: {}",
                &real_key_path
            )));
        }

        let action_type = action
            .get("action")
            .ok_or(RPCErrors::ReasonError(format!(
                "Missing action type for key: {}",
                &real_key_path
            )))?
            .as_str()
            .ok_or(RPCErrors::ReasonError(
                "Action type must be string".to_string(),
            ))?;

        let kv_action = match action_type {
            "create" => {
                let value = action
                    .get("value")
                    .ok_or(RPCErrors::ReasonError(
                        "Missing value for create".to_string(),
                    ))?
                    .as_str()
                    .ok_or(RPCErrors::ReasonError("Value must be string".to_string()))?;
                KVAction::Create(value.to_string())
            }
            "update" => {
                let value = action
                    .get("value")
                    .ok_or(RPCErrors::ReasonError(
                        "Missing value for update".to_string(),
                    ))?
                    .as_str()
                    .ok_or(RPCErrors::ReasonError("Value must be string".to_string()))?;
                KVAction::Update(value.to_string())
            }
            "append" => {
                let value = action
                    .get("value")
                    .ok_or(RPCErrors::ReasonError(
                        "Missing value for append".to_string(),
                    ))?
                    .as_str()
                    .ok_or(RPCErrors::ReasonError("Value must be string".to_string()))?;
                KVAction::Append(value.to_string())
            }
            "set_by_path" => {
                let all_set = action.get("all_set").ok_or(RPCErrors::ReasonError(
                    "Missing all_set for set_by_path".to_string(),
                ))?;
                //all_set is a json map
                let all_set: HashMap<String, Option<Value>> =
                    serde_json::from_value(all_set.clone())
                        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
                KVAction::SetByJsonPath(all_set)
            }
            "remove" => KVAction::Remove,
            _ => {
                return Err(RPCErrors::ReasonError(format!(
                    "Unknown action type: {}",
                    action_type
                )))
            }
        };
        audit_resolver_cache_write(
            action_type,
            real_key_path.as_str(),
            action.get("value").and_then(|v| v.as_str()),
            userid,
            appid.as_str(),
        );
        tx_actions.insert(real_key_path.clone(), kv_action);
    }
    let real_main_key = parse_tx_main_key(&params)?;

    let store = SYS_STORE.lock().await;
    for (key, action) in tx_actions.iter() {
        guard_config_write(&*store, session_token, userid, key, action).await?;
    }
    store
        .exec_tx(tx_actions, real_main_key)
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;

    Ok(Value::Null)
}

fn parse_tx_main_key(params: &Value) -> Result<Option<(String, u64)>> {
    let Some(main_key) = params.get("main_key") else {
        return Ok(None);
    };
    let main_key = main_key
        .as_object()
        .ok_or_else(|| RPCErrors::ParseRequestError("main_key must be an object".to_string()))?;
    let key = main_key
        .get("key")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| RPCErrors::ParseRequestError("main_key.key is required".to_string()))?;
    let revision = main_key
        .get("revision")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            RPCErrors::ParseRequestError("main_key.revision must be a u64".to_string())
        })?;
    let (_, real_key_path) = get_full_res_path(key)?;
    Ok(Some((real_key_path, revision)))
}

async fn handle_list(params: Value, session_token: &RPCSessionToken) -> Result<Value> {
    //check params
    let key = params.get("key");
    if key.is_none() {
        return Err(RPCErrors::ReasonError("Missing key".to_string()));
    }
    let key = key.unwrap();
    let key = key.as_str().unwrap();
    if is_internal_meta_key(key) {
        return Err(RPCErrors::ReasonError(
            "internal metadata key is reserved".to_string(),
        ));
    }

    //check access control
    let (userid, appid) = require_session_identity(session_token)?;
    let (full_res_path, real_key_path) = get_full_res_path(key)?;
    debug!(
        "LIST: full_res_path:{},userid:{},appid:{}",
        full_res_path, userid, appid
    );
    if !enforce(
        userid,
        appid.as_str(),
        full_res_path.as_str(),
        "read",
        get_sudo_mode(session_token, userid),
    )
    .await
    {
        return Err(RPCErrors::NoPermission("No read permission".to_string()));
    }

    //do business logic
    let store = SYS_STORE.lock().await;
    let result = store
        .list_direct_children(real_key_path)
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    Ok(Value::Array(
        result.iter().map(|v| Value::String(v.clone())).collect(),
    ))
}

fn validate_policy_rules(policy: &str) -> Result<()> {
    for (index, line) in policy.lines().enumerate() {
        let mut fields = line.split(',').map(str::trim);
        let valid = match fields.next() {
            Some("g") => fields.count() >= 2,
            Some("p") => fields.count() == 4,
            _ => true,
        };
        if !valid {
            return Err(RPCErrors::ReasonError(format!(
                "invalid RBAC rule at line {}",
                index + 1
            )));
        }
    }
    Ok(())
}

fn trust_key(source: &str, jwk: &jsonwebtoken::jwk::Jwk) -> Result<DecodingKey> {
    let bytes = jwk_to_ed25519_pk(jwk)
        .map_err(|err| RPCErrors::ReasonError(format!("invalid {source} public key: {err}")))?;
    Ok(DecodingKey::from_ed_der(&bytes))
}

fn boot_trust_keys(raw: &str) -> Result<TrustKeys> {
    let config: ZoneConfig = serde_json::from_str(raw).map_err(|err| {
        RPCErrors::ReasonError(format!(
            "Failed to parse zone config from boot/config: {err}"
        ))
    })?;
    let zone = config.zone_document().map_err(|err| {
        RPCErrors::ReasonError(format!(
            "Failed to parse zone document from boot/config: {err}"
        ))
    })?;
    let hub = config.verify_hub_info.ok_or_else(|| {
        RPCErrors::ReasonError("Missing verify_hub_info from zone_config".to_string())
    })?;
    let hub_key = trust_key(VERIFY_HUB_TOKEN_ISSUER, &hub.public_key)?;
    let mut keys = TrustKeys::from([(VERIFY_HUB_TOKEN_ISSUER.to_string(), hub_key)]);
    if zone.owner.is_valid() {
        let jwk = zone.get_default_key().ok_or_else(|| {
            RPCErrors::ReasonError("missing owner public key in boot/config".to_string())
        })?;
        let key = trust_key("owner", &jwk)?;
        keys.insert(zone.owner.to_string(), key.clone());
        keys.insert("root".to_string(), key.clone());
        keys.insert("$default".to_string(), key);
    }
    Ok(keys)
}

fn build_trust_keys(boot: Option<&str>) -> Result<TrustKeys> {
    let mut keys = boot.map(boot_trust_keys).transpose()?.unwrap_or_default();
    let device = current_bootstrap_device()?;
    let jwk = device
        .get_default_key()
        .ok_or_else(|| RPCErrors::ReasonError("missing local device public key".to_string()))?;
    let key = trust_key("local device", &jwk)?;
    if device.name == VERIFY_HUB_TOKEN_ISSUER || keys.contains_key(&device.name) {
        return Err(RPCErrors::ReasonError(
            "local device name conflicts with a trust key".to_string(),
        ));
    }
    keys.insert(device.name, key.clone());
    keys.insert(device.id.to_string(), key);
    Ok(keys)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrustReload {
    Startup,
    ConfigWrite,
    Explicit,
}

async fn handle_refresh_trust_keys(reason: TrustReload) -> Result<()> {
    let store = SYS_STORE.lock().await;
    let boot = store
        .get("boot/config".to_string())
        .await
        .map_err(|err| RPCErrors::ReasonError(format!("read boot/config: {err}")))?;
    let allow_unconfigured = match reason {
        TrustReload::Startup => true,
        TrustReload::ConfigWrite => BOOTSTRAP_CONFIG_MODE.load(Ordering::Acquire),
        TrustReload::Explicit => false,
    };
    if boot.is_none() && !allow_unconfigured {
        return Err(RPCErrors::KeyNotExist("boot/config".to_string()));
    }
    let keys = build_trust_keys(boot.as_deref())?;
    let policy = store
        .get(RBAC_POLICY_KEY.to_string())
        .await
        .map_err(|err| RPCErrors::ReasonError(format!("read system/rbac/policy: {err}")))?;
    if let Some(policy) = &policy {
        validate_policy_rules(policy)?;
    }
    let config = build_current_rbac_config(policy.as_deref());
    let changed = rbac::apply_enforcer_policy(&config.model, &config.policy)
        .await
        .map_err(|err| RPCErrors::ReasonError(format!("apply RBAC policy: {err}")))?;
    let count = keys.len();
    *TRUST_KEYS.lock().await = keys;
    match reason {
        TrustReload::Startup => BOOTSTRAP_CONFIG_MODE.store(boot.is_none(), Ordering::Release),
        TrustReload::Explicit => BOOTSTRAP_CONFIG_MODE.store(false, Ordering::Release),
        TrustReload::ConfigWrite => {}
    }
    SECURITY_CONFIG_LOADED.store(boot.is_some() && policy.is_some(), Ordering::Release);
    info!("published trust keys: count={count}, rbac_changed={changed}");
    Ok(())
}

async fn dump_configs_for_scheduler(
    _params: Value,
    session_token: &RPCSessionToken,
) -> Result<Value> {
    let (_userid, appid) = require_session_identity(session_token)?;
    if appid != "system:scheduler" && appid != "system:node-daemon" {
        return Err(RPCErrors::NoPermission("No permission".to_string()));
    }

    let store = SYS_STORE.lock().await;
    let mut config_map = HashMap::new();

    let boot_config = store
        .list_data("boot/")
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    config_map.extend(boot_config);
    let devices_config = store
        .list_data("devices/")
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    config_map.extend(devices_config);
    let users_config = store
        .list_data("users/")
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    config_map.extend(users_config);
    let services_config = store
        .list_data("services/")
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    config_map.extend(services_config);
    let system_config = store
        .list_data("system/")
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    config_map.extend(system_config);
    let node_config = store
        .list_data("nodes/")
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    config_map.extend(node_config);

    let config_map = serde_json::to_value(&config_map).unwrap();
    return Ok(config_map);
}

#[derive(Clone)]
struct SystemConfigServer {}

impl SystemConfigServer {
    fn new() -> Self {
        SystemConfigServer {}
    }

    async fn process_request(
        &self,
        method: String,
        param: Value,
        session_token: Option<String>,
    ) -> ::kRPC::Result<Value> {
        let writes_security = request_writes_key(&method, &param, |key| {
            get_full_res_path(key).is_ok_and(|(path, _)| should_reload_security_state(&path))
        });
        if !writes_security && method != "sys_refresh_trust_keys" {
            let pending = SECURITY_RELOAD_PENDING.read().await;
            if pending.is_none() {
                return self.dispatch(method, param, session_token).await;
            }
        }

        let mut pending = SECURITY_RELOAD_PENDING.write().await;
        if let Some(reason) = *pending {
            handle_refresh_trust_keys(reason).await?;
            *pending = None;
        }
        let result = self.dispatch(method, param, session_token).await?;
        if writes_security {
            *pending = Some(TrustReload::ConfigWrite);
            handle_refresh_trust_keys(TrustReload::ConfigWrite)
                .await
                .map_err(|err| {
                    error!("security config committed but reload failed: {err}");
                    RPCErrors::ReasonError(format!(
                        "security config committed but reload failed: {err}"
                    ))
                })?;
            *pending = None;
        }
        Ok(result)
    }

    async fn dispatch(
        &self,
        method: String,
        param: Value,
        session_token: Option<String>,
    ) -> ::kRPC::Result<Value> {
        if session_token.is_some() {
            let session_token = session_token.unwrap();
            let rpc_session_token = verify_trusted_jwt(session_token.as_str()).await?;
            if validate_verify_hub_token_claims(&rpc_session_token, TokenUse::Session).is_ok() {
                BOOTSTRAP_CONFIG_MODE.store(false, Ordering::Release);
                authorize_restricted_session(method.as_str(), &param, &rpc_session_token)?;
                require_sudo_for_protected_write(method.as_str(), &param, &rpc_session_token)?;
            } else {
                authorize_bootstrap_request(method.as_str(), &param, &rpc_session_token).await?;
            }
            debug!("ready to handle request : {}", method.as_str());
            match method.as_str() {
                "sys_config_create" => {
                    return handle_create(param, &rpc_session_token).await;
                }
                "sys_config_get" => {
                    return handle_get(param, &rpc_session_token).await;
                }
                "sys_config_set" => {
                    return handle_set(param, &rpc_session_token).await;
                }
                "sys_config_set_by_json_path" => {
                    return handle_set_by_json_path(param, &rpc_session_token).await;
                }
                "sys_config_exec_tx" => {
                    return handle_exec_tx(param, &rpc_session_token).await;
                }
                "sys_config_delete" => {
                    return handle_delete(param, &rpc_session_token).await;
                }
                "sys_config_append" => {
                    return handle_append(param, &rpc_session_token).await;
                }
                "sys_config_list" => {
                    return handle_list(param, &rpc_session_token).await;
                }
                "sys_config_resolve_oauth_did" => {
                    require_session_identity(&rpc_session_token)?;
                    let source_zone=param["source_zone"].as_str().ok_or_else(||RPCErrors::ParseRequestError("source_zone is required".into()))?;
                    let did=param["did"].as_str().ok_or_else(||RPCErrors::ParseRequestError("did is required".into()))?;
                    return (ZoneDidResolver {}).resolve_oauth_subject(source_zone,did).await.map_err(RPCErrors::ReasonError);
                }
                "dump_configs_for_scheduler" => {
                    return dump_configs_for_scheduler(param, &rpc_session_token).await;
                }
                "sys_refresh_trust_keys" => {
                    let _ = require_session_identity(&rpc_session_token)?;
                    handle_refresh_trust_keys(TrustReload::Explicit).await?;
                    return Ok(Value::Null);
                }
                // Add more methods here
                _ => Err(RPCErrors::UnknownMethod(String::from(method))),
            }
        } else {
            return Err(RPCErrors::NoPermission("No session token".to_string()));
        }
    }
}

#[async_trait]
impl RPCHandler for SystemConfigServer {
    async fn handle_rpc_call(
        &self,
        req: RPCRequest,
        _ip_from: IpAddr,
    ) -> std::result::Result<RPCResponse, RPCErrors> {
        let result = self
            .process_request(req.method, req.params, req.token)
            .await;

        match result {
            Ok(value) => Ok(RPCResponse::new(RPCResult::Success(value), req.seq)),
            // A detailed failure (a D-4 denial) keeps its code on the wire.
            Err(err @ RPCErrors::Detailed(_)) => Err(err),
            Err(err) => Ok(RPCResponse::new(
                RPCResult::Failed(err.to_string()),
                req.seq,
            )),
        }
    }
}

#[async_trait]
impl HttpServer for SystemConfigServer {
    async fn serve_request(
        &self,
        req: http::Request<BoxBody<Bytes, ServerError>>,
        info: StreamInfo,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        if *req.method() == Method::POST {
            let local = info
                .conn_src_addr
                .as_deref()
                .and_then(|addr| addr.parse::<SocketAddr>().ok())
                .is_some_and(|addr| addr.ip().is_loopback());
            let limit = if local {
                2 * DEFAULT_MAX_RPC_BODY_SIZE
            } else {
                DEFAULT_MAX_RPC_BODY_SIZE
            };
            return serve_http_by_rpc_handler_with_limit(req, info, self, limit).await;
        }
        return Err(server_err!(
            ServerErrorCode::BadRequest,
            "Method not allowed"
        ));
    }

    fn id(&self) -> String {
        "system-config-server".to_string()
    }

    fn http_version(&self) -> Version {
        Version::HTTP_11
    }

    fn http3_port(&self) -> Option<u16> {
        None
    }
}

async fn load_device_doc(device_name: &str) -> Result<DeviceDocument> {
    let store = SYS_STORE.lock().await;
    let device_doc = store
        .get(format!("devices/{}/doc", device_name))
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    if device_doc.is_none() {
        return Err(RPCErrors::KeyNotExist(format!(
            "devices/{}/doc",
            device_name
        )));
    }
    let device_doc_str = device_doc.unwrap();
    let device_doc: EncodedDocument = EncodedDocument::from_str(device_doc_str.clone())
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    let device_doc: DeviceDocument = DeviceDocument::decode(&device_doc, None)
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    return Ok(device_doc);
}

/// Both the account `type` and the RBAC role group of an Admin are `admin`.
fn is_privileged_user_type(user_type: &str) -> bool {
    buckyos_api::UserType::parse(user_type.trim()).is_some_and(buckyos_api::UserType::is_privileged)
}

fn user_has_privileged_role_in_policy(policy: &str, user_name: &str) -> bool {
    policy.lines().any(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return false;
        }

        let parts: Vec<&str> = line.split(',').map(|part| part.trim()).collect();
        if parts.len() < 3 || parts[0] != "g" || parts[1] != user_name {
            return false;
        }

        is_privileged_user_type(parts[2])
    })
}

async fn load_privileged_user_doc(user_name: &str) -> Result<OwnerDocument> {
    let store = SYS_STORE.lock().await;
    if !user_is_privileged(&*store, user_name).await? {
        return Err(RPCErrors::NoPermission(format!(
            "user {} is not granted admin/root privilege",
            user_name
        )));
    }

    let owner_doc = store
        .get(format!("users/{}/doc", user_name))
        .await
        .map_err(|err| RPCErrors::ReasonError(err.to_string()))?;
    drop(store);

    let owner_doc =
        owner_doc.ok_or_else(|| RPCErrors::KeyNotExist(format!("users/{}/doc", user_name)))?;
    let encoded_doc = EncodedDocument::from_str(owner_doc)
        .map_err(|err| RPCErrors::ReasonError(format!("parse owner doc failed: {}", err)))?;
    let owner_config = OwnerDocument::decode(&encoded_doc, None)
        .map_err(|err| RPCErrors::ReasonError(format!("decode owner doc failed: {}", err)))?;
    Ok(owner_config)
}

async fn verify_trusted_jwt(jwt: &str) -> Result<RPCSessionToken> {
    // Parse header first to check algorithm and kid
    let header: jsonwebtoken::Header = jsonwebtoken::decode_header(jwt).map_err(|error| {
        error!("JWT decode header error: {}", error);
        RPCErrors::ReasonError("JWT decode header error".to_string())
    })?;

    if header.alg != Algorithm::EdDSA {
        return Err(RPCErrors::ReasonError(
            "JWT algorithm not allowed".to_string(),
        ));
    }

    let claims = decode_jwt_claim_without_verify(jwt).map_err(|error| {
        error!("decode_jwt_claim_without_verify error: {}", error);
        RPCErrors::ReasonError("decode_jwt_claim_without_verify error".to_string())
    })?;

    let key_id = claims
        .get("iss")
        .and_then(|v| v.as_str().map(|s| s.to_string()))
        .or_else(|| header.kid.clone())
        .unwrap_or_else(|| "$default".to_string());

    // Fast path: try current trust keys
    let cached = TRUST_KEYS.lock().await.get(&key_id).cloned();
    let public_key = if let Some(key) = cached {
        key
    } else {
        if key_id == VERIFY_HUB_TOKEN_ISSUER {
            return Err(RPCErrors::InvalidToken(
                "verify-hub trust key is unavailable".to_string(),
            ));
        }
        let real_key = match load_privileged_user_doc(&key_id).await {
            Ok(owner_config) => {
                let owner_key = owner_config.get_default_key().ok_or_else(|| {
                    RPCErrors::ReasonError(format!("privileged user {} has no default key", key_id))
                })?;
                info!("loaded privileged user doc for JWT issuer {}", key_id);
                DecodingKey::from_jwk(&owner_key).map_err(|err| {
                    RPCErrors::ReasonError(format!("parse privileged user key failed: {}", err))
                })?
            }
            Err(user_err) => {
                info!(
                    "issuer {} is not a privileged user doc source: {}",
                    key_id, user_err
                );
                let device_doc = load_device_doc(&key_id).await?;
                if device_doc.device_type != "ood" && device_doc.device_type != "node" {
                    return Err(RPCErrors::ReasonError(format!(
                        "device type is not ood or node: {}",
                        key_id
                    )));
                }
                let device_key = device_doc.get_default_key();
                if device_key.is_none() {
                    return Err(RPCErrors::ReasonError(format!(
                        "device {} has no default key",
                        key_id
                    )));
                }
                let device_key = device_key.unwrap();
                info!("loaded device doc for JWT issuer {}", key_id);
                DecodingKey::from_jwk(&device_key).map_err(|err| {
                    RPCErrors::ReasonError(format!("parse device key failed: {}", err))
                })?
            }
        };

        TRUST_KEYS
            .lock()
            .await
            .entry(key_id)
            .or_insert(real_key)
            .clone()
    };

    // Build token from string and verify signature/claims using the selected key
    let mut rpc_token = RPCSessionToken::from_string(jwt)?;
    rpc_token.verify_by_key(&public_key)?;

    Ok(rpc_token)
}

async fn service_main() -> Result<()> {
    init_logging("system_config_service", true);
    info!("Starting system config service.");
    bootstrap_klog_from_sled_if_enabled()
        .await
        .map_err(|err| RPCErrors::ReasonError(format!("klog bootstrap from sled: {err}")))?;
    if let Err(err) = handle_refresh_trust_keys(TrustReload::Startup).await {
        if !system_config_uses_klog() {
            return Err(err);
        }
        warn!("security config is not readable from klog yet, retry in background: {err}");
        *SECURITY_RELOAD_PENDING.write().await = Some(TrustReload::Startup);
    }
    if needs_security_reload_retry(
        system_config_uses_klog(),
        SECURITY_CONFIG_LOADED.load(Ordering::Acquire),
    ) {
        tokio::spawn(retry_security_reload());
    }
    info!(
        "system config bootstrap mode: {}",
        BOOTSTRAP_CONFIG_MODE.load(Ordering::Acquire)
    );
    tokio::spawn(install_info::monitor(
        get_buckyos_root_dir(),
        SYS_STORE.clone(),
        std::time::Duration::from_secs(30),
    ));
    let web3_bridge = BuckyOSMachineConfig::load_machine_config()
        .unwrap_or_default()
        .web3_bridge;
    let name_config = name_client::NameClientConfig {
        enable_zone_locker: false,
        cache_backend: name_client::CacheBackend::Memory,
        ..Default::default()
    };
    if let Err(error) = name_client::init_name_lib_ex(&web3_bridge, name_config).await {
        warn!("name lib init failed, profiles of other Zones cannot be fetched: {error}");
    }

    let server = SystemConfigServer::new();
    let service_port = selected_system_config_port();
    info!("Starting system config service on port {}", service_port);
    let runner = Runner::new(service_port);
    let _ = runner.add_http_server("/kapi/system_config".to_string(), Arc::new(server));

    let resolver = ZoneDidResolver {};
    let _ = runner.add_http_server("/".to_string(), Arc::new(resolver));
    let _ = runner.run().await;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    service_main()
        .await
        .inspect_err(|err| error!("system-config failed: {err}"))
}

#[cfg(test)]
mod test;
