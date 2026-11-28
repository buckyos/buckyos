use crate::agent_mgr::{AgentKv, ZoneKv};
use crate::image_data_url::{validate_image_data_url, MAX_AVATAR_PX};
use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{kRPC, RPCErrors, RPCRequest, RPCResponse, RPCResult};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use buckyos_api::{
    get_buckyos_api_runtime, AccessDenial, DenyReason, PasswordState, ProfileLink, SchedulerClient,
    SystemConfigClient, SystemConfigError, UserContactSettings, UserPrivateProfile, UserProfile,
    UserSettings, UserState, UserTunnelBinding, UserType, CONTROL_PANEL_SERVICE_UNIQUE_ID,
    SCHEDULER_SERVICE_SERVICE_PORT,
};
use buckyos_kit::{buckyos_get_unix_timestamp, KVAction};
use jsonwebtoken::jwk::Jwk;
use log::*;
use name_lib::{generate_ed25519_key_pair, OwnerDocument, DID};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

const USER_INVITE_PREFIX: &str = "services/control_panel/user_invites";
const PROFILE_SYSTEM_CONTACT_KEY: &str = "system_contact";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct UserInviteRecord {
    invite_id: String,
    created_by: String,
    created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<u64>,
    state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_did: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    show_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    oauth_email: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    bind_existing: bool,
    default_user_type: UserType,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    accepted_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    accepted_user_id: Option<String>,
}

// ─── helpers ────────────────────────────────────────────────────────────────

/// Resolve the target user_id from the request; defaults to the caller.
fn resolve_target_user_id(req: &RPCRequest, principal: &RpcAuthPrincipal) -> String {
    ControlPanelServer::param_str(req, "user_id").unwrap_or_else(|| principal.username.clone())
}

/// Build a fresh `SystemConfigClient` authenticated with the *caller's* RPC
/// session token, so user records are read and written under the caller's
/// own RBAC permissions instead of the control_panel service identity.
async fn system_config_client_for_caller(
    req: &RPCRequest,
) -> Result<SystemConfigClient, RPCErrors> {
    let runtime = get_buckyos_api_runtime()?;
    let url = runtime.get_system_config_url();
    let token = req
        .token
        .as_deref()
        .ok_or_else(|| RPCErrors::InvalidToken("missing caller session token".to_string()))?;
    Ok(SystemConfigClient::new(Some(url.as_str()), Some(token)))
}

/// Ensure the caller is admin/root **or** is operating on their own account.
fn require_self_or_admin(
    principal: &RpcAuthPrincipal,
    target_user_id: &str,
) -> Result<(), RPCErrors> {
    if principal.user_type.is_privileged() || principal.username == target_user_id {
        Ok(())
    } else {
        Err(RPCErrors::ReasonError(
            "Only admin or the user themselves can perform this operation".to_string(),
        ))
    }
}

pub(crate) fn require_admin(principal: &RpcAuthPrincipal) -> Result<(), RPCErrors> {
    if principal.user_type.is_privileged() {
        Ok(())
    } else {
        Err(RPCErrors::ReasonError(
            "Admin privileges required".to_string(),
        ))
    }
}

/// Admin methods that write with the Control Panel service identity: only from
/// the administrator's Control Panel session, never from an App holding it.
pub(crate) fn require_control_panel_admin(principal: &RpcAuthPrincipal) -> Result<(), RPCErrors> {
    require_admin(principal)?;
    if !principal.is_control_panel_session {
        return Err(RPCErrors::NoPermission(
            "this admin method needs a Control Panel session".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_username(name: &str) -> Result<(), RPCErrors> {
    if name.is_empty() || name.len() > 64 {
        return Err(RPCErrors::ParseRequestError(
            "user_id must be 1-64 characters".to_string(),
        ));
    }
    // only allow alphanumeric, underscore, hyphen, dot
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(RPCErrors::ParseRequestError(
            "user_id contains invalid characters (allowed: a-z, 0-9, _, -, .)".to_string(),
        ));
    }
    // reserved names
    if matches!(name, "root" | "system" | "admin" | "guest") {
        return Err(RPCErrors::ParseRequestError(format!(
            "'{}' is a reserved username",
            name
        )));
    }
    Ok(())
}

pub(crate) fn validate_password_hash(password_hash: &str) -> Result<(), RPCErrors> {
    let decoded = STANDARD.decode(password_hash).map_err(|_| {
        RPCErrors::ParseRequestError(
            "password_hash must be a base64-encoded SHA-256 digest".to_string(),
        )
    })?;
    if decoded.len() != 32 {
        return Err(RPCErrors::ParseRequestError(
            "password_hash must be a base64-encoded SHA-256 digest".to_string(),
        ));
    }
    Ok(())
}

/// Only the assignable account types (admin, user, limited) are accepted.
fn parse_user_type(s: &str) -> Result<UserType, RPCErrors> {
    UserType::parse(s.trim().to_lowercase().as_str())
        .filter(|user_type| user_type.is_assignable())
        .ok_or_else(|| {
            RPCErrors::ParseRequestError(format!(
                "Invalid user_type: {} (expected admin, user or limited)",
                s
            ))
        })
}

/// `groups` names system user groups; each must be defined.
pub(crate) async fn parse_system_groups(req: &RPCRequest) -> Result<Vec<String>, RPCErrors> {
    let Some(value) = req.params.get("groups") else {
        return Ok(Vec::new());
    };
    let mut groups: Vec<String> = serde_json::from_value(value.clone()).map_err(|e| {
        RPCErrors::ParseRequestError(format!("groups must be a list of group ids: {}", e))
    })?;
    groups.sort();
    groups.dedup();
    if groups.is_empty() {
        return Ok(groups);
    }
    let defined = crate::user_group_mgr::load_user_group_directory()
        .await?
        .defined_group_ids();
    for group in &groups {
        if !defined.contains(group) {
            return Err(RPCErrors::ParseRequestError(format!(
                "user group '{}' does not exist",
                group
            )));
        }
    }
    Ok(groups)
}

/// P-2: an invitation brings in a User or Limited account; Admin comes from
/// `user.change_type`.
fn invite_user_type(raw: Option<&str>) -> Result<UserType, RPCErrors> {
    let user_type = raw
        .map(parse_user_type)
        .transpose()?
        .unwrap_or(UserType::User);
    if !matches!(user_type, UserType::User | UserType::Limited) {
        return Err(RPCErrors::ParseRequestError(
            "user.invite.create invites User or Limited accounts; promote to Admin with user.change_type".to_string(),
        ));
    }
    Ok(user_type)
}

/// PRE-04: who may replace an account's password with `user.change_password`,
/// always from a Control Panel session (an App-target session never changes a
/// password). The account itself when its override (or type default) allows it
/// and it already has a password (the first one goes through
/// `auth.invite.set_password`): a User or Admin re-proves the password with a
/// sudo session, as the system-config rule it replaces required; a Limited
/// account cannot sudo and relies on its override. An administrator changes
/// another account's password with a sudo session.
fn password_change_allowed(
    principal: &RpcAuthPrincipal,
    target: &str,
    settings: &UserSettings,
) -> Result<(), RPCErrors> {
    if principal.session.is_external || !principal.is_control_panel_session {
        return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed)
            .at(CONTROL_PANEL_SERVICE_UNIQUE_ID, "user.change_password")
            .into_rpc_error());
    }
    if principal.username == target {
        if !settings.password_state.is_set() {
            return Err(AccessDenial::new(DenyReason::CredentialState)
                .at(CONTROL_PANEL_SERVICE_UNIQUE_ID, "user.change_password")
                .with_detail("password_unset")
                .into_rpc_error());
        }
        if !settings.can_change_password() {
            return Err(RPCErrors::NoPermission(
                "This account is not allowed to change its password".to_string(),
            ));
        }
        if !principal.is_restricted() && !principal.session.is_sudo {
            return Err(RPCErrors::NoPermission(
                "changing your password needs a sudo session".to_string(),
            ));
        }
        return Ok(());
    }
    if !principal.user_type.is_privileged() || principal.is_restricted() {
        return Err(RPCErrors::NoPermission(
            "Only admin or the user themselves can perform this operation".to_string(),
        ));
    }
    if !principal.session.is_sudo {
        return Err(RPCErrors::NoPermission(
            "changing another account's password needs a sudo session".to_string(),
        ));
    }
    Ok(())
}

fn settings_options_value(settings: &UserSettings) -> Value {
    json!({
        "groups": settings.groups,
        "allow_password_change": settings.allow_password_change,
        "allow_contact_edit": settings.allow_contact_edit,
        "can_change_password": settings.can_change_password(),
        "can_edit_contacts": settings.can_edit_contacts(),
    })
}

fn parse_user_state(s: &str) -> Result<UserState, RPCErrors> {
    UserState::try_from(s.to_string())
        .map_err(|_| RPCErrors::ParseRequestError(format!("Invalid user state: {}", s)))
}

fn default_contact_settings(did: Option<String>) -> UserContactSettings {
    UserContactSettings {
        did,
        ..Default::default()
    }
}

fn public_profile_from_parts(
    did: DID,
    name: Option<String>,
    display_name: Option<String>,
    avatar: Option<String>,
    meta: Option<Value>,
    extra: HashMap<String, Value>,
) -> UserProfile {
    UserProfile {
        did,
        name,
        display_name,
        avatar,
        meta,
        headline: None,
        bio: None,
        location: None,
        organization: None,
        title: None,
        birthday: None,
        tags: Vec::new(),
        bkg_image: None,
        links: HashMap::new(),
        public_contacts: HashMap::new(),
        extra,
    }
}

fn profile_from_owner_config(owner_config: &OwnerDocument) -> UserPrivateProfile {
    UserPrivateProfile::from(public_profile_from_parts(
        owner_config.id.clone(),
        Some(owner_config.name.clone()),
        Some(owner_config.display_name.clone()),
        owner_config.avatar.clone(),
        owner_config.meta.clone(),
        owner_config.extra_info.clone(),
    ))
}

fn profile_from_user_id(user_id: &str) -> UserPrivateProfile {
    UserPrivateProfile::from(public_profile_from_parts(
        DID::new("bns", user_id),
        Some(user_id.to_string()),
        Some(user_id.to_string()),
        None,
        None,
        HashMap::new(),
    ))
}

pub(crate) fn profile_system_contact(profile: &UserPrivateProfile) -> Option<UserContactSettings> {
    profile
        .private_extra
        .get(PROFILE_SYSTEM_CONTACT_KEY)
        .and_then(|value| serde_json::from_value::<UserContactSettings>(value.clone()).ok())
}

fn set_profile_system_contact(
    profile: &mut UserPrivateProfile,
    contact: &UserContactSettings,
) -> Result<(), RPCErrors> {
    profile.private_extra.insert(
        PROFILE_SYSTEM_CONTACT_KEY.to_string(),
        serde_json::to_value(contact)
            .map_err(|e| RPCErrors::ReasonError(format!("Serialize contact error: {}", e)))?,
    );
    Ok(())
}

/// The locally saved profile is the explicit setting; the DID document only fills fields it leaves empty.
pub(crate) fn merge_profile_values(local_profile: Option<Value>, did_profile: Option<Value>) -> Value {
    let mut merged = match local_profile {
        Some(Value::Object(profile)) => profile,
        _ => serde_json::Map::new(),
    };
    if let Some(Value::Object(document)) = did_profile {
        for (key, value) in document {
            let unset = merged.get(&key).map_or(true, |current| {
                current.is_null() || current.as_str().is_some_and(|text| text.trim().is_empty())
            });
            if unset {
                merged.insert(key, value);
            }
        }
    }
    Value::Object(merged)
}

fn apply_profile_text_patch(
    profile: &mut UserPrivateProfile,
    req: &RPCRequest,
) -> Result<(), RPCErrors> {
    let avatar_key = if req.params.get("avatar").is_some() {
        "avatar"
    } else {
        "avatar_url"
    };
    if let Some(avatar) = ControlPanelServer::param_text_patch(req, avatar_key)? {
        if let Some(value) = avatar.as_deref() {
            validate_image_data_url("avatar", value, MAX_AVATAR_PX)?;
        }
        profile.avatar = avatar;
    }
    for (key, slot) in [
        ("display_name", &mut profile.display_name),
        ("name", &mut profile.name),
        ("headline", &mut profile.headline),
        ("title", &mut profile.title),
        ("bio", &mut profile.bio),
        ("location", &mut profile.location),
        ("organization", &mut profile.organization),
        ("birthday", &mut profile.birthday),
        ("bkg_image", &mut profile.bkg_image),
    ] {
        if let Some(value) = ControlPanelServer::param_text_patch(req, key)? {
            *slot = value;
        }
    }
    if let Some(website) = ControlPanelServer::param_text_patch(req, "website")? {
        match website {
            Some(url) => {
                profile.links.insert(
                    "website".to_string(),
                    ProfileLink {
                        label: "Website".to_string(),
                        url,
                    },
                );
            }
            None => {
                profile.links.remove("website");
            }
        }
    }
    for key in ["email", "phone"] {
        if let Some(value) = ControlPanelServer::param_text_patch(req, key)? {
            match value {
                Some(text) => {
                    profile.extra.insert(key.to_string(), Value::String(text));
                }
                None => {
                    profile.extra.remove(key);
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn public_profile_value(profile: &UserPrivateProfile) -> Value {
    serde_json::to_value(profile.to_public_profile()).unwrap_or_else(|_| json!({}))
}

pub(crate) fn profile_value_from_doc(doc: &Value) -> Option<Value> {
    doc.get("profile")
        .cloned()
        .or_else(|| doc.get("meta").cloned())
        .filter(|value| value.is_object())
}

/// Importing an already-mapped DID as a fresh account must not bypass its state or change its privileges.
async fn require_unmapped_native_did(kv: &dyn AgentKv, did: &DID) -> Result<(), RPCErrors> {
    let denied = || RPCErrors::NoPermission("This DID already belongs to a Zone account".into());
    if kv
        .get(&buckyos_api::native_login_binding_key(&did.to_string()))
        .await?
        .is_some()
    {
        return Err(denied());
    }
    for id in kv.list("users").await? {
        let key = format!("users/{id}/doc");
        if let Some((raw, _)) = kv.get(&key).await? {
            if buckyos_api::user_did_from_doc_value(&key, &raw)? == *did {
                return Err(denied());
            }
        }
    }
    Ok(())
}

const DID_BINDING_PREFIX: &str = "services/control_panel/did_bindings";

/// A DID of another Zone an administrator bound to an account of this Zone (UserType.md §3.1,
/// `user.did_binding.add` / `user.create` with `bound_did`): that Zone still proves the DID with
/// its own device's signature, and verify-hub then signs it in as the account (for now only to
/// AICC, the cross-Zone target `aicc`). The login mapping itself is the
/// `native_login_binding_key(did)` record; this one keeps the DID so the binding can be listed
/// and removed. Unlike an invitation, nothing requires the DID's OwnerDocument to name this Zone.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct DidBindingRecord {
    did: String,
    user_id: String,
    created_by: String,
    created_at: u64,
}

/// `services/control_panel/did_bindings/<sha256(did)>`, the same digest as the login mapping.
fn did_binding_key(did: &str) -> String {
    let login_key = buckyos_api::native_login_binding_key(did);
    let digest = login_key.rsplit('/').next().unwrap_or_default();
    format!("{DID_BINDING_PREFIX}/{digest}")
}

/// A native DID an administrator may bind; an OAuth identity this Zone synthesizes is bound
/// through its login source instead.
fn bindable_did(settings: &buckyos_api::SsoSettings, raw: &str) -> Result<DID, RPCErrors> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(RPCErrors::ParseRequestError("Missing did".into()));
    }
    if raw.contains('*') || buckyos_api::external_source_for_did(settings, raw).is_some() {
        return Err(RPCErrors::ParseRequestError(
            "Bind the native DID of the other Zone (its owner DID), not an OAuth identity".into(),
        ));
    }
    DID::from_str(raw).map_err(|e| RPCErrors::ParseRequestError(format!("invalid DID: {e}")))
}

/// The records binding `did` to `user_id`, all `Create`: a DID already bound (or an account's
/// own DID) is refused, and two bindings of one DID cannot both commit.
async fn did_binding_actions(
    kv: &dyn AgentKv,
    did: &DID,
    user_id: &str,
    created_by: &str,
    now: u64,
) -> Result<(HashMap<String, KVAction>, DidBindingRecord), RPCErrors> {
    require_unmapped_native_did(kv, did).await?;
    let record = DidBindingRecord {
        did: did.to_string(),
        user_id: user_id.to_string(),
        created_by: created_by.to_string(),
        created_at: now,
    };
    let actions = HashMap::from([
        (
            buckyos_api::native_login_binding_key(&record.did),
            KVAction::Create(to_json(&record.user_id)?),
        ),
        (did_binding_key(&record.did), KVAction::Create(to_json(&record)?)),
    ]);
    Ok((actions, record))
}

/// Bind `did` to an existing account of any type but root that is not deleted; the account must
/// not change meanwhile.
async fn bind_did_to_account(
    kv: &dyn AgentKv,
    did: &DID,
    user_id: &str,
    created_by: &str,
    now: u64,
) -> Result<DidBindingRecord, RPCErrors> {
    let settings_key = format!("users/{user_id}/settings");
    let (raw, version) = kv
        .get(&settings_key)
        .await?
        .ok_or_else(|| RPCErrors::ReasonError(format!("User '{user_id}' not found")))?;
    let settings: UserSettings = serde_json::from_str(&raw)
        .map_err(|e| RPCErrors::ReasonError(format!("Corrupted user settings: {e}")))?;
    if settings.user_id != user_id
        || !settings.user_type.can_login()
        || matches!(settings.state, UserState::Deleted)
    {
        return Err(RPCErrors::NoPermission(
            "Only an account other than root that is not deleted can be bound to a DID".into(),
        ));
    }
    let (actions, record) = did_binding_actions(kv, did, user_id, created_by, now).await?;
    kv.exec_tx(actions, Some((settings_key, version))).await?;
    Ok(record)
}

/// Remove a binding an administrator made; the account itself stays. Sessions it signed in end
/// at their next refresh (verify-hub checks the binding again).
async fn unbind_did(kv: &dyn AgentKv, did: &DID) -> Result<DidBindingRecord, RPCErrors> {
    let did = did.to_string();
    let record_key = did_binding_key(&did);
    let (raw, version) = kv.get(&record_key).await?.ok_or_else(|| {
        RPCErrors::ReasonError("No administrator binding of this DID exists".into())
    })?;
    let record: DidBindingRecord = serde_json::from_str(&raw)
        .map_err(|e| RPCErrors::ReasonError(format!("Corrupted DID binding: {e}")))?;
    let mut actions = HashMap::from([(record_key.clone(), KVAction::Remove)]);
    let login_key = buckyos_api::native_login_binding_key(&did);
    if let Some((raw, _)) = kv.get(&login_key).await? {
        if serde_json::from_str::<String>(&raw).ok().as_deref() == Some(record.user_id.as_str()) {
            actions.insert(login_key, KVAction::Remove);
        }
    }
    kv.exec_tx(actions, Some((record_key, version))).await?;
    Ok(record)
}

async fn list_did_bindings(
    kv: &dyn AgentKv,
    user_id: Option<&str>,
) -> Result<Vec<DidBindingRecord>, RPCErrors> {
    let mut records = Vec::new();
    for name in kv.list(DID_BINDING_PREFIX).await? {
        let key = format!("{DID_BINDING_PREFIX}/{name}");
        let Some((raw, _)) = kv.get(&key).await? else {
            continue;
        };
        let record: DidBindingRecord = serde_json::from_str(&raw)
            .map_err(|e| RPCErrors::ReasonError(format!("Corrupted {key}: {e}")))?;
        if user_id.map_or(true, |user_id| user_id == record.user_id) {
            records.push(record);
        }
    }
    records.sort_by(|a, b| (&a.user_id, &a.did).cmp(&(&b.user_id, &b.did)));
    Ok(records)
}

async fn verified_owner_document(did: &DID) -> Result<OwnerDocument, RPCErrors> {
    buckyos_api::resolve_federation_owner(did)
        .await
        .map_err(|error| RPCErrors::ReasonError(format!("resolve invited DID: {error}")))
}

fn invite_key(id: &str) -> Result<String, RPCErrors> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(RPCErrors::ParseRequestError("invalid invite_id".into()));
    }
    Ok(format!("{USER_INVITE_PREFIX}/{id}"))
}

fn require_invite_owner_session(
    principal: Option<&RpcAuthPrincipal>,
    owner_did: &DID,
) -> Result<(), RPCErrors> {
    let principal = ControlPanelServer::require_rpc_principal(principal)?;
    if !principal.is_user_session
        || !principal.is_control_panel_session
        || principal.session.auth_method != Some(buckyos_api::AuthMethod::DidFederation)
        || principal.owner_did != owner_did.to_string()
    {
        return Err(RPCErrors::NoPermission(
            "accepting an invitation requires a DID federation session for its owner_config DID"
                .to_string(),
        ));
    }
    Ok(())
}

async fn pending_invitation(
    kv: &dyn AgentKv,
    id: &str,
    now: u64,
) -> Result<(UserInviteRecord, u64), RPCErrors> {
    let (raw, version) = kv
        .get(&invite_key(id)?)
        .await?
        .ok_or_else(|| RPCErrors::ReasonError("Invitation not found".into()))?;
    let record: UserInviteRecord = serde_json::from_str(&raw)
        .map_err(|e| RPCErrors::ReasonError(format!("Corrupted invitation: {e}")))?;
    if record.invite_id != id
        || record.state != "pending"
        || record.expires_at.is_some_and(|exp| exp <= now)
    {
        return Err(RPCErrors::ReasonError(
            "Invitation is closed or has expired".into(),
        ));
    }
    Ok((record, version))
}

async fn finish_invitation(
    kv: &dyn AgentKv,
    mut invite: UserInviteRecord,
    invite_version: u64,
    zone: &DID,
    user_id: String,
    password: &str,
    now: u64,
    mut actions: HashMap<String, KVAction>,
) -> Result<(String, UserInviteRecord), RPCErrors> {
    validate_username(&user_id)?;
    if !password.is_empty() {
        validate_password_hash(password)?;
    }
    let path = invite_key(&invite.invite_id)?;
    let settings_key = format!("users/{user_id}/settings");
    let existing = kv.get(&settings_key).await?;
    let mut guard = (path.clone(), invite_version);
    let reserved = existing.is_some();
    if let Some((raw, version)) = existing {
        let settings: UserSettings = serde_json::from_str(&raw)
            .map_err(|e| RPCErrors::ReasonError(format!("Corrupted user settings: {e}")))?;
        if invite.target_user_id.as_ref() != Some(&user_id)
            || settings.user_id != user_id
            || !(if invite.bind_existing {
                settings.is_active()
                    && matches!(settings.user_type, UserType::User | UserType::Admin)
            } else {
                matches!(settings.state, UserState::Pending)
            })
        {
            return Err(RPCErrors::ReasonError(
                "Account is unavailable for this invitation".into(),
            ));
        }
        // An administrator can suspend or delete the reservation between this read and activation.
        // The consumption record below protects the invite when this CAS protects the account.
        guard = (settings_key.clone(), version);
    } else if invite.bind_existing || invite.target_user_id.is_some() {
        return Err(RPCErrors::ReasonError("Reserved account is missing".into()));
    }
    if !invite.bind_existing {
        let settings = UserSettings {
            user_id: user_id.clone(),
            user_type: invite.default_user_type,
            password: password.to_string(),
            state: UserState::Active,
            res_pool_id: "default".to_string(),
            is_local: true,
            allow_password_change: None,
            allow_contact_edit: None,
            groups: invite.groups.clone(),
            password_state: if password.is_empty() {
                PasswordState::Unset
            } else {
                PasswordState::Set
            },
        };
        let (mut account, _) = new_account_actions(
            &settings,
            invite.show_name.as_deref().unwrap_or(&user_id),
            zone,
            true,
        )?;
        if reserved {
            for key in [&settings_key, &format!("users/{user_id}/profile")] {
                if let Some(KVAction::Create(record)) = account.remove(key) {
                    account.insert(key.to_string(), KVAction::Update(record));
                }
            }
        }
        actions.extend(account);
    }
    invite.state = "accepted".into();
    invite.accepted_at = Some(now);
    invite.accepted_user_id = Some(user_id.clone());
    actions.insert(
        format!(
            "services/control_panel/user_invite_receipts/{}",
            invite.invite_id
        ),
        KVAction::Create(to_json(&user_id)?),
    );
    actions.insert(path, KVAction::Update(to_json(&invite)?));
    kv.exec_tx(actions, Some(guard)).await?;
    Ok((user_id, invite))
}

async fn accept_user_invitation(
    kv: &dyn AgentKv,
    invite_id: &str,
    owner: &OwnerDocument,
    zone: &DID,
    password: &str,
    now: u64,
) -> Result<(String, UserInviteRecord), RPCErrors> {
    let (invite, version) = pending_invitation(kv, invite_id, now).await?;
    let did = owner.id.to_string();
    if invite.oauth_email.is_some() || invite.target_did.as_deref() != Some(&did) {
        return Err(RPCErrors::NoPermission(
            "Invitation recipient mismatch".into(),
        ));
    }
    let user_id = invite
        .target_user_id
        .clone()
        .unwrap_or_else(|| owner.name.trim().to_lowercase());
    let actions = HashMap::from([(
        buckyos_api::native_login_binding_key(&did),
        KVAction::Create(to_json(&user_id)?),
    )]);
    finish_invitation(kv, invite, version, zone, user_id, password, now, actions).await
}

pub(crate) async fn oauth_invite_user(
    kv: &dyn AgentKv,
    invite_id: &str,
) -> Result<String, RPCErrors> {
    let (invite, _) = pending_invitation(kv, invite_id, buckyos_get_unix_timestamp()).await?;
    invite
        .target_user_id
        .ok_or_else(|| RPCErrors::ReasonError("Invitation is missing its reserved user".into()))
}

pub(crate) async fn accept_oauth_invite(
    kv: &dyn AgentKv,
    invite_id: &str,
    identity: &crate::oauth::VerifiedOAuth,
) -> Result<String, RPCErrors> {
    let zone = &get_buckyos_api_runtime()?.zone_id;
    let user =
        activate_oauth_invite(kv, invite_id, identity, zone, buckyos_get_unix_timestamp()).await?;
    if let Err(error) = after_account_created(&user, "user.invite.accept").await {
        warn!("OAuth account {user} committed; RBAC refresh failed: {error}");
    }
    Ok(user)
}

async fn activate_oauth_invite(
    kv: &dyn AgentKv,
    invite_id: &str,
    identity: &crate::oauth::VerifiedOAuth,
    zone: &DID,
    now: u64,
) -> Result<String, RPCErrors> {
    let (invite, version) = pending_invitation(kv, invite_id, now).await?;
    if identity.source_id != "google"
        || invite.oauth_email.as_deref() != Some(identity.email.as_str())
    {
        return Err(RPCErrors::NoPermission(
            "Invitation recipient mismatch".into(),
        ));
    }
    let user_id = invite
        .target_user_id
        .clone()
        .ok_or_else(|| RPCErrors::ReasonError("Invitation is missing its reserved user".into()))?;
    let (subject, mut actions) =
        crate::oauth::subject_actions(kv, identity, Some(&user_id)).await?;
    if invite.target_did.as_deref() != Some(&subject.did) {
        return Err(RPCErrors::NoPermission(
            "Invitation recipient mismatch".into(),
        ));
    }
    actions.insert(
        format!("services/control_panel/user_login_sources/{user_id}/google"),
        KVAction::Create(to_json(&subject.did)?),
    );
    finish_invitation(kv, invite, version, zone, user_id.clone(), "", now, actions).await?;
    Ok(user_id)
}

fn parse_user_profile_payload(
    value: &Value,
    fallback_did: &DID,
) -> Result<UserPrivateProfile, RPCErrors> {
    let mut profile_value = value.clone();
    if let Value::Object(map) = &mut profile_value {
        if !map.contains_key("did") && !map.contains_key("id") {
            map.insert("did".to_string(), Value::String(fallback_did.to_string()));
        }
    }
    let profile = serde_json::from_value::<UserPrivateProfile>(profile_value)
        .map_err(|e| RPCErrors::ParseRequestError(format!("Invalid profile payload: {}", e)))?;
    if profile.did != *fallback_did {
        return Err(RPCErrors::ParseRequestError(
            "profile.did does not match target user".to_string(),
        ));
    }
    Ok(profile)
}

fn value_contains_zone(value: &Value, zone_did: &str) -> bool {
    match value {
        Value::String(text) => text == zone_did,
        Value::Array(items) => items.iter().any(|item| value_contains_zone(item, zone_did)),
        Value::Object(map) => map.values().any(|item| value_contains_zone(item, zone_did)),
        _ => false,
    }
}

fn owner_is_bound_to_zone(owner_config: &OwnerDocument, zone_did: &DID) -> bool {
    if owner_config.id == *zone_did {
        return true;
    }
    if owner_config.is_bound_to_zone(zone_did) {
        return true;
    }
    let zone = zone_did.to_string();
    owner_config
        .extra_info
        .get("binded_zone_list")
        .or_else(|| owner_config.extra_info.get("bound_zone_list"))
        .map(|value| value_contains_zone(value, zone.as_str()))
        .unwrap_or(false)
}

/// A Zone-hosted OwnerDocument (`<user>.<zone>`) and its private key. Only
/// accounts this Zone is the canonical zone of name it as the default zone;
/// exclusive-invite and self-registered accounts never do (D-2).
fn generated_owner_config(
    user_id: &str,
    show_name: &str,
    zone_did: &DID,
    canonical_here: bool,
) -> Result<(OwnerDocument, String), RPCErrors> {
    let (private_key, public_key) = generate_ed25519_key_pair();
    let public_key: Jwk = serde_json::from_value(public_key)
        .map_err(|e| RPCErrors::ReasonError(format!("Invalid generated public key: {}", e)))?;
    let user_did = DID::new(
        zone_did.method.as_str(),
        format!("{}.{}", user_id, zone_did.id).as_str(),
    );
    let mut owner_config = OwnerDocument::new(
        user_did,
        user_id.to_string(),
        show_name.to_string(),
        public_key,
    );
    if canonical_here {
        owner_config.set_default_zone_did(zone_did.clone());
    }
    Ok((owner_config, private_key))
}

fn to_json<T: Serialize>(value: &T) -> Result<String, RPCErrors> {
    serde_json::to_string(value)
        .map_err(|e| RPCErrors::ReasonError(format!("Serialize error: {}", e)))
}

/// The records of a new local account (settings, OwnerDocument, key, profile),
/// all `Create` so a concurrent account of the same name fails the transaction.
/// Returns them with the account DID.
pub(crate) fn new_account_actions(
    settings: &UserSettings,
    show_name: &str,
    zone_did: &DID,
    canonical_here: bool,
) -> Result<(HashMap<String, KVAction>, DID), RPCErrors> {
    let user_id = settings.user_id.as_str();
    let (owner_config, private_key) =
        generated_owner_config(user_id, show_name, zone_did, canonical_here)?;
    let user_did = owner_config.id.clone();
    let settings_json = to_json(settings)?;
    let doc_json = to_json(&owner_config)?;
    let mut profile = profile_from_owner_config(&owner_config);
    set_profile_system_contact(
        &mut profile,
        &default_contact_settings(Some(user_did.to_string())),
    )?;
    let profile_json = to_json(&profile)?;
    let actions = HashMap::from([
        (
            format!("users/{user_id}/settings"),
            KVAction::Create(settings_json),
        ),
        (format!("users/{user_id}/doc"), KVAction::Create(doc_json)),
        (
            format!("security/{user_id}/key"),
            KVAction::Create(private_key),
        ),
        (
            format!("users/{user_id}/profile"),
            KVAction::Create(profile_json),
        ),
    ]);
    Ok((actions, user_did))
}

/// After a committed account: RBAC places it in its type group and msg-center
/// learns it. The RBAC result is returned; a failed msg-center reload only warns.
pub(crate) async fn after_account_created(user_id: &str, reason: &str) -> Result<(), RPCErrors> {
    let refresh_result = refresh_rbac_by_scheduler(reason).await;
    if let Err(error) = &refresh_result {
        warn!("User '{user_id}' was committed but scheduler RBAC refresh failed: {error}");
    }
    if let Err(error) = crate::agent_mgr::reload_msg_center().await {
        warn!("msg-center reload after creating {user_id} failed: {error}");
    }
    refresh_result
}

async fn load_user_settings(
    client: &SystemConfigClient,
    user_id: &str,
) -> Result<UserSettings, RPCErrors> {
    let settings_path = format!("users/{}/settings", user_id);
    let settings_val = client
        .get(&settings_path)
        .await
        .map_err(|e| RPCErrors::ReasonError(format!("User '{}' not found: {}", user_id, e)))?;
    serde_json::from_str(&settings_val.value)
        .map_err(|e| RPCErrors::ReasonError(format!("Corrupted user settings: {}", e)))
}

pub(crate) async fn load_user_profile(
    client: &SystemConfigClient,
    user_id: &str,
) -> Result<Option<UserPrivateProfile>, RPCErrors> {
    let profile_path = format!("users/{}/profile", user_id);
    match client.get(&profile_path).await {
        Ok(profile_val) => serde_json::from_str::<UserPrivateProfile>(&profile_val.value)
            .map(Some)
            .map_err(|e| RPCErrors::ReasonError(format!("Corrupted user profile: {}", e))),
        Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
        Err(e) => Err(RPCErrors::ReasonError(format!(
            "Failed to load user profile: {}",
            e
        ))),
    }
}

async fn save_user_profile(
    client: &SystemConfigClient,
    user_id: &str,
    profile: &UserPrivateProfile,
) -> Result<(), RPCErrors> {
    let profile_path = format!("users/{}/profile", user_id);
    let profile_json = serde_json::to_string(profile)
        .map_err(|e| RPCErrors::ReasonError(format!("Serialize error: {}", e)))?;
    if client.set(&profile_path, &profile_json).await.is_err() {
        client
            .create(&profile_path, &profile_json)
            .await
            .map_err(|e| RPCErrors::ReasonError(format!("Failed to save user profile: {}", e)))?;
    }
    Ok(())
}

pub(crate) async fn refresh_rbac_by_scheduler(reason: &str) -> Result<(), RPCErrors> {
    let runtime = get_buckyos_api_runtime()?;
    let scheduler_url = format!(
        "http://127.0.0.1:{}/kapi/scheduler",
        SCHEDULER_SERVICE_SERVICE_PORT
    );
    let session_token = runtime.get_session_token().await;
    let scheduler_client =
        SchedulerClient::new(kRPC::new(scheduler_url.as_str(), Some(session_token)));
    let response = scheduler_client.refresh_rbac().await?;
    info!(
        "Scheduler RBAC refresh after {}: updated={} tx_action_count={}",
        reason, response.updated, response.tx_action_count
    );
    Ok(())
}

fn user_create_result(
    user_id: &str,
    user_type: &UserType,
    refresh_result: Result<(), RPCErrors>,
) -> Value {
    let (rbac_refreshed, warning) = match refresh_result {
        Ok(()) => (true, None),
        Err(error) => (
            false,
            Some(format!(
                "User was created, but RBAC refresh is pending: {}",
                error
            )),
        ),
    };
    let mut result = json!({
        "ok": true,
        "created": true,
        "rbac_refreshed": rbac_refreshed,
        "user_id": user_id,
        "user_type": user_type,
        "state": "active",
    });
    if let Some(warning) = warning {
        result["warning"] = Value::String(warning);
    }
    result
}

async fn require_user_not_deleted(kv: &dyn AgentKv, user_id: &str) -> Result<(), RPCErrors> {
    if let Some((raw, _)) = kv.get(&format!("users/{user_id}/settings")).await? {
        let settings: UserSettings = serde_json::from_str(&raw)
            .map_err(|error| RPCErrors::ReasonError(format!("Corrupted user settings: {error}")))?;
        if matches!(settings.state, UserState::Deleted) {
            return Err(crate::agent_mgr::reason(
                "user_deleted",
                format!(
                    "User '{user_id}' was deleted; restore the existing account with user.change_state (state: active). Its identity, credentials, permissions and data are retained."
                ),
            ));
        }
    }
    Ok(())
}

async fn save_user_state(
    kv: &dyn AgentKv,
    principal: &RpcAuthPrincipal,
    target: &str,
    new_state: UserState,
) -> Result<UserState, RPCErrors> {
    require_admin(principal)?;
    if !matches!(new_state, UserState::Active) {
        if target == "root" {
            return Err(RPCErrors::ReasonError(
                "Cannot change root user state to non-active".to_string(),
            ));
        }
        if target == principal.username {
            return Err(RPCErrors::ReasonError(
                "Cannot change your own state to non-active".to_string(),
            ));
        }
    }
    let path = format!("users/{target}/settings");
    let (raw, version) = kv
        .get(&path)
        .await?
        .ok_or_else(|| RPCErrors::ReasonError(format!("User '{target}' not found")))?;
    let mut settings: UserSettings = serde_json::from_str(&raw)
        .map_err(|error| RPCErrors::ReasonError(format!("Corrupted user settings: {error}")))?;
    if matches!(settings.user_type, UserType::Root) && !matches!(new_state, UserState::Active) {
        return Err(RPCErrors::ReasonError(
            "Cannot change root user state to non-active".to_string(),
        ));
    }
    settings.state = new_state;
    kv.exec_tx(
        HashMap::from([(path.clone(), KVAction::Update(to_json(&settings)?))]),
        Some((path, version)),
    )
    .await?;
    Ok(settings.state)
}

fn user_state_result(
    user_id: &str,
    state: &UserState,
    refresh_result: Result<(), RPCErrors>,
) -> Value {
    let mut result = json!({
        "ok": true,
        "user_id": user_id,
        "state": state,
        "rbac_refreshed": refresh_result.is_ok(),
    });
    if let Err(error) = refresh_result {
        let warning = format!("User state was saved, but RBAC refresh is pending: {error}");
        warn!("User '{user_id}': {warning}");
        result["warning"] = Value::String(warning);
    }
    result
}

// ─── User management handlers ──────────────────────────────────────────────

impl ControlPanelServer {
    // ── user.list ───────────────────────────────────────────────────────

    pub(crate) async fn handle_user_list(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let _principal = Self::require_rpc_principal(principal)?;
        let include_deleted = Self::param_bool(&req, "include_deleted").unwrap_or(false);
        // Directory enumeration (`list("users")`) checks the bare path
        // `/config/users`, which the admin rule `/config/users/*` does not
        // match. Use the service token here (control-panel is in the `kernel`
        // group and has full read access); individual per-user reads below
        // are unaffected.
        let runtime = get_buckyos_api_runtime()?;
        let client = runtime.get_system_config_client().await?;

        let user_ids = client
            .list("users")
            .await
            .map_err(|e| RPCErrors::ReasonError(format!("Failed to list users: {}", e)))?;

        let mut users: Vec<Value> = Vec::new();
        for uid in &user_ids {
            let settings_path = format!("users/{}/settings", uid);
            match client.get(&settings_path).await {
                Ok(val) => {
                    if let Ok(settings) = serde_json::from_str::<UserSettings>(&val.value) {
                        if !include_deleted && matches!(settings.state, UserState::Deleted) {
                            continue;
                        }
                        let mut info = settings.to_user_info();
                        let mut public_profile = None;
                        if let Ok(Some(profile)) = load_user_profile(&client, uid).await {
                            public_profile = Some(profile.to_public_profile());
                            if let Some(show_name) = profile.display_name.or(profile.name) {
                                info.show_name = show_name;
                            }
                        }
                        if let Ok(mut v) = serde_json::to_value(&info) {
                            if let Some(public_profile) = public_profile {
                                v["did"] = Value::String(public_profile.did.to_string());
                                if let Some(avatar) = public_profile.avatar {
                                    v["avatar"] = Value::String(avatar);
                                }
                            }
                            v["is_local"] = Value::Bool(settings.is_local);
                            if let (Value::Object(target), Value::Object(options)) =
                                (&mut v, settings_options_value(&settings))
                            {
                                target.extend(options);
                            }
                            users.push(v);
                        }
                    }
                }
                Err(_) => {
                    // user entry without settings – skip
                    continue;
                }
            }
        }

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "total": users.len(),
                "users": users,
            })),
            req.seq,
        ))
    }

    // ── user.get ────────────────────────────────────────────────────────

    pub(crate) async fn handle_user_get(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let target = resolve_target_user_id(&req, principal);

        let client = system_config_client_for_caller(&req).await?;

        let settings_path = format!("users/{}/settings", target);
        let settings_val = client
            .get(&settings_path)
            .await
            .map_err(|e| RPCErrors::ReasonError(format!("User '{}' not found: {}", target, e)))?;
        let settings: UserSettings = serde_json::from_str(&settings_val.value)
            .map_err(|e| RPCErrors::ReasonError(format!("Corrupted user settings: {}", e)))?;
        require_self_or_admin(principal, &target)?;

        // Build response – hide password; profile fields live in users/{user}/profile.
        let mut result = json!({
            "user_id": settings.user_id,
            "user_type": settings.user_type,
            "state": settings.state.clone(),
            "res_pool_id": settings.res_pool_id,
            "is_local": settings.is_local,
            "groups": settings.groups,
            "allow_password_change": settings.can_change_password(),
            "allow_contact_edit": settings.can_edit_contacts(),
        });

        let local_profile = load_user_profile(&client, &target).await?;
        if let Some(profile) = local_profile.as_ref() {
            result["local_profile"] = serde_json::to_value(profile).unwrap_or(json!(null));
            result["profile"] =
                serde_json::to_value(profile.to_public_profile()).unwrap_or(json!(null));
        } else {
            result["profile"] = json!({});
        }

        // Try to load the DID document (best-effort)
        let doc_path = format!("users/{}/doc", target);
        if let Ok(doc_val) = client.get(&doc_path).await {
            if let Ok(doc) = serde_json::from_str::<Value>(&doc_val.value) {
                result["profile"] = merge_profile_values(
                    local_profile.as_ref().map(public_profile_value),
                    profile_value_from_doc(&doc),
                );
                result["did_document"] = doc;
            }
        }

        Ok(RPCResponse::new(RPCResult::Success(result), req.seq))
    }

    // ── user.create ─────────────────────────────────────────────────────

    pub(crate) async fn handle_user_create(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_admin(principal)?;

        let user_id = Self::require_param_str(&req, "user_id")?;
        let user_id = user_id.trim().to_lowercase();
        validate_username(&user_id)?;

        // A DID of another Zone the account is bound to (UserType.md §3.1): that Zone signs it in
        // here, so a password is optional. The binding is written with the Control Panel identity.
        let bound_did = Self::param_str(&req, "bound_did").filter(|did| !did.trim().is_empty());
        if bound_did.is_some() {
            require_control_panel_admin(principal)?;
        }
        let password_hash = match Self::param_str(&req, "password_hash").filter(|h| !h.is_empty()) {
            Some(hash) => {
                validate_password_hash(&hash)?;
                Some(hash)
            }
            None if bound_did.is_some() => None,
            None => return Err(RPCErrors::ParseRequestError("Missing password_hash".to_string())),
        };

        let show_name = Self::param_str(&req, "show_name").unwrap_or_else(|| user_id.clone());
        let user_type = Self::param_str(&req, "user_type")
            .map(|s| parse_user_type(&s))
            .transpose()?
            .unwrap_or(UserType::User);
        let allow_password_change = Self::param_bool(&req, "allow_password_change");
        let allow_contact_edit = Self::param_bool(&req, "allow_contact_edit");

        if !matches!(user_type, UserType::User | UserType::Limited) {
            return Err(RPCErrors::ParseRequestError(
                "user.create supports the User and Limited types; promote to Admin with user.change_type".to_string(),
            ));
        }
        let groups = parse_system_groups(&req).await?;

        let kv = match bound_did {
            Some(_) => ZoneKv::connect().await?,
            None => ZoneKv::with_client(system_config_client_for_caller(&req).await?),
        };
        let bound_did = match bound_did {
            Some(raw) => Some(Self::resolve_bindable_did(&kv, &raw).await?),
            None => None,
        };
        let runtime = get_buckyos_api_runtime()?;
        require_user_not_deleted(&kv, &user_id).await?;
        crate::agent_mgr::ensure_name_available(&runtime.zone_id, &user_id).await?;

        // Build UserSettings
        let password_state = match password_hash {
            Some(_) => buckyos_api::PasswordState::Set,
            None => buckyos_api::PasswordState::Unset,
        };
        let new_settings = UserSettings {
            user_id: user_id.clone(),
            user_type,
            password: password_hash.unwrap_or_default(),
            state: UserState::Active,
            res_pool_id: "default".to_string(),
            is_local: true,
            allow_password_change,
            allow_contact_edit,
            groups,
            password_state,
        };
        let (mut tx, _) = new_account_actions(&new_settings, &show_name, &runtime.zone_id, true)?;
        if let Some(did) = &bound_did {
            let (binding, _) = did_binding_actions(
                &kv,
                did,
                &user_id,
                &principal.username,
                buckyos_get_unix_timestamp(),
            )
            .await?;
            tx.extend(binding);
        }
        kv.exec_tx(tx, None)
            .await
            .map_err(|e| RPCErrors::ReasonError(format!("Failed to create user: {}", e)))?;

        let refresh_result = after_account_created(&user_id, "user.create").await;

        info!("User '{}' created by '{}'", user_id, principal.username);

        let mut result = user_create_result(&user_id, &new_settings.user_type, refresh_result);
        if let Some(did) = bound_did {
            result["bound_did"] = Value::String(did.to_string());
        }
        Ok(RPCResponse::new(RPCResult::Success(result), req.seq))
    }

    /// A DID an administrator may bind: native, resolvable to its canonical Zone (whose devices
    /// will sign it in), and of another Zone than this one.
    async fn resolve_bindable_did(kv: &dyn AgentKv, raw: &str) -> Result<DID, RPCErrors> {
        use crate::federation::{NameServiceDirectory, ZoneDirectory};
        let settings = crate::sso_settings::load_sso_settings(kv).await?;
        let did = bindable_did(&settings, raw)?;
        let host = NameServiceDirectory.canonical_host(&did).await.map_err(|error| {
            RPCErrors::ReasonError(format!(
                "Cannot resolve the Zone of {}: {error}",
                did.to_string()
            ))
        })?;
        let own = Self::sso_zone_host(get_buckyos_api_runtime()?)?;
        if host.trim_end_matches('.').eq_ignore_ascii_case(own.trim_end_matches('.')) {
            return Err(RPCErrors::ParseRequestError(
                "This DID belongs to this Zone; bind a DID of another Zone".into(),
            ));
        }
        Ok(did)
    }

    // ── user.did_binding.* ──────────────────────────────────────────────

    /// `user.did_binding.add { user_id, did }`: bind a DID of another Zone to an existing account.
    pub(crate) async fn handle_user_did_binding_add(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_control_panel_admin(principal)?;
        let user_id = Self::require_param_str(&req, "user_id")?.trim().to_lowercase();
        validate_username(&user_id)?;
        let raw = Self::require_param_str(&req, "did")?;
        let kv = ZoneKv::connect().await?;
        let did = Self::resolve_bindable_did(&kv, &raw).await?;
        let record = bind_did_to_account(
            &kv,
            &did,
            &user_id,
            &principal.username,
            buckyos_get_unix_timestamp(),
        )
        .await?;
        info!("DID {} bound to '{user_id}' by '{}'", record.did, principal.username);
        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "ok": true, "binding": record })),
            req.seq,
        ))
    }

    /// `user.did_binding.remove { did }`: remove a binding made by `user.did_binding.add` or
    /// `user.create`; the account stays.
    pub(crate) async fn handle_user_did_binding_remove(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_control_panel_admin(principal)?;
        let raw = Self::require_param_str(&req, "did")?;
        let did = DID::from_str(raw.trim())
            .map_err(|e| RPCErrors::ParseRequestError(format!("invalid DID: {e}")))?;
        let kv = ZoneKv::connect().await?;
        let record = unbind_did(&kv, &did).await?;
        info!(
            "DID {} unbound from '{}' by '{}'",
            record.did, record.user_id, principal.username
        );
        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "ok": true, "binding": record })),
            req.seq,
        ))
    }

    /// `user.did_binding.list { user_id? }`: the bindings administrators made.
    pub(crate) async fn handle_user_did_binding_list(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        require_control_panel_admin(Self::require_rpc_principal(principal)?)?;
        let user_id = Self::param_str(&req, "user_id").map(|id| id.trim().to_lowercase());
        let kv = ZoneKv::connect().await?;
        let bindings = list_did_bindings(&kv, user_id.as_deref()).await?;
        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "bindings": bindings })),
            req.seq,
        ))
    }

    // ── user.update ─────────────────────────────────────────────────────

    pub(crate) async fn handle_user_update(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let target = resolve_target_user_id(&req, principal);
        require_self_or_admin(principal, &target)?;

        let client = system_config_client_for_caller(&req).await?;
        let _settings = load_user_settings(&client, &target).await?;
        let mut profile = load_user_profile(&client, &target)
            .await?
            .unwrap_or_else(|| profile_from_user_id(&target));

        // Apply updates
        if let Some(show_name) = Self::param_str(&req, "show_name") {
            profile.display_name = Some(show_name);
        }
        save_user_profile(&client, &target, &profile).await?;
        if let Err(error) = crate::agent_mgr::reload_msg_center().await {
            warn!("msg-center reload after updating {target} failed: {error}");
        }

        info!("User '{}' updated by '{}'", target, principal.username);

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "user_id": target,
            })),
            req.seq,
        ))
    }

    // ── user.update_contact ─────────────────────────────────────────────
    // Updates the user's system-level contact/binding profile data (DID, note, groups, tags, bindings).
    // NOTE: Full contact/friend management lives in MessageCenter.

    pub(crate) async fn handle_user_update_contact(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let target = resolve_target_user_id(&req, principal);
        require_self_or_admin(principal, &target)?;

        let client = system_config_client_for_caller(&req).await?;
        let _settings = load_user_settings(&client, &target).await?;
        let mut profile = load_user_profile(&client, &target)
            .await?
            .unwrap_or_else(|| profile_from_user_id(&target));
        let mut contact = profile_system_contact(&profile).unwrap_or_default();

        // Apply partial updates
        if let Some(did) = Self::param_str(&req, "did") {
            contact.did = Some(did);
        }
        if let Some(note) = Self::param_str(&req, "note") {
            contact.note = Some(note);
        }
        if req.params.get("groups").is_some() {
            return Err(RPCErrors::ParseRequestError(
                "groups was removed from contact settings; system user groups are managed by user_group.set_members".to_string(),
            ));
        }
        if let Some(tags) = req.params.get("tags") {
            if let Ok(t) = serde_json::from_value::<Vec<String>>(tags.clone()) {
                contact.tags = t;
            }
        }
        if let Some(bindings) = req.params.get("bindings") {
            if let Ok(b) = serde_json::from_value::<Vec<UserTunnelBinding>>(bindings.clone()) {
                contact.bindings = b;
            }
        }
        set_profile_system_contact(&mut profile, &contact)?;
        save_user_profile(&client, &target, &profile).await?;

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "user_id": target,
                "contact": serde_json::to_value(&contact).unwrap_or(json!(null)),
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_user_profile_get(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let target = resolve_target_user_id(&req, principal);
        require_self_or_admin(principal, &target)?;

        let client = system_config_client_for_caller(&req).await?;
        let settings = load_user_settings(&client, &target).await?;
        let local_profile = load_user_profile(&client, &target).await?;
        let mut did_profile = None;
        let doc_path = format!("users/{}/doc", target);
        if let Ok(doc_val) = client.get(&doc_path).await {
            if let Ok(doc) = serde_json::from_str::<Value>(&doc_val.value) {
                did_profile = profile_value_from_doc(&doc);
            }
        }

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "user_id": target,
                "profile": merge_profile_values(
                    local_profile.as_ref().map(public_profile_value),
                    did_profile.clone()
                ),
                "local_profile": local_profile,
                "did_profile": did_profile,
                "is_local": settings.is_local,
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_user_profile_set(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let target = resolve_target_user_id(&req, principal);
        require_self_or_admin(principal, &target)?;

        let scope = Self::param_str(&req, "scope").unwrap_or_else(|| "local".to_string());
        if scope != "local" {
            return Err(RPCErrors::ReasonError(
                "Only local profile updates are supported by control_panel".to_string(),
            ));
        }

        let client = system_config_client_for_caller(&req).await?;
        let _settings = load_user_settings(&client, &target).await?;
        let fallback_profile = match load_user_profile(&client, &target).await? {
            Some(profile) => profile,
            None => profile_from_user_id(&target),
        };
        let fallback_did = fallback_profile.did.clone();
        let previous_avatar = fallback_profile.avatar.clone();
        let mut profile = if let Some(value) = req.params.get("profile") {
            parse_user_profile_payload(value, &fallback_did)?
        } else {
            fallback_profile
        };
        if profile.avatar != previous_avatar {
            if let Some(avatar) = profile.avatar.as_deref() {
                validate_image_data_url("avatar", avatar, MAX_AVATAR_PX)?;
            }
        }

        apply_profile_text_patch(&mut profile, &req)?;
        if let Some(tags) = req.params.get("tags") {
            profile.tags = serde_json::from_value(tags.clone()).map_err(|e| {
                RPCErrors::ParseRequestError(format!("Invalid profile tags payload: {}", e))
            })?;
        }
        if let Some(extra) = req.params.get("extra") {
            profile.extra = serde_json::from_value(extra.clone()).map_err(|e| {
                RPCErrors::ParseRequestError(format!("Invalid profile extra payload: {}", e))
            })?;
        }
        if let Some(private_extra) = req.params.get("private_extra") {
            profile.private_extra = serde_json::from_value(private_extra.clone()).map_err(|e| {
                RPCErrors::ParseRequestError(format!("Invalid private_extra payload: {}", e))
            })?;
        }

        save_user_profile(&client, &target, &profile).await?;
        if let Err(error) = crate::agent_mgr::reload_msg_center().await {
            warn!("msg-center reload after profile update of {target} failed: {error}");
        }

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "user_id": target,
                "profile": profile,
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_user_set_msg_tunnel(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let target = resolve_target_user_id(&req, principal);
        require_self_or_admin(principal, &target)?;

        let platform = Self::require_param_str(&req, "platform")?;
        let mut account_id = Self::require_param_str(&req, "account_id")?;
        if platform == "telegram" {
            account_id = crate::agent_mgr::bare_telegram_account(&account_id).to_string();
        }
        if account_id.trim().is_empty() {
            return Err(RPCErrors::ParseRequestError(
                "account_id cannot be empty".to_string(),
            ));
        }
        let display_id = Self::param_str(&req, "display_id");
        let tunnel_instance_id = Self::param_str(&req, "tunnel_instance_id");
        let status = Self::param_str(&req, "status");
        let last_sync_at = Self::param_u64(&req, "last_sync_at");
        let meta: HashMap<String, String> = req
            .params
            .get("meta")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();

        let client = system_config_client_for_caller(&req).await?;
        let _settings = load_user_settings(&client, &target).await?;
        let mut profile = load_user_profile(&client, &target)
            .await?
            .unwrap_or_else(|| profile_from_user_id(&target));
        let mut contact =
            profile_system_contact(&profile).unwrap_or_else(|| default_contact_settings(None));

        let binding = UserTunnelBinding {
            platform: platform.clone(),
            account_id,
            display_id,
            tunnel_instance_id,
            status,
            last_sync_at,
            meta,
        };
        if let Some(pos) = contact
            .bindings
            .iter()
            .position(|binding| binding.platform == platform)
        {
            contact.bindings[pos] = binding;
        } else {
            contact.bindings.push(binding);
        }
        set_profile_system_contact(&mut profile, &contact)?;
        save_user_profile(&client, &target, &profile).await?;
        if let Err(error) = crate::agent_mgr::reload_msg_center().await {
            warn!("msg-center reload after binding {platform} for {target} failed: {error}");
        }

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "user_id": target,
                "platform": platform,
                "total_bindings": contact.bindings.len(),
                "contact": contact,
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_user_remove_msg_tunnel(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let target = resolve_target_user_id(&req, principal);
        require_self_or_admin(principal, &target)?;
        let platform = Self::require_param_str(&req, "platform")?;

        let client = system_config_client_for_caller(&req).await?;
        let _settings = load_user_settings(&client, &target).await?;
        let mut profile = load_user_profile(&client, &target)
            .await?
            .unwrap_or_else(|| profile_from_user_id(&target));
        let mut contact = profile_system_contact(&profile)
            .ok_or_else(|| RPCErrors::ReasonError("No user contact settings found".to_string()))?;
        let before = contact.bindings.len();
        contact
            .bindings
            .retain(|binding| binding.platform != platform);
        if before == contact.bindings.len() {
            return Err(RPCErrors::ReasonError(format!(
                "No binding for platform '{}' found on user '{}'",
                platform, target
            )));
        }
        set_profile_system_contact(&mut profile, &contact)?;
        save_user_profile(&client, &target, &profile).await?;

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "user_id": target,
                "platform": platform,
                "remaining_bindings": contact.bindings.len(),
                "contact": contact,
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_user_invite_create(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let kv = ZoneKv::connect().await?;
        let delegated = matches!(
            principal.principal_kind,
            buckyos_api::TokenPrincipalKind::System | buckyos_api::TokenPrincipalKind::Device
        ) && matches!(
            buckyos_api::AuthTarget::from_canonical_key(&principal.authenticated_app_id),
            Ok(buckyos_api::AuthTarget::System { .. })
        );
        let issuer = if delegated {
            let granted = kv
                .get("services/control_panel/system_invite_issuers")
                .await?
                .map(|(raw, _)| serde_json::from_str::<Vec<String>>(&raw))
                .transpose()
                .map_err(|e| RPCErrors::ReasonError(format!("system_invite_issuers: {e}")))?
                .unwrap_or_default();
            if !granted.contains(&principal.authenticated_app_id) || principal.session.is_sudo {
                return Err(RPCErrors::NoPermission(
                    "Service may not grant Zone login".into(),
                ));
            }
            principal.authenticated_app_id.clone()
        } else {
            require_control_panel_admin(principal)?;
            principal.username.clone()
        };
        let invite_id =
            Self::param_str(&req, "invite_id").unwrap_or_else(|| Uuid::new_v4().to_string());
        let invite_path = invite_key(&invite_id)?;
        let target_user_id = Self::param_str(&req, "user_id").map(|id| id.trim().to_lowercase());
        if let Some(id) = &target_user_id {
            validate_username(id)?;
        }
        let bind_existing = Self::param_bool(&req, "bind_existing").unwrap_or(false);
        let raw_did = Self::param_str(&req, "target_did");
        let raw_email = Self::param_str(&req, "google_email");
        let runtime = get_buckyos_api_runtime()?;
        let (target_did, oauth_email) = match (raw_did, raw_email) {
            (Some(did), None) if !bind_existing => {
                let settings = crate::sso_settings::load_sso_settings(&kv).await?;
                if did.contains('*')
                    || buckyos_api::external_source_for_did(&settings, &did).is_some()
                {
                    return Err(RPCErrors::ParseRequestError(
                        "Invite the native account DID or select Google email".into(),
                    ));
                }
                let parsed = DID::from_str(&did)
                    .map_err(|e| RPCErrors::ParseRequestError(format!("invalid DID: {e}")))?;
                use crate::federation::{NameServiceDirectory, ZoneDirectory};
                NameServiceDirectory.canonical_host(&parsed).await?;
                (Some(parsed.to_string()), None)
            }
            (None, Some(raw)) if target_user_id.is_some() && !(delegated && bind_existing) => {
                let (email, label) = buckyos_api::oauth_account_label(true, &raw)
                    .map_err(RPCErrors::ParseRequestError)?;
                let external = format!("did:web:{label}.google.com");
                if crate::oauth::resolve_email(&kv, "google", &email).await? != external {
                    return Err(RPCErrors::ReasonError(
                        "Google credential already bound to a local account".into(),
                    ));
                }
                (Some(external), Some(email))
            }
            _ => {
                return Err(RPCErrors::ParseRequestError(
                    "Select a recipient DID or a Google email and local username".into(),
                ))
            }
        };
        let show_name = Self::param_str(&req, "show_name");
        let default_user_type = invite_user_type(Self::param_str(&req, "user_type").as_deref())?;
        if oauth_email.is_some() && default_user_type != UserType::User {
            return Err(RPCErrors::ParseRequestError(
                "Google enrollment requires an ordinary account".into(),
            ));
        }
        let now = buckyos_get_unix_timestamp();
        let expires_at = Self::param_u64(&req, "expires_at")
            .or_else(|| Self::param_u64(&req, "ttl_secs").map(|ttl| now.saturating_add(ttl)));
        let groups = parse_system_groups(&req).await?;
        if req.params.get("app_ids").is_some() {
            return Err(RPCErrors::ParseRequestError(
                "app_ids was removed; App access is managed by apps.availability.set".to_string(),
            ));
        }

        let invite = UserInviteRecord {
            invite_id: invite_id.clone(),
            created_by: issuer,
            created_at: now,
            expires_at,
            state: "pending".to_string(),
            target_user_id: target_user_id.clone(),
            target_did: target_did.clone(),
            show_name: show_name.clone(),
            default_user_type,
            groups: groups.clone(),
            oauth_email,
            bind_existing,
            accepted_at: None,
            accepted_user_id: None,
        };

        let invite_json = serde_json::to_string(&invite)
            .map_err(|e| RPCErrors::ReasonError(format!("Serialize error: {}", e)))?;

        let mut tx = HashMap::new();
        tx.insert(invite_path.clone(), KVAction::Create(invite_json));
        if bind_existing {
            let user = target_user_id
                .as_deref()
                .ok_or_else(|| RPCErrors::ParseRequestError("Missing user_id".into()))?;
            let (raw, _) = kv
                .get(&format!("users/{user}/settings"))
                .await?
                .ok_or_else(|| RPCErrors::ReasonError("Account not found".into()))?;
            let settings: UserSettings =
                serde_json::from_str(&raw).map_err(|e| RPCErrors::ReasonError(e.to_string()))?;
            if !settings.is_active()
                || !matches!(settings.user_type, UserType::User | UserType::Admin)
            {
                return Err(RPCErrors::NoPermission(
                    "Binding requires an active ordinary account".into(),
                ));
            }
        } else if let Some(user_id) = target_user_id.as_ref() {
            crate::agent_mgr::ensure_name_available(&runtime.zone_id, user_id).await?;
            let settings_path = format!("users/{user_id}/settings");
            let pending_settings = UserSettings {
                user_id: user_id.clone(),
                user_type: default_user_type,
                password: String::new(),
                state: UserState::Pending,
                res_pool_id: "default".to_string(),
                is_local: false,
                allow_password_change: None,
                allow_contact_edit: None,
                groups: groups.clone(),
                password_state: buckyos_api::PasswordState::Unset,
            };
            let settings_json = serde_json::to_string(&pending_settings)
                .map_err(|e| RPCErrors::ReasonError(format!("Serialize error: {}", e)))?;
            tx.insert(settings_path, KVAction::Create(settings_json));

            let profile_did = target_did
                .as_deref()
                .map(DID::from_str)
                .transpose()
                .map_err(|e| RPCErrors::ParseRequestError(format!("Invalid target_did: {}", e)))?
                .unwrap_or_else(|| DID::new("bns", user_id));
            let mut profile = UserPrivateProfile::from(public_profile_from_parts(
                profile_did,
                Some(user_id.clone()),
                Some(show_name.clone().unwrap_or_else(|| user_id.clone())),
                None,
                None,
                HashMap::new(),
            ));
            let contact = default_contact_settings(target_did.clone());
            set_profile_system_contact(&mut profile, &contact)?;
            let profile_json = serde_json::to_string(&profile)
                .map_err(|e| RPCErrors::ReasonError(format!("Serialize error: {}", e)))?;
            tx.insert(
                format!("users/{}/profile", user_id),
                KVAction::Create(profile_json),
            );
        }

        kv.exec_tx(tx, None)
            .await
            .map_err(|e| RPCErrors::ReasonError(format!("Failed to create invite: {}", e)))?;

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "invite": invite,
                "invite_url": format!("{}/users/invite/{}", Self::zone_root_origin(&req,&Self::sso_zone_host(runtime)?), invite_id),
            })),
            req.seq,
        ))
    }

    /// Administrator directory derived from invitation and acceptance authorities.
    pub(crate) async fn handle_user_invite_directory(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        use crate::exclusive_invite::get_json;
        use buckyos_api::{
            ResourceShare, ResourceShareAcceptance, ShareAudience, RESOURCE_SHARES_PREFIX,
            RESOURCE_SHARE_ACCEPTANCES_PREFIX,
        };
        use std::collections::BTreeMap;
        require_control_panel_admin(Self::require_rpc_principal(principal)?)?;
        let kv = ZoneKv::connect().await?;
        let mut sources: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut emails: HashMap<String, String> = HashMap::new();
        let mut accounts: HashMap<String, String> = HashMap::new();
        for id in kv.list(RESOURCE_SHARES_PREFIX).await? {
            let Some((share, _)) =
                get_json::<ResourceShare>(&kv, &buckyos_api::resource_share_key(&id)).await?
            else {
                continue;
            };
            let source = json!({"invite_id":id,"target":share.target.canonical_key(),"issuer":share.sharer,"title":share.title,"expires_at":share.expires_at});
            if let ShareAudience::Directed { did } = &share.audience {
                sources.entry(did.clone()).or_default().push(source.clone());
                if let Some((recipient, _)) = get_json::<Value>(
                    &kv,
                    &format!("services/control_panel/resource_share_recipients/{id}"),
                )
                .await?
                {
                    if let Some(email) = recipient.get("email").and_then(Value::as_str) {
                        emails.insert(did.clone(), email.into());
                    }
                }
            }
            let prefix = format!("{RESOURCE_SHARE_ACCEPTANCES_PREFIX}/{id}");
            for key in kv.list(&prefix).await? {
                if let Some((accepted, _)) =
                    get_json::<ResourceShareAcceptance>(&kv, &format!("{prefix}/{key}")).await?
                {
                    let records = sources.entry(accepted.did).or_default();
                    if let Some(existing) = records.iter_mut().find(|item| item["invite_id"] == id)
                    {
                        existing["accepted_at"] = json!(accepted.accepted_at);
                    } else {
                        let mut record = source.clone();
                        record["accepted_at"] = json!(accepted.accepted_at);
                        records.push(record);
                    }
                }
            }
        }
        for id in kv.list(USER_INVITE_PREFIX).await? {
            let Some((invite, _)) = get_json::<UserInviteRecord>(&kv, &invite_key(&id)?).await?
            else {
                continue;
            };
            if let Some(did) = invite.target_did {
                if let Some(user) = invite.accepted_user_id.or(invite.target_user_id) {
                    accounts.insert(did.clone(), user);
                }
                if let Some(email) = invite.oauth_email {
                    emails.insert(did.clone(), email);
                }
                sources.entry(did).or_default().push(json!({"invite_id":id,"target":"system:control-panel","title":"Zone login","issuer":invite.created_by,"state":invite.state,"expires_at":invite.expires_at}));
            }
        }
        let prefix = "services/control_panel/oauth/subjects";
        for key in kv.list(prefix).await? {
            if let Some((subject, _)) =
                get_json::<crate::oauth::OAuthSubject>(&kv, &format!("{prefix}/{key}")).await?
            {
                emails.insert(subject.did, subject.email);
            }
        }
        for user in kv.list("users").await? {
            let key = format!("users/{user}/doc");
            if let Some((raw, _)) = kv.get(&key).await? {
                accounts.insert(
                    buckyos_api::user_did_from_doc_value(&key, &raw)?.to_string(),
                    user,
                );
            }
        }
        let mut result = Vec::new();
        for (did, sources) in sources {
            let user = accounts.get(&did);
            let account_state = match user {
                Some(id) => get_json::<UserSettings>(&kv, &format!("users/{id}/settings"))
                    .await?
                    .map(|(s, _)| s.state),
                None => None,
            };
            let account_did = match user {
                Some(id) => {
                    let key = format!("users/{id}/doc");
                    kv.get(&key)
                        .await?
                        .map(|(raw, _)| buckyos_api::user_did_from_doc_value(&key, &raw))
                        .transpose()?
                        .map(|did| did.to_string())
                }
                None => None,
            };
            result.push(json!({"did":did,"email":emails.get(&did),"user_id":user,"account_did":account_did,"account_state":account_state,"sources":sources}));
        }
        Ok(RPCResponse::new(
            RPCResult::Success(json!({"users":result})),
            req.seq,
        ))
    }

    pub(crate) async fn handle_user_invite_get(
        &self,
        req: RPCRequest,
        _principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let invite_id = Self::require_param_str(&req, "invite_id")?;
        let runtime = get_buckyos_api_runtime()?;
        let client = runtime.get_system_config_client().await?;
        let invite_path = invite_key(&invite_id)?;
        let invite_val = client.get(&invite_path).await.map_err(|e| {
            RPCErrors::ReasonError(format!("Invite '{}' not found: {}", invite_id, e))
        })?;
        let mut invite: UserInviteRecord = serde_json::from_str(&invite_val.value)
            .map_err(|e| RPCErrors::ReasonError(format!("Corrupted invite: {}", e)))?;
        let now = buckyos_get_unix_timestamp();
        let expired = invite.expires_at.map(|exp| exp <= now).unwrap_or(false);

        let oauth = invite.oauth_email.take().is_some();
        let enabled = if oauth {
            crate::sso_settings::load_sso_settings(&ZoneKv::connect().await?)
                .await?
                .oauth_sources
                .iter()
                .any(|s| s.id == "google" && s.enabled)
        } else {
            true
        };
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "invite": invite,
                "expired": expired,
                "oauth_source": oauth.then_some("google"),
                "source_enabled": enabled,
                "verified_did": self.native_invite_identity(&req,"user_invite",&invite_id).await,
                "zone_did": runtime.zone_id.to_string(),
                "zone_host": runtime.zone_id.to_host_name(),
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_user_invite_accept(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let invite_id = Self::require_param_str(&req, "invite_id")?;
        let runtime = get_buckyos_api_runtime()?;
        let kv = ZoneKv::connect().await?;
        let (record, _) = pending_invitation(&kv, &invite_id, buckyos_get_unix_timestamp()).await?;
        let target = record
            .target_did
            .filter(|_| record.oauth_email.is_none())
            .ok_or_else(|| {
                RPCErrors::NoPermission(
                    "This invite requires its configured identity provider".into(),
                )
            })?;
        let did = DID::from_str(&target)
            .map_err(|e| RPCErrors::ReasonError(format!("invalid invited DID: {e}")))?;
        if principal.is_some() {
            require_invite_owner_session(principal, &did)?;
        } else if self
            .native_invite_identity(&req, "user_invite", &invite_id)
            .await
            .as_deref()
            != Some(&target)
        {
            return Err(RPCErrors::InvalidToken(
                "Verify the invited DID before accepting".into(),
            ));
        }
        require_unmapped_native_did(&kv, &did).await?;
        let owner_config = verified_owner_document(&did).await?;
        if !owner_is_bound_to_zone(&owner_config, &runtime.zone_id) {
            return Err(RPCErrors::ReasonError(format!(
                "OwnerDocument '{}' is not bound to zone '{}'",
                owner_config.id.to_string(),
                runtime.zone_id.to_string()
            )));
        }

        let password_hash = Self::param_str(&req, "password_hash").unwrap_or_default();
        let (user_id, invite) = accept_user_invitation(
            &kv,
            &invite_id,
            &owner_config,
            &runtime.zone_id,
            &password_hash,
            buckyos_get_unix_timestamp(),
        )
        .await?;

        refresh_rbac_by_scheduler("user.invite_accept").await?;
        if let Err(error) = crate::agent_mgr::reload_msg_center().await {
            warn!("msg-center reload after invite accept of {user_id} failed: {error}");
        }

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "user_id": user_id,
                "state": "active",
                "invite": invite,
            })),
            req.seq,
        ))
    }

    // ── user.delete ─────────────────────────────────────────────────────

    pub(crate) async fn handle_user_delete(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_admin(principal)?;

        let target = Self::require_param_str(&req, "user_id")?;
        let target = target.trim().to_lowercase();
        let kv = ZoneKv::with_client(system_config_client_for_caller(&req).await?);
        let state = save_user_state(&kv, principal, &target, UserState::Deleted).await?;
        let refresh_result = refresh_rbac_by_scheduler("user.delete").await;

        info!(
            "User '{}' marked as deleted by '{}'",
            target, principal.username
        );

        Ok(RPCResponse::new(
            RPCResult::Success(user_state_result(&target, &state, refresh_result)),
            req.seq,
        ))
    }

    // ── user.change_password ────────────────────────────────────────────

    pub(crate) async fn handle_user_change_password(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let target = resolve_target_user_id(&req, principal);
        let new_password_hash = Self::require_param_str(&req, "new_password_hash")?;
        validate_password_hash(&new_password_hash)?;

        // Checked here, written with the service identity: accounts have no
        // system-config write right on their own settings.
        let kv = ZoneKv::connect().await?;
        let settings_path = format!("users/{}/settings", target);
        let (raw, version) = kv
            .get(&settings_path)
            .await?
            .ok_or_else(|| RPCErrors::ReasonError(format!("User '{}' not found", target)))?;
        let mut settings: UserSettings = serde_json::from_str(&raw)
            .map_err(|e| RPCErrors::ReasonError(format!("Corrupted user settings: {}", e)))?;
        password_change_allowed(principal, &target, &settings)?;

        let first_password = !settings.password_state.is_set();
        settings.password = new_password_hash;
        settings.password_state = PasswordState::Set;
        let mut tx =
            HashMap::from([(settings_path.clone(), KVAction::Update(to_json(&settings)?))]);
        if first_password {
            tx.extend(
                crate::exclusive_invite::consume_invite_actions(
                    &kv,
                    &target,
                    buckyos_get_unix_timestamp(),
                )
                .await?,
            );
        }
        kv.exec_tx(tx, Some((settings_path, version)))
            .await
            .map_err(|e| RPCErrors::ReasonError(format!("Failed to change password: {}", e)))?;
        if first_password {
            crate::exclusive_invite::revoke_invite_families(&target, None).await;
        }

        info!(
            "Password changed for user '{}' by '{}'",
            target, principal.username
        );

        Ok(RPCResponse::new(
            RPCResult::Success(json!({ "ok": true, "user_id": target })),
            req.seq,
        ))
    }

    // ── user.change_state ───────────────────────────────────────────────

    pub(crate) async fn handle_user_change_state(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_admin(principal)?;

        let target = Self::require_param_str(&req, "user_id")?;
        let target = target.trim().to_lowercase();
        let state_str = Self::require_param_str(&req, "state")?;
        let new_state = parse_user_state(&state_str)?;
        let kv = ZoneKv::with_client(system_config_client_for_caller(&req).await?);
        let state = save_user_state(&kv, principal, &target, new_state).await?;
        let refresh_result = refresh_rbac_by_scheduler("user.change_state").await;

        info!(
            "User '{}' state changed to '{}' by '{}'",
            target, state_str, principal.username
        );

        Ok(RPCResponse::new(
            RPCResult::Success(user_state_result(&target, &state, refresh_result)),
            req.seq,
        ))
    }

    // ── user.change_type ────────────────────────────────────────────────

    pub(crate) async fn handle_user_change_type(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_admin(principal)?;

        let target = Self::require_param_str(&req, "user_id")?;
        let type_str = Self::require_param_str(&req, "user_type")?;
        let new_type = parse_user_type(&type_str)?;

        let client = system_config_client_for_caller(&req).await?;

        let settings_path = format!("users/{}/settings", target);
        let settings_val = client
            .get(&settings_path)
            .await
            .map_err(|e| RPCErrors::ReasonError(format!("User '{}' not found: {}", target, e)))?;
        let mut settings: UserSettings = serde_json::from_str(&settings_val.value)
            .map_err(|e| RPCErrors::ReasonError(format!("Corrupted user settings: {}", e)))?;

        if matches!(settings.user_type, UserType::Root) {
            return Err(RPCErrors::ReasonError(
                "Cannot change root user type".to_string(),
            ));
        }

        settings.user_type = new_type;
        let updated_json = serde_json::to_string(&settings)
            .map_err(|e| RPCErrors::ReasonError(format!("Serialize error: {}", e)))?;
        client
            .set(&settings_path, &updated_json)
            .await
            .map_err(|e| RPCErrors::ReasonError(format!("Failed to change type: {}", e)))?;

        refresh_rbac_by_scheduler("user.change_type").await?;
        if let Err(error) = crate::agent_mgr::reload_msg_center().await {
            warn!("msg-center reload after changing the type of {target} failed: {error}");
        }

        info!(
            "User '{}' type changed to '{}' by '{}'",
            target, type_str, principal.username
        );

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "user_id": target,
                "user_type": new_type,
            })),
            req.seq,
        ))
    }

    // ── user.set_account_options ───────────────────────────────────────
    // Per-user overrides of the UserType defaults; `null` returns to the default.

    pub(crate) async fn handle_user_set_account_options(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_admin(principal)?;
        let target = Self::require_param_str(&req, "user_id")?;
        let option = |key: &str| -> Result<Option<Option<bool>>, RPCErrors> {
            match req.params.get(key) {
                None => Ok(None),
                Some(Value::Null) => Ok(Some(None)),
                Some(Value::Bool(value)) => Ok(Some(Some(*value))),
                Some(_) => Err(RPCErrors::ParseRequestError(format!(
                    "{key} must be a boolean or null"
                ))),
            }
        };
        let allow_password_change = option("allow_password_change")?;
        let allow_contact_edit = option("allow_contact_edit")?;

        let client = system_config_client_for_caller(&req).await?;
        let settings_path = format!("users/{}/settings", target);
        let mut settings = load_user_settings(&client, &target).await?;
        if matches!(settings.user_type, UserType::Root) {
            return Err(RPCErrors::ReasonError(
                "Cannot change root account options".to_string(),
            ));
        }
        if let Some(value) = allow_password_change {
            settings.allow_password_change = value;
        }
        if let Some(value) = allow_contact_edit {
            settings.allow_contact_edit = value;
        }
        let updated_json = serde_json::to_string(&settings)
            .map_err(|e| RPCErrors::ReasonError(format!("Serialize error: {}", e)))?;
        client
            .set(&settings_path, &updated_json)
            .await
            .map_err(|e| RPCErrors::ReasonError(format!("Failed to save options: {}", e)))?;
        if allow_contact_edit.is_some() {
            if let Err(error) = crate::agent_mgr::reload_msg_center().await {
                warn!("msg-center reload after options of {target} failed: {error}");
            }
        }
        info!(
            "User '{}' account options changed by '{}'",
            target, principal.username
        );

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "ok": true,
                "user_id": target,
                "allow_password_change": settings.can_change_password(),
                "allow_contact_edit": settings.can_edit_contacts(),
            })),
            req.seq,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_data_url::png_data_url;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    #[derive(Default)]
    struct InviteKv {
        data: Mutex<HashMap<String, (String, u64)>>,
        failed_read: Option<String>,
        before_commit: Mutex<Option<(String, String)>>,
        guard: Mutex<Option<(String, u64)>>,
        tx_calls: AtomicUsize,
    }

    impl InviteKv {
        fn put<T: Serialize>(&self, key: &str, value: &T) {
            self.data
                .lock()
                .unwrap()
                .insert(key.to_string(), (to_json(value).unwrap(), 1));
        }

        fn snapshot(&self) -> HashMap<String, (String, u64)> {
            self.data.lock().unwrap().clone()
        }

        fn read<T: serde::de::DeserializeOwned>(&self, key: &str) -> T {
            serde_json::from_str(&self.data.lock().unwrap()[key].0).unwrap()
        }
    }

    #[async_trait::async_trait]
    impl AgentKv for InviteKv {
        async fn get(&self, key: &str) -> Result<Option<(String, u64)>, RPCErrors> {
            if self.failed_read.as_deref() == Some(key) {
                return Err(RPCErrors::ReasonError("read unavailable".to_string()));
            }
            Ok(self.data.lock().unwrap().get(key).cloned())
        }

        /// Direct children of `key`, as system-config lists them.
        async fn list(&self, key: &str) -> Result<Vec<String>, RPCErrors> {
            let prefix = format!("{}/", key.trim_end_matches('/'));
            let mut names: Vec<String> = self
                .data
                .lock()
                .unwrap()
                .keys()
                .filter_map(|key| key.strip_prefix(&prefix))
                .filter_map(|rest| rest.split('/').next())
                .map(str::to_string)
                .collect();
            names.sort();
            names.dedup();
            Ok(names)
        }

        async fn exec_tx(
            &self,
            actions: HashMap<String, KVAction>,
            main_key: Option<(String, u64)>,
        ) -> Result<(), RPCErrors> {
            self.tx_calls.fetch_add(1, Ordering::SeqCst);
            *self.guard.lock().unwrap() = main_key.clone();
            let mut data = self.data.lock().unwrap();
            if let Some((key, value)) = self.before_commit.lock().unwrap().take() {
                let version = data.get(&key).map_or(0, |(_, version)| *version) + 1;
                data.insert(key, (value, version));
            }
            if let Some((key, expected)) = main_key {
                if data.get(&key).map_or(0, |(_, version)| *version) != expected {
                    return Err(RPCErrors::ReasonError("revision mismatch".to_string()));
                }
            }
            for (key, action) in &actions {
                if matches!(action, KVAction::Create(_)) && data.contains_key(key) {
                    return Err(RPCErrors::ReasonError(format!("{key} exists")));
                }
            }
            for (key, action) in actions {
                let version = data.get(&key).map_or(0, |(_, version)| *version) + 1;
                match action {
                    KVAction::Create(value) | KVAction::Update(value) => {
                        data.insert(key, (value, version));
                    }
                    KVAction::Remove => {
                        data.remove(&key);
                    }
                    _ => unreachable!(),
                }
            }
            Ok(())
        }
    }

    fn invitation_fixture() -> (UserInviteRecord, OwnerDocument) {
        let owner = generated_owner_config("alice", "Alice", &DID::new("bns", "home"), false)
            .unwrap()
            .0;
        let invite = UserInviteRecord {
            invite_id: "invite-alice".to_string(),
            created_by: "admin".to_string(),
            created_at: 1,
            expires_at: Some(100),
            state: "pending".to_string(),
            target_user_id: None,
            target_did: Some(owner.id.to_string()),
            show_name: Some("Invited Alice".to_string()),
            oauth_email: None,
            bind_existing: false,
            default_user_type: UserType::User,
            groups: vec!["family".to_string()],
            accepted_at: None,
            accepted_user_id: None,
        };
        (invite, owner)
    }

    #[tokio::test]
    async fn google_enrollment_binds_only_the_confirmed_recipient_and_activates_canonical_account()
    {
        let kv = InviteKv::default();
        let (mut invite, _) = invitation_fixture();
        let identity = crate::oauth::VerifiedOAuth {
            source_id: "google".into(),
            issuer: "https://accounts.google.com".into(),
            sub: "stable-alice".into(),
            email: "alice@gmail.com".into(),
            label: "alice".into(),
            did: "did:web:alice.google.com".into(),
            webhost: "google.com".into(),
        };
        invite.target_did = Some(identity.did.clone());
        invite.target_user_id = Some("alice".into());
        invite.oauth_email = Some(identity.email.clone());
        let reservation = |user: &str| {
            let mut settings = account(UserType::User, None, PasswordState::Unset);
            settings.user_id = user.into();
            settings.state = UserState::Pending;
            kv.put(&format!("users/{user}/settings"), &settings);
            kv.put(
                &format!("users/{user}/profile"),
                &profile_from_user_id(user),
            );
        };
        let path = invite_key(&invite.invite_id).unwrap();
        kv.put(&path, &invite);
        reservation("alice");
        let before = kv.snapshot();
        let zone = DID::new("web", "example.com");
        let wrong = crate::oauth::VerifiedOAuth {
            email: "another@gmail.com".into(),
            ..identity.clone()
        };
        assert!(
            activate_oauth_invite(&kv, &invite.invite_id, &wrong, &zone, 50)
                .await
                .is_err()
        );
        assert_eq!(kv.snapshot(), before);
        assert_eq!(
            activate_oauth_invite(&kv, &invite.invite_id, &identity, &zone, 50)
                .await
                .unwrap(),
            "alice"
        );
        let user: OwnerDocument = kv.read("users/alice/doc");
        assert_eq!(user.id.to_string(), "did:web:alice.example.com");
        assert_eq!(buckyos_api::owner_canonical_zone(&user), zone);
        assert_eq!(
            crate::oauth::bound_account_did(&kv, &identity.did)
                .await
                .unwrap(),
            Some(user.id.to_string())
        );
        assert!(
            activate_oauth_invite(&kv, &invite.invite_id, &identity, &zone, 50)
                .await
                .is_err()
        );
        invite.invite_id = "another".into();
        invite.target_user_id = Some("second".into());
        kv.put(&invite_key(&invite.invite_id).unwrap(), &invite);
        reservation("second");
        let before = kv.snapshot();
        assert!(
            activate_oauth_invite(&kv, &invite.invite_id, &identity, &zone, 50)
                .await
                .is_err()
        );
        assert_eq!(kv.snapshot(), before);
    }

    #[tokio::test]
    async fn acceptance_does_not_reactivate_a_concurrently_suspended_reservation() {
        let (mut invite, owner) = invitation_fixture();
        let mut settings = account(UserType::User, None, PasswordState::Unset);
        settings.user_id = "alice".into();
        settings.state = UserState::Suspended("blocked".into());
        let kv = InviteKv {
            before_commit: Mutex::new(Some((
                "users/alice/settings".into(),
                to_json(&settings).unwrap(),
            ))),
            ..Default::default()
        };
        invite.target_user_id = Some("alice".into());
        kv.put(&invite_key(&invite.invite_id).unwrap(), &invite);
        settings.state = UserState::Pending;
        kv.put("users/alice/settings", &settings);
        assert!(accept_user_invitation(
            &kv,
            &invite.invite_id,
            &owner,
            &DID::new("web", "example.com"),
            "",
            50
        )
        .await
        .is_err());
        assert!(matches!(
            kv.read::<UserSettings>("users/alice/settings").state,
            UserState::Suspended(_)
        ));
        assert_eq!(
            kv.read::<UserInviteRecord>(&invite_key(&invite.invite_id).unwrap())
                .state,
            "pending"
        );
    }

    #[tokio::test]
    async fn invite_accept_creates_all_records_and_consumes_invite_in_one_cas() {
        let (invite, owner) = invitation_fixture();
        let kv = InviteKv::default();
        let path = format!("{USER_INVITE_PREFIX}/{}", invite.invite_id);
        kv.put(&path, &invite);
        let password = STANDARD.encode([7u8; 32]);
        let (user_id, accepted) = accept_user_invitation(
            &kv,
            &invite.invite_id,
            &owner,
            &DID::new("web", "a.example"),
            &password,
            50,
        )
        .await
        .unwrap();

        assert_eq!(user_id, "alice");
        assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 1);
        assert_eq!(*kv.guard.lock().unwrap(), Some((path.clone(), 1)));
        assert_eq!(kv.snapshot().len(), 7);
        let settings: UserSettings = kv.read("users/alice/settings");
        assert!(matches!(settings.state, UserState::Active));
        assert_eq!(settings.password, password);
        assert!(settings.password_state.is_set());
        assert!(settings.is_local);
        assert_eq!(settings.groups, invite.groups);
        let document: OwnerDocument = kv.read("users/alice/doc");
        assert_eq!(document.id.to_string(), "did:web:alice.a.example");
        assert_eq!(
            buckyos_api::owner_canonical_zone(&document),
            DID::new("web", "a.example")
        );
        let profile: UserPrivateProfile = kv.read("users/alice/profile");
        assert_eq!(profile.did, document.id);
        assert_eq!(profile.display_name.as_deref(), Some("Invited Alice"));
        assert_eq!(accepted.state, "accepted");
        assert_eq!(accepted.accepted_at, Some(50));
        let saved: UserInviteRecord = kv.read(&path);
        assert_eq!(saved.accepted_user_id.as_deref(), Some("alice"));
    }

    #[tokio::test]
    async fn invite_accept_activates_only_its_own_reserved_pending_account() {
        let (mut invite, owner) = invitation_fixture();
        invite.target_user_id = Some("reserved".to_string());
        let kv = InviteKv::default();
        kv.put(
            &format!("{USER_INVITE_PREFIX}/{}", invite.invite_id),
            &invite,
        );
        let mut pending = account(UserType::Limited, None, PasswordState::Unset);
        pending.user_id = "reserved".to_string();
        pending.state = UserState::Pending;
        pending.password.clear();
        kv.put("users/reserved/settings", &pending);
        kv.put("users/reserved/profile", &profile_from_user_id("reserved"));

        let (user_id, _) = accept_user_invitation(
            &kv,
            &invite.invite_id,
            &owner,
            &DID::new("web", "a.example"),
            "",
            50,
        )
        .await
        .unwrap();
        assert_eq!(user_id, "reserved");
        assert_eq!(kv.snapshot().len(), 7);
        let settings: UserSettings = kv.read("users/reserved/settings");
        assert!(matches!(settings.state, UserState::Active));
        assert_eq!(settings.user_type, UserType::User);
        assert!(!settings.password_state.is_set());
        assert_eq!(
            kv.read::<OwnerDocument>("users/reserved/doc")
                .id
                .to_string(),
            "did:web:reserved.a.example"
        );
    }

    #[tokio::test]
    async fn invite_accept_cannot_claim_another_reservation_or_existing_account() {
        for reserved_by_this_invite in [false, true] {
            let (mut invite, owner) = invitation_fixture();
            if reserved_by_this_invite {
                invite.target_user_id = Some("alice".to_string());
            }
            let kv = InviteKv::default();
            kv.put(
                &format!("{USER_INVITE_PREFIX}/{}", invite.invite_id),
                &invite,
            );
            let mut settings = account(UserType::User, None, PasswordState::Unset);
            settings.user_id = "alice".to_string();
            settings.state = if reserved_by_this_invite {
                UserState::Active
            } else {
                UserState::Pending
            };
            kv.put("users/alice/settings", &settings);
            let before = kv.snapshot();

            assert!(accept_user_invitation(
                &kv,
                &invite.invite_id,
                &owner,
                &DID::new("web", "a.example"),
                "",
                50
            )
            .await
            .is_err());
            assert_eq!(kv.snapshot(), before);
            assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn invite_accept_preserves_all_records_when_a_read_fails() {
        let (invite, owner) = invitation_fixture();
        let path = format!("{USER_INVITE_PREFIX}/{}", invite.invite_id);
        for key in [&path, "users/alice/settings"] {
            let kv = InviteKv {
                failed_read: Some(key.to_string()),
                ..Default::default()
            };
            kv.put(&path, &invite);
            kv.put(
                "users/alice/settings",
                &account(UserType::Admin, None, PasswordState::Set),
            );
            let before = kv.snapshot();

            let error = accept_user_invitation(
                &kv,
                &invite.invite_id,
                &owner,
                &DID::new("web", "a.example"),
                "",
                50,
            )
            .await
            .unwrap_err();
            assert!(error.to_string().contains("read unavailable"));
            assert_eq!(kv.snapshot(), before);
            assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn invite_accept_rejects_wrong_did_expiry_replay_and_bad_password_before_writing() {
        for condition in ["wrong_did", "expired", "accepted", "bad_password"] {
            let (mut invite, owner) = invitation_fixture();
            let password = match condition {
                "wrong_did" => {
                    invite.target_did = Some("did:bns:bob".to_string());
                    ""
                }
                "expired" => {
                    invite.expires_at = Some(49);
                    ""
                }
                "accepted" => {
                    invite.state = "accepted".to_string();
                    ""
                }
                _ => "not-a-password-hash",
            };
            let kv = InviteKv::default();
            kv.put(
                &format!("{USER_INVITE_PREFIX}/{}", invite.invite_id),
                &invite,
            );
            let before = kv.snapshot();

            assert!(
                accept_user_invitation(
                    &kv,
                    &invite.invite_id,
                    &owner,
                    &DID::new("web", "a.example"),
                    password,
                    50
                )
                .await
                .is_err(),
                "{condition}"
            );
            assert_eq!(kv.snapshot(), before, "{condition}");
            assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0, "{condition}");
        }
    }

    #[tokio::test]
    async fn invite_accept_record_collision_rolls_back_every_invitation_write() {
        for suffix in ["settings", "doc", "profile"] {
            let (invite, owner) = invitation_fixture();
            let path = format!("{USER_INVITE_PREFIX}/{}", invite.invite_id);
            let collision_key = format!("users/alice/{suffix}");
            let collision_value = "concurrently created record".to_string();
            let kv = InviteKv {
                before_commit: Mutex::new(Some((collision_key.clone(), collision_value.clone()))),
                ..Default::default()
            };
            kv.put(&path, &invite);
            let mut expected = kv.snapshot();
            expected.insert(collision_key, (collision_value, 1));

            assert!(
                accept_user_invitation(
                    &kv,
                    &invite.invite_id,
                    &owner,
                    &DID::new("web", "a.example"),
                    "",
                    50
                )
                .await
                .is_err(),
                "{suffix}"
            );
            assert_eq!(kv.snapshot(), expected, "{suffix}");
            assert_eq!(kv.read::<UserInviteRecord>(&path).state, "pending");
        }
    }

    #[tokio::test]
    async fn invite_accept_cas_rejects_an_invitation_consumed_after_reading() {
        let (invite, mut owner) = invitation_fixture();
        owner.name = "second-account".to_string();
        let path = format!("{USER_INVITE_PREFIX}/{}", invite.invite_id);
        let mut consumed = invite.clone();
        consumed.state = "accepted".to_string();
        consumed.accepted_user_id = Some("first-account".to_string());
        let kv = InviteKv {
            before_commit: Mutex::new(Some((path.clone(), to_json(&consumed).unwrap()))),
            ..Default::default()
        };
        kv.put(&path, &invite);

        let error = accept_user_invitation(
            &kv,
            &invite.invite_id,
            &owner,
            &DID::new("web", "a.example"),
            "",
            50,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("revision mismatch"));
        assert_eq!(kv.snapshot().len(), 1);
        assert_eq!(
            kv.read::<UserInviteRecord>(&path)
                .accepted_user_id
                .as_deref(),
            Some("first-account")
        );
        assert_eq!(*kv.guard.lock().unwrap(), Some((path, 1)));
    }

    #[test]
    fn local_profile_fields_win_over_did_document_defaults() {
        let merged = merge_profile_values(
            Some(
                json!({ "did": "did:bns:alice", "avatar": "data:image/png;base64,LOCAL", "bio": " " }),
            ),
            Some(
                json!({ "avatar": "https://doc/a.png", "bio": "From doc", "display_name": "Alice" }),
            ),
        );
        assert_eq!(merged["avatar"], "data:image/png;base64,LOCAL");
        assert_eq!(merged["bio"], "From doc");
        assert_eq!(merged["display_name"], "Alice");
        assert_eq!(merged["did"], "did:bns:alice");

        let cleared = merge_profile_values(
            Some(json!({ "did": "did:bns:alice" })),
            Some(json!({ "avatar": "https://doc/a.png" })),
        );
        assert_eq!(cleared["avatar"], "https://doc/a.png");
    }

    #[test]
    fn profile_patch_distinguishes_keep_set_and_clear() {
        let mut profile = profile_from_user_id("alice");
        profile.bio = Some("Old bio".to_string());
        profile.avatar = Some("https://old/avatar.png".to_string());
        let avatar = png_data_url(96, 96);
        let req = RPCRequest::new(
            "user.profile.set",
            json!({ "avatar": avatar, "display_name": " Alice ", "website": "https://a.example" }),
        );
        apply_profile_text_patch(&mut profile, &req).unwrap();
        assert_eq!(profile.avatar.as_deref(), Some(avatar.as_str()));
        assert_eq!(profile.display_name.as_deref(), Some("Alice"));
        assert_eq!(profile.bio.as_deref(), Some("Old bio"));
        assert_eq!(profile.links["website"].url, "https://a.example");

        let req = RPCRequest::new(
            "user.profile.set",
            json!({ "avatar": null, "bio": "", "website": null }),
        );
        apply_profile_text_patch(&mut profile, &req).unwrap();
        assert_eq!(profile.avatar, None);
        assert_eq!(profile.bio, None);
        assert!(!profile.links.contains_key("website"));
        assert_eq!(profile.display_name.as_deref(), Some("Alice"));

        let req = RPCRequest::new(
            "user.profile.set",
            json!({ "avatar": "https://example.com/a.png" }),
        );
        assert!(apply_profile_text_patch(&mut profile, &req).is_err());
        let req = RPCRequest::new("user.profile.set", json!({ "bio": 1 }));
        assert!(apply_profile_text_patch(&mut profile, &req).is_err());
    }

    #[test]
    fn only_assignable_user_types_are_accepted() {
        assert_eq!(parse_user_type("Admin").unwrap(), UserType::Admin);
        assert_eq!(parse_user_type("user").unwrap(), UserType::User);
        assert_eq!(parse_user_type(" limited ").unwrap(), UserType::Limited);
        for raw in ["root", "guest", "external", ""] {
            assert!(parse_user_type(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn account_options_report_overrides_and_effective_values() {
        let mut settings = UserSettings {
            user_id: "carol".to_string(),
            user_type: UserType::Limited,
            password: String::new(),
            state: UserState::Active,
            res_pool_id: "default".to_string(),
            is_local: true,
            allow_password_change: None,
            allow_contact_edit: None,
            groups: vec!["customer".to_string()],
            password_state: buckyos_api::PasswordState::Set,
        };
        let value = settings_options_value(&settings);
        assert_eq!(value["groups"], json!(["customer"]));
        assert_eq!(value["allow_contact_edit"], Value::Null);
        assert_eq!(value["can_edit_contacts"], false);
        assert_eq!(value["can_change_password"], false);
        settings.allow_contact_edit = Some(true);
        assert_eq!(settings_options_value(&settings)["can_edit_contacts"], true);
        assert!(default_contact_settings(None).tags.is_empty());
    }

    #[test]
    fn invitations_bring_in_user_or_limited_accounts_only() {
        assert_eq!(invite_user_type(None).unwrap(), UserType::User);
        assert_eq!(
            invite_user_type(Some("limited")).unwrap(),
            UserType::Limited
        );
        for raw in ["admin", "Admin", "root"] {
            assert!(
                matches!(
                    invite_user_type(Some(raw)),
                    Err(RPCErrors::ParseRequestError(_))
                ),
                "{raw}"
            );
        }
    }

    fn caller(user: &str, user_type: UserType, sudo: bool) -> RpcAuthPrincipal {
        RpcAuthPrincipal {
            username: user.to_string(),
            owner_user_id: user.to_string(),
            authenticated_app_id: "control-panel".to_string(),
            user_type,
            owner_did: String::new(),
            is_user_session: true,
            is_control_panel_session: true,
            principal_kind: buckyos_api::TokenPrincipalKind::User,
            agent_permission_mode: None,
            session: crate::PrincipalSession {
                ceiling: buckyos_api::SessionCeiling::for_user_type(user_type),
                is_sudo: sudo,
                ..Default::default()
            },
        }
    }

    #[test]
    fn invite_accept_requires_the_document_owners_federated_user_session() {
        let did = DID::new("bns", "alice");
        assert!(require_invite_owner_session(None, &did).is_err());
        let mut principal = caller("alice", UserType::User, false);
        principal.owner_did = did.to_string();
        for method in [
            None,
            Some(buckyos_api::AuthMethod::Password),
            Some(buckyos_api::AuthMethod::ExclusiveInvite),
            Some(buckyos_api::AuthMethod::Assertion),
        ] {
            principal.session.auth_method = method;
            assert!(require_invite_owner_session(Some(&principal), &did).is_err());
        }
        principal.session.auth_method = Some(buckyos_api::AuthMethod::DidFederation);
        assert!(require_invite_owner_session(Some(&principal), &did).is_ok());
        assert!(require_invite_owner_session(Some(&principal), &DID::new("bns", "bob")).is_err());
        principal.session.is_external = true;
        principal.session.ceiling = buckyos_api::SessionCeiling::external();
        assert!(require_invite_owner_session(Some(&principal), &did).is_ok());
        principal.is_control_panel_session = false;
        assert!(require_invite_owner_session(Some(&principal), &did).is_err());
        principal.is_control_panel_session = true;
        principal.is_user_session = false;
        assert!(require_invite_owner_session(Some(&principal), &did).is_err());
    }

    fn account(user_type: UserType, allow: Option<bool>, state: PasswordState) -> UserSettings {
        UserSettings {
            user_id: "carol".to_string(),
            user_type,
            password: "x".to_string(),
            state: UserState::Active,
            res_pool_id: "default".to_string(),
            is_local: true,
            allow_password_change: allow,
            allow_contact_edit: None,
            groups: Vec::new(),
            password_state: state,
        }
    }

    #[test]
    fn password_change_needs_a_control_panel_session_the_override_and_sudo() {
        let set = PasswordState::Set;
        let carol = |user_type| caller("carol", user_type, false);
        // Limited: refused by default, allowed by the override, without sudo.
        assert!(matches!(
            password_change_allowed(
                &carol(UserType::Limited),
                "carol",
                &account(UserType::Limited, None, set)
            ),
            Err(RPCErrors::NoPermission(_))
        ));
        assert!(password_change_allowed(
            &carol(UserType::Limited),
            "carol",
            &account(UserType::Limited, Some(true), set)
        )
        .is_ok());
        // A User re-proves the password with sudo.
        assert!(matches!(
            password_change_allowed(
                &carol(UserType::User),
                "carol",
                &account(UserType::User, None, set)
            ),
            Err(RPCErrors::NoPermission(_))
        ));
        assert!(password_change_allowed(
            &caller("carol", UserType::User, true),
            "carol",
            &account(UserType::User, None, set)
        )
        .is_ok());
        // Never from a session of another target (an App holding the user's session).
        let mut app_session = caller("carol", UserType::User, true);
        app_session.is_control_panel_session = false;
        let error =
            password_change_allowed(&app_session, "carol", &account(UserType::User, None, set))
                .unwrap_err();
        assert_eq!(
            AccessDenial::from_rpc_error(&error).map(|denial| denial.reason),
            Some(DenyReason::SessionKindNotAllowed)
        );
        assert!(matches!(
            password_change_allowed(
                &carol(UserType::User),
                "carol",
                &account(UserType::User, Some(false), set)
            ),
            Err(RPCErrors::NoPermission(_))
        ));
        // The first password is not a change.
        let error = password_change_allowed(
            &carol(UserType::Limited),
            "carol",
            &account(UserType::Limited, Some(true), PasswordState::Unset),
        )
        .unwrap_err();
        assert_eq!(
            AccessDenial::from_rpc_error(&error).map(|denial| denial.reason),
            Some(DenyReason::CredentialState)
        );
        // Another account: an admin with a sudo session only.
        let target = account(UserType::Limited, None, set);
        assert!(password_change_allowed(
            &caller("devtest", UserType::Admin, true),
            "carol",
            &target
        )
        .is_ok());
        assert!(matches!(
            password_change_allowed(&caller("devtest", UserType::Admin, false), "carol", &target),
            Err(RPCErrors::NoPermission(_))
        ));
        assert!(matches!(
            password_change_allowed(&caller("bob", UserType::User, true), "carol", &target),
            Err(RPCErrors::NoPermission(_))
        ));
    }

    #[test]
    fn password_hash_must_be_a_sha256_digest() {
        assert!(validate_password_hash("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").is_ok());
        assert!(validate_password_hash("").is_err());
        assert!(validate_password_hash("not-base64").is_err());
        assert!(validate_password_hash("YQ==").is_err());
    }

    #[test]
    fn committed_create_reports_pending_rbac_refresh_as_success() {
        let result = user_create_result(
            "alice",
            &UserType::User,
            Err(RPCErrors::ReasonError("scheduler unavailable".to_string())),
        );
        assert_eq!(result["ok"], true);
        assert_eq!(result["created"], true);
        assert_eq!(result["rbac_refreshed"], false);
        assert!(result["warning"]
            .as_str()
            .unwrap()
            .contains("RBAC refresh is pending"));
    }

    #[tokio::test]
    async fn deletion_reserves_the_name_and_restoration_preserves_the_account() {
        let kv = InviteKv::default();
        let mut original = account(UserType::User, Some(true), PasswordState::Set);
        original.groups = vec!["family".to_string()];
        let (actions, _) =
            new_account_actions(&original, "Carol", &DID::new("bns", "home"), true).unwrap();
        kv.exec_tx(actions, None).await.unwrap();
        kv.put("users/carol/apps/notes/spec", &json!({"owner": "carol"}));
        let before = kv.snapshot();
        let admin = caller("devtest", UserType::Admin, true);

        let state = save_user_state(&kv, &admin, "carol", UserState::Deleted)
            .await
            .unwrap();
        assert!(matches!(state, UserState::Deleted));
        assert!(matches!(
            kv.read::<UserSettings>("users/carol/settings").state,
            UserState::Deleted
        ));
        let error = require_user_not_deleted(&kv, "carol").await.unwrap_err();
        assert!(error.to_string().contains("user_deleted:"));
        assert!(error.to_string().contains("user.change_state"));
        let deleted = kv.snapshot();
        for (key, value) in &before {
            if key != "users/carol/settings" {
                assert_eq!(deleted.get(key), Some(value), "{key}");
            }
        }
        let (replacement, _) =
            new_account_actions(&original, "New Carol", &DID::new("bns", "home"), true).unwrap();
        assert!(kv.exec_tx(replacement, None).await.is_err());
        assert_eq!(kv.snapshot(), deleted);

        let state = save_user_state(&kv, &admin, "carol", UserState::Active)
            .await
            .unwrap();
        assert!(matches!(state, UserState::Active));
        let restored = kv.snapshot();
        assert_eq!(restored.len(), before.len());
        for (key, (value, version)) in before {
            assert_eq!(restored[&key].0, value, "{key}");
            assert_eq!(
                restored[&key].1,
                version + u64::from(key == "users/carol/settings") * 2,
                "{key}"
            );
        }
    }

    #[tokio::test]
    async fn state_changes_require_admin_and_protect_root_and_self() {
        for target in ["root", "devtest", "owner"] {
            for state in [
                UserState::Deleted,
                UserState::Suspended("test".to_string()),
                UserState::Banned("test".to_string()),
                UserState::Pending,
            ] {
                let kv = InviteKv::default();
                let user_type = if target == "devtest" {
                    UserType::Admin
                } else {
                    UserType::Root
                };
                let mut settings = account(user_type, None, PasswordState::Set);
                settings.user_id = target.to_string();
                kv.put(&format!("users/{target}/settings"), &settings);
                let before = kv.snapshot();
                assert!(save_user_state(
                    &kv,
                    &caller("devtest", UserType::Admin, true),
                    target,
                    state
                )
                .await
                .is_err());
                assert_eq!(kv.snapshot(), before);
                assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
            }
        }
        for user_type in [UserType::User, UserType::Limited] {
            let kv = InviteKv::default();
            let mut deleted = account(UserType::User, None, PasswordState::Set);
            deleted.state = UserState::Deleted;
            kv.put("users/carol/settings", &deleted);
            let before = kv.snapshot();
            assert!(save_user_state(
                &kv,
                &caller("bob", user_type, true),
                "carol",
                UserState::Active
            )
            .await
            .is_err());
            assert_eq!(kv.snapshot(), before);
            assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn state_change_does_not_overwrite_a_concurrent_account_change() {
        let mut updated = account(UserType::Limited, Some(false), PasswordState::Set);
        updated.password = "new password".to_string();
        let path = "users/carol/settings";
        let updated_json = to_json(&updated).unwrap();
        let kv = InviteKv {
            before_commit: Mutex::new(Some((path.to_string(), updated_json.clone()))),
            ..Default::default()
        };
        kv.put(path, &account(UserType::User, None, PasswordState::Set));
        let error = save_user_state(
            &kv,
            &caller("devtest", UserType::Admin, true),
            "carol",
            UserState::Deleted,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("revision mismatch"));
        assert_eq!(kv.snapshot()[path], (updated_json, 2));
    }

    #[tokio::test]
    async fn state_changes_and_deleted_name_checks_fail_closed_on_read_errors() {
        let path = "users/carol/settings";
        let kv = InviteKv {
            failed_read: Some(path.to_string()),
            ..Default::default()
        };
        kv.put(path, &account(UserType::User, None, PasswordState::Set));
        let before = kv.snapshot();
        assert!(save_user_state(
            &kv,
            &caller("devtest", UserType::Admin, true),
            "carol",
            UserState::Deleted
        )
        .await
        .is_err());
        assert!(require_user_not_deleted(&kv, "carol").await.is_err());
        assert_eq!(kv.snapshot(), before);
        assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
        assert!(require_user_not_deleted(&InviteKv::default(), "carol")
            .await
            .is_ok());
    }

    fn did(value: &str) -> DID {
        DID::from_str(value).unwrap()
    }

    fn account_settings(user_id: &str, user_type: UserType, state: UserState) -> UserSettings {
        UserSettings {
            user_id: user_id.to_string(),
            user_type,
            password: String::new(),
            state,
            res_pool_id: "default".to_string(),
            is_local: true,
            allow_password_change: None,
            allow_contact_edit: None,
            groups: Vec::new(),
            password_state: PasswordState::Unset,
        }
    }

    #[test]
    fn only_native_dids_can_be_bound() {
        let settings = buckyos_api::SsoSettings::default();
        assert_eq!(
            bindable_did(&settings, " did:web:zone-b.example ").unwrap(),
            did("did:web:zone-b.example")
        );
        assert!(bindable_did(&settings, "did:bns:bob").is_ok());
        // A bare hostname names its did:web DID.
        assert_eq!(bindable_did(&settings, "zone-b.example").unwrap(), did("did:web:zone-b.example"));
        for raw in ["did:web:bob.google.com", "did:web:*.example", " "] {
            assert!(
                matches!(bindable_did(&settings, raw), Err(RPCErrors::ParseRequestError(_))),
                "{raw}"
            );
        }
    }

    /// Z1-5: an administrator binds a DID of another Zone to an account of any type here,
    /// lists and removes the binding; verify-hub reads `native_login_binding_key(did)`.
    #[tokio::test]
    async fn did_bindings_map_a_foreign_did_to_one_account_and_can_be_removed() {
        let kv = InviteKv::default();
        let bob = did("did:web:bob.example");
        for (user_id, user_type, state) in [
            ("zone-b", UserType::Limited, UserState::Active),
            ("carol", UserType::User, UserState::Suspended("paused".into())),
            ("root", UserType::Root, UserState::Active),
            ("gone", UserType::User, UserState::Deleted),
        ] {
            kv.put(&format!("users/{user_id}/settings"), &account_settings(user_id, user_type, state));
        }
        kv.put("users/carol/doc", &json!({"id": "did:web:carol.example"}));

        let record = bind_did_to_account(&kv, &bob, "zone-b", "admin", 10).await.unwrap();
        assert_eq!(
            record,
            DidBindingRecord {
                did: bob.to_string(),
                user_id: "zone-b".into(),
                created_by: "admin".into(),
                created_at: 10
            }
        );
        assert_eq!(kv.read::<String>(&buckyos_api::native_login_binding_key(&bob.to_string())), "zone-b");
        assert_eq!(*kv.guard.lock().unwrap(), Some(("users/zone-b/settings".to_string(), 1)));

        // One DID, one account; an account's own DID is never bound to another.
        let denied = |result: Result<DidBindingRecord, RPCErrors>| matches!(result, Err(RPCErrors::NoPermission(_)));
        assert!(denied(bind_did_to_account(&kv, &bob, "carol", "admin", 11).await));
        assert!(denied(bind_did_to_account(&kv, &did("did:web:carol.example"), "zone-b", "admin", 11).await));
        // Any type but root; a suspended account may be bound (it signs in once Active again).
        assert!(denied(bind_did_to_account(&kv, &did("did:web:dave.example"), "root", "admin", 11).await));
        assert!(denied(bind_did_to_account(&kv, &did("did:web:dave.example"), "gone", "admin", 11).await));
        assert!(bind_did_to_account(&kv, &did("did:web:dave.example"), "nobody", "admin", 11).await.is_err());
        let dave = bind_did_to_account(&kv, &did("did:web:dave.example"), "carol", "admin", 12).await.unwrap();

        assert_eq!(list_did_bindings(&kv, None).await.unwrap(), vec![dave.clone(), record.clone()]);
        assert_eq!(list_did_bindings(&kv, Some("zone-b")).await.unwrap(), vec![record.clone()]);

        assert_eq!(unbind_did(&kv, &bob).await.unwrap(), record);
        let snapshot = kv.snapshot();
        assert!(!snapshot.contains_key(&buckyos_api::native_login_binding_key(&bob.to_string())));
        assert!(!snapshot.contains_key(&did_binding_key(&bob.to_string())));
        assert!(snapshot.contains_key("users/zone-b/settings"));
        assert!(unbind_did(&kv, &bob).await.is_err());
        // The DID is free again.
        assert!(bind_did_to_account(&kv, &bob, "zone-b", "admin", 13).await.is_ok());

        // A login mapping that no longer names the bound account (an invitation rebound the
        // DID) is left alone; only the administrator's record goes.
        kv.put(&buckyos_api::native_login_binding_key("did:web:dave.example"), &"someone-else");
        unbind_did(&kv, &did("did:web:dave.example")).await.unwrap();
        assert_eq!(
            kv.read::<String>(&buckyos_api::native_login_binding_key("did:web:dave.example")),
            "someone-else"
        );
    }

    /// `user.create` with `bound_did`: the account and its binding commit together or not at all.
    #[tokio::test]
    async fn a_new_account_and_its_did_binding_commit_in_one_transaction() {
        let kv = InviteKv::default();
        let zone = DID::new("bns", "home");
        let bob = did("did:web:bob.example");
        let settings = account_settings("zone-b", UserType::Limited, UserState::Active);
        let (mut tx, _) = new_account_actions(&settings, "Zone B", &zone, true).unwrap();
        let (binding, _) = did_binding_actions(&kv, &bob, "zone-b", "admin", 1).await.unwrap();
        tx.extend(binding);
        kv.exec_tx(tx, None).await.unwrap();
        assert_eq!(kv.read::<UserSettings>("users/zone-b/settings").password_state, PasswordState::Unset);
        assert_eq!(kv.read::<String>(&buckyos_api::native_login_binding_key(&bob.to_string())), "zone-b");

        // The DID is taken: the second account is refused before anything is written ...
        assert!(did_binding_actions(&kv, &bob, "zone-c", "admin", 2).await.is_err());
        // ... and one bound concurrently fails the whole transaction.
        let carol = did("did:web:carol.example");
        let settings = account_settings("zone-c", UserType::Limited, UserState::Active);
        let (mut tx, _) = new_account_actions(&settings, "Zone C", &zone, true).unwrap();
        let (binding, _) = did_binding_actions(&kv, &carol, "zone-c", "admin", 2).await.unwrap();
        tx.extend(binding);
        kv.put(&buckyos_api::native_login_binding_key(&carol.to_string()), &"zone-b");
        assert!(kv.exec_tx(tx, None).await.is_err());
        assert!(!kv.snapshot().contains_key("users/zone-c/settings"));
    }

    #[test]
    fn committed_state_changes_report_pending_rbac_refresh_as_success() {
        for state in [UserState::Deleted, UserState::Active] {
            let result = user_state_result(
                "carol",
                &state,
                Err(RPCErrors::ReasonError("scheduler unavailable".to_string())),
            );
            assert_eq!(result["ok"], true);
            assert_eq!(result["user_id"], "carol");
            assert_eq!(result["state"], json!(state));
            assert_eq!(result["rbac_refreshed"], false);
            let warning = result["warning"].as_str().unwrap();
            assert!(warning.contains("RBAC refresh is pending"));
            assert!(warning.contains("scheduler unavailable"));
            let result = user_state_result("carol", &state, Ok(()));
            assert_eq!(result["ok"], true);
            assert_eq!(result["state"], json!(state));
            assert_eq!(result["rbac_refreshed"], true);
            assert!(result.get("warning").is_none());
        }
    }
}
