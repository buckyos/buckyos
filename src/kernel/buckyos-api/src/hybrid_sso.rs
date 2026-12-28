//! Shared model of hybrid SSO (design/arch/verify-hub/混合SSO技术契约.md): session
//! ceilings carried in signed claims, the D-4 denial codes, the current
//! identity response, Zone SSO settings, exclusive invites and share entries.

use crate::UserType;
use ::kRPC::{RPCErrorDetail, RPCErrors, RPCSessionToken};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// Protected, unique binding of a verified native credential to an invited local account.
pub fn native_login_binding_key(did: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("services/control_panel/native_login_bindings/{}", hex::encode(Sha256::digest(did)))
}

pub const TOKEN_AUTH_METHOD_CLAIM: &str = "auth_method";
pub const TOKEN_RESTRICTED_CLAIM: &str = "restricted";
pub const TOKEN_SCOPES_CLAIM: &str = "scopes";

/// How the session family was established; delegation and refresh keep it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    Password,
    #[serde(rename = "oauth")]
    OAuth,
    ExclusiveInvite,
    DidFederation,
    Assertion,
    /// An App signed its external customer in with a one-time code it obtained
    /// from Control Panel (self-host-group-extension TODO EXT-09).
    AppAccessToken,
    /// A device of another Zone vouched for its user or Agent with a signed assertion
    /// (design/arch/verify-hub/跨Zone登录断言契约.md).
    CrossZoneAssertion,
}

impl AuthMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OAuth => "oauth",
            Self::Password => "password",
            Self::ExclusiveInvite => "exclusive_invite",
            Self::DidFederation => "did_federation",
            Self::Assertion => "assertion",
            Self::AppAccessToken => "app_access_token",
            Self::CrossZoneAssertion => "cross_zone_assertion",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "oauth" => Some(Self::OAuth),
            "password" => Some(Self::Password),
            "exclusive_invite" => Some(Self::ExclusiveInvite),
            "did_federation" => Some(Self::DidFederation),
            "assertion" => Some(Self::Assertion),
            "app_access_token" => Some(Self::AppAccessToken),
            "cross_zone_assertion" => Some(Self::CrossZoneAssertion),
            _ => None,
        }
    }
}

/// What a restricted session may reach at most; services open methods per scope.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SessionScope {
    /// Own settings (read), profile, address book, password, desktop state.
    AccountSelf,
    /// msg-center group and Session paths.
    MsgGroup,
    #[serde(rename = "aiworkspace")]
    AiWorkspace,
    #[serde(rename = "aiworkspace_list")]
    AiWorkspaceList,
    #[serde(rename = "homestation")]
    HomeStation,
    /// AICC inference, the caller's model list and own quota; what a Limited
    /// account may use still comes from the visibility policy of its groups.
    #[serde(rename = "aicc")]
    Aicc,
    /// Another Zone delivering to an inbox of this Zone (`/kapi/msg-center/<did>/inbox`).
    MsgInbox,
}

impl SessionScope {
    pub const ALL: [SessionScope; 7] = [
        SessionScope::AccountSelf,
        SessionScope::MsgGroup,
        SessionScope::AiWorkspace,
        SessionScope::AiWorkspaceList,
        SessionScope::HomeStation,
        SessionScope::Aicc,
        SessionScope::MsgInbox,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::AccountSelf => "account_self",
            Self::MsgGroup => "msg_group",
            Self::AiWorkspace => "aiworkspace",
            Self::AiWorkspaceList => "aiworkspace_list",
            Self::HomeStation => "homestation",
            Self::Aicc => "aicc",
            Self::MsgInbox => "msg_inbox",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scope| scope.as_str() == value)
    }
}

/// The approved upper bound of a session. Unrestricted sessions behave as
/// before; restricted ones reach only the services that open their scopes.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SessionCeiling {
    pub restricted: bool,
    pub scopes: BTreeSet<SessionScope>,
}

impl SessionCeiling {
    pub fn unrestricted() -> Self {
        Self::default()
    }

    pub fn restricted(scopes: impl IntoIterator<Item = SessionScope>) -> Self {
        Self {
            restricted: true,
            scopes: scopes.into_iter().collect(),
        }
    }

    /// Ceiling of an account session by its current type.
    pub fn for_user_type(user_type: UserType) -> Self {
        match user_type {
            // `msg_inbox` belongs to cross-Zone logins only.
            UserType::Limited => Self::restricted([
                SessionScope::AccountSelf,
                SessionScope::MsgGroup,
                SessionScope::AiWorkspace,
                SessionScope::HomeStation,
                SessionScope::Aicc,
            ]),
            UserType::Admin | UserType::User | UserType::Root => Self::unrestricted(),
        }
    }

    /// Ceiling of an External (authenticated DID without an account here).
    pub fn external() -> Self {
        Self::restricted([
            SessionScope::MsgGroup,
            SessionScope::AiWorkspace,
            SessionScope::HomeStation,
        ])
    }

    /// The narrower of two ceilings: refresh and delegation never widen.
    pub fn intersect(&self, other: &Self) -> Self {
        match (self.restricted, other.restricted) {
            (false, false) => Self::unrestricted(),
            (true, false) => self.clone(),
            (false, true) => other.clone(),
            (true, true) => Self::restricted(self.scopes.intersection(&other.scopes).copied()),
        }
    }

    pub fn allows(&self, scope: SessionScope) -> bool {
        !self.restricted || self.scopes.contains(&scope)
    }

    pub fn scope_names(&self) -> Vec<&'static str> {
        self.scopes.iter().map(|scope| scope.as_str()).collect()
    }
}

/// Write the ceiling into token claims; an unrestricted ceiling adds nothing.
pub fn bind_token_ceiling(token: &mut RPCSessionToken, ceiling: &SessionCeiling) {
    token.extra.remove(TOKEN_RESTRICTED_CLAIM);
    token.extra.remove(TOKEN_SCOPES_CLAIM);
    if ceiling.restricted {
        token
            .extra
            .insert(TOKEN_RESTRICTED_CLAIM.to_string(), Value::Bool(true));
        token.extra.insert(
            TOKEN_SCOPES_CLAIM.to_string(),
            Value::Array(
                ceiling
                    .scopes
                    .iter()
                    .map(|scope| Value::String(scope.as_str().to_string()))
                    .collect(),
            ),
        );
    }
}

/// The ceiling a verified token carries. A restricted token without a valid
/// scope list is rejected rather than read as unrestricted.
pub fn token_session_ceiling(token: &RPCSessionToken) -> Result<SessionCeiling, RPCErrors> {
    match token.extra.get(TOKEN_RESTRICTED_CLAIM) {
        None | Some(Value::Bool(false)) => {
            if token.extra.contains_key(TOKEN_SCOPES_CLAIM) {
                return Err(RPCErrors::InvalidToken(
                    "scopes claim requires a restricted session".to_string(),
                ));
            }
            Ok(SessionCeiling::unrestricted())
        }
        Some(Value::Bool(true)) => {
            let scopes = token
                .extra
                .get(TOKEN_SCOPES_CLAIM)
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    RPCErrors::InvalidToken("restricted session is missing scopes".to_string())
                })?;
            let mut parsed = BTreeSet::new();
            for scope in scopes {
                let scope = scope
                    .as_str()
                    .and_then(SessionScope::parse)
                    .ok_or_else(|| RPCErrors::InvalidToken("unknown session scope".to_string()))?;
                parsed.insert(scope);
            }
            Ok(SessionCeiling::restricted(parsed))
        }
        Some(_) => Err(RPCErrors::InvalidToken(
            "restricted claim must be a boolean".to_string(),
        )),
    }
}

pub fn bind_token_auth_method(token: &mut RPCSessionToken, method: AuthMethod) {
    token.extra.insert(
        TOKEN_AUTH_METHOD_CLAIM.to_string(),
        Value::String(method.as_str().to_string()),
    );
}

/// `None` for tokens issued before the claim existed or by non-login paths.
pub fn token_auth_method(token: &RPCSessionToken) -> Option<AuthMethod> {
    token
        .extra
        .get(TOKEN_AUTH_METHOD_CLAIM)
        .and_then(Value::as_str)
        .and_then(AuthMethod::parse)
}

pub fn token_oauth_source_id(token: &RPCSessionToken) -> Option<&str> {
    if token_auth_method(token) != Some(AuthMethod::OAuth) {
        return None;
    }
    token.extra.get("oauth_source_id")?.as_str().filter(|s| crate::valid_oauth_id(s))
}

// ─── D-4 denial codes ───────────────────────────────────────────────────────

pub const ACCESS_DENIED_ERROR_CODE: &str = "access_denied";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DenyReason {
    SessionKindNotAllowed,
    SessionCeilingExceeded,
    ResourceGrantMissing,
    EntryUnavailable,
    ZoneMethodDisabled,
    AccountState,
    CredentialState,
    SourceRevoked,
    AuthorizationUnavailable,
}

/// Who can change the outcome of a denial.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AdjustParty {
    /// A product boundary: no setting changes it.
    Product,
    /// The visitor (sign in again, set a password, request a new link).
    #[serde(rename = "self")]
    SelfParty,
    Sharer,
    Admin,
    None,
}

/// Where the adjusting party makes the change.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AdjustLocation {
    Reauth,
    Credential,
    SharePanel,
    #[serde(rename = "cp:sso_settings")]
    CpSsoSettings,
    #[serde(rename = "cp:users")]
    CpUsers,
    #[serde(rename = "cp:exclusive_invites")]
    CpExclusiveInvites,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DenyAdjust {
    pub party: AdjustParty,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<AdjustLocation>,
}

impl DenyReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SessionKindNotAllowed => "session_kind_not_allowed",
            Self::SessionCeilingExceeded => "session_ceiling_exceeded",
            Self::ResourceGrantMissing => "resource_grant_missing",
            Self::EntryUnavailable => "entry_unavailable",
            Self::ZoneMethodDisabled => "zone_method_disabled",
            Self::AccountState => "account_state",
            Self::CredentialState => "credential_state",
            Self::SourceRevoked => "source_revoked",
            Self::AuthorizationUnavailable => "authorization_unavailable",
        }
    }

    /// The registered adjusting party and place of each reason (contract §4.2).
    pub fn adjust(self) -> DenyAdjust {
        let (party, location) = match self {
            Self::SessionKindNotAllowed => (AdjustParty::Product, None),
            Self::SessionCeilingExceeded => (AdjustParty::SelfParty, Some(AdjustLocation::Reauth)),
            Self::ResourceGrantMissing | Self::EntryUnavailable => {
                (AdjustParty::Sharer, Some(AdjustLocation::SharePanel))
            }
            Self::ZoneMethodDisabled => (AdjustParty::Admin, Some(AdjustLocation::CpSsoSettings)),
            Self::AccountState => (AdjustParty::Admin, Some(AdjustLocation::CpUsers)),
            Self::CredentialState => (AdjustParty::SelfParty, Some(AdjustLocation::Credential)),
            Self::SourceRevoked => (AdjustParty::Admin, Some(AdjustLocation::CpExclusiveInvites)),
            Self::AuthorizationUnavailable => (AdjustParty::None, None),
        };
        DenyAdjust { party, location }
    }
}

/// A structured denial (D-4). Travels as `RPCErrors::Detailed` with code
/// `access_denied`, or inside a `status: denied` success envelope.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AccessDenial {
    pub reason: DenyReason,
    pub adjust: DenyAdjust,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// A finer outcome a page branches on (e.g. `expired`, `password_required`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl AccessDenial {
    pub fn new(reason: DenyReason) -> Self {
        Self {
            reason,
            adjust: reason.adjust(),
            service: None,
            method: None,
            detail: None,
        }
    }

    pub fn at(mut self, service: impl Into<String>, method: impl Into<String>) -> Self {
        self.service = Some(service.into());
        self.method = Some(method.into());
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn into_rpc_error(self) -> RPCErrors {
        let message = format!("access denied: {}", self.reason.as_str());
        RPCErrors::Detailed(RPCErrorDetail::new(
            ACCESS_DENIED_ERROR_CODE,
            message,
            serde_json::to_value(&self).ok(),
        ))
    }

    pub fn from_rpc_error(error: &RPCErrors) -> Option<Self> {
        let detail = error.detail()?;
        if detail.code != ACCESS_DENIED_ERROR_CODE {
            return None;
        }
        serde_json::from_value(detail.data.clone()?).ok()
    }
}

// ─── current identity ──────────────────────────────────────────────────────

/// Whom the browser session speaks for (contract §2.2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CurrentIdentity {
    Account {
        user_id: String,
        did: String,
        user_type: UserType,
        show_name: String,
        zone_host: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_method: Option<AuthMethod>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        oauth_source_id: Option<String>,
        restricted: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        scopes: Vec<SessionScope>,
        password_set: bool,
    },
    External {
        did: String,
        show_name: String,
        zone_host: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_method: Option<AuthMethod>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        oauth_source_id: Option<String>,
        restricted: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        scopes: Vec<SessionScope>,
    },
    Anonymous,
}

// ─── Zone SSO settings ─────────────────────────────────────────────────────

pub const SSO_SETTINGS_KEY: &str = "system/sso/settings";
pub const DEFAULT_JUMP_BASE_URL: &str = "https://jump.buckyos.org";

fn default_true() -> bool {
    true
}

/// `system/sso/settings`; a missing key means every default (D-8a: both on).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SsoSettings {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub oauth_sources: Vec<crate::OAuthSource>,
    #[serde(default = "default_true")]
    pub self_register_enabled: bool,
    #[serde(default = "default_true")]
    pub did_login_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump_base_url: Option<String>,
    /// Lets DID login exchange codes over HTTP; local development only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dev_federation_http: bool,
}

impl Default for SsoSettings {
    fn default() -> Self {
        Self {
            oauth_sources: Vec::new(),
            self_register_enabled: true,
            did_login_enabled: true,
            jump_base_url: None,
            dev_federation_http: false,
        }
    }
}

impl SsoSettings {
    pub fn effective_jump_base_url(&self) -> &str {
        self.jump_base_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(DEFAULT_JUMP_BASE_URL)
    }

    pub fn public_config(&self) -> SsoPublicConfig {
        SsoPublicConfig {
            oauth_sources: self.oauth_sources.iter().filter(|s| s.enabled).map(|s|crate::PublicOAuthSource{id:s.id.clone(),display_name:s.display_name.clone()}).collect(),
            self_register_enabled: self.self_register_enabled,
            did_login_enabled: self.did_login_enabled,
            jump_base_url: self.effective_jump_base_url().to_string(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SsoPublicConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub oauth_sources: Vec<crate::PublicOAuthSource>,
    pub self_register_enabled: bool,
    pub did_login_enabled: bool,
    pub jump_base_url: String,
}

// ─── share entries ─────────────────────────────────────────────────────────

/// Authentication methods an entry offers (contract §8.2).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct EntryMethods {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oauth: bool,
    #[serde(default)]
    pub guest: bool,
    /// An existing local account of this Zone may sign in.
    #[serde(default)]
    pub password: bool,
    #[serde(default)]
    pub self_register: bool,
    #[serde(default)]
    pub did_login: bool,
}

impl EntryMethods {
    /// Entry methods ∩ Zone switches; also returns the methods the Zone closed.
    pub fn effective(self, settings: &SsoSettings) -> (Self, Vec<EntryMethod>) {
        let mut closed = Vec::new();
        let mut effective = self;
        if self.oauth && !settings.oauth_sources.iter().any(|s|s.enabled) {
            effective.oauth = false;
            closed.push(EntryMethod::OAuth);
        }
        if self.self_register && !settings.self_register_enabled {
            effective.self_register = false;
            closed.push(EntryMethod::SelfRegister);
        }
        if self.did_login && !settings.did_login_enabled {
            effective.did_login = false;
            closed.push(EntryMethod::DidLogin);
        }
        // An entry open to self-registration also admits existing local accounts,
        // and keeps admitting them when the Zone closes self-registration.
        if self.self_register {
            effective.password = true;
        }
        (effective, closed)
    }

    pub fn allows(&self, method: EntryMethod) -> bool {
        match method {
            EntryMethod::OAuth => self.oauth,
            EntryMethod::Guest => self.guest,
            EntryMethod::Password => self.password || self.self_register,
            EntryMethod::SelfRegister => self.self_register,
            EntryMethod::DidLogin => self.did_login,
        }
    }

    /// The entry method a verified session arrived by.
    pub fn allows_session(&self, auth_method: Option<AuthMethod>) -> bool {
        match auth_method {
            Some(AuthMethod::DidFederation) => self.did_login,
            Some(AuthMethod::OAuth) => self.oauth,
            Some(AuthMethod::CrossZoneAssertion) => false,
            _ => self.password || self.self_register,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum EntryMethod {
    #[serde(rename = "oauth")]
    OAuth,
    Guest,
    Password,
    SelfRegister,
    DidLogin,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EntryService {
    #[serde(rename = "aiworkspace")]
    AiWorkspace,
    #[serde(rename = "msg-center")]
    MsgCenter,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct EntryRef {
    pub service: EntryService,
    pub entry_id: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EntryState {
    Active,
    /// Missing, closed and expired look the same to visitors.
    Unavailable,
}

/// Public description of a resource-side entry (no private content).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct EntryResource {
    pub kind: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_name: Option<String>,
    /// The resource page: an absolute URL when the resource lives on its own origin (an AI Workspace on
    /// `aiws-<id>.<zone>`, 内核架构改进 T4-8), else a Zone-relative path.
    pub path: String,
}

/// What the resource service reports; `methods` are its own allowance.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct EntryDescription {
    pub state: EntryState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<EntryResource>,
    #[serde(default)]
    pub methods: EntryMethods,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

impl EntryDescription {
    pub fn unavailable() -> Self {
        Self {
            state: EntryState::Unavailable,
            resource: None,
            methods: EntryMethods::default(),
            expires_at: None,
        }
    }
}

/// `auth.entry.describe`: the resource description after the Zone switches.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct EntryDescriptor {
    pub entry: EntryRef,
    pub state: EntryState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<EntryResource>,
    pub methods: EntryMethods,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zone_disabled: Vec<EntryMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

impl EntryDescriptor {
    pub fn from_description(
        entry: EntryRef,
        description: EntryDescription,
        settings: &SsoSettings,
    ) -> Self {
        if description.state != EntryState::Active {
            return Self {
                entry,
                state: EntryState::Unavailable,
                resource: None,
                methods: EntryMethods::default(),
                zone_disabled: Vec::new(),
                expires_at: None,
            };
        }
        let (methods, zone_disabled) = description.methods.effective(settings);
        Self {
            entry,
            state: EntryState::Active,
            resource: description.resource,
            methods,
            zone_disabled,
            expires_at: description.expires_at,
        }
    }
}

// ─── exclusive invites ─────────────────────────────────────────────────────

pub const EXCLUSIVE_INVITE_PREFIX: &str = "services/control_panel/exclusive_invites";
/// Q-01: the password-free credential lives 48 hours, not adjustable in v1.
pub const EXCLUSIVE_INVITE_TTL_SECS: u64 = 48 * 3600;
pub const EXCLUSIVE_INVITE_RESEND_INTERVAL_SECS: u64 = 10 * 60;

pub fn exclusive_invite_key(invite_id: &str) -> String {
    format!("{EXCLUSIVE_INVITE_PREFIX}/{invite_id}")
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InviteIssuer {
    User { user_id: String },
    App { app_instance_id: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InviteChannel {
    /// `email`, `sms` or another channel the issuer uses.
    pub kind: String,
    /// Masked address shown to admins; the issuer keeps the full one.
    #[serde(default)]
    pub target_hint: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InviteResource {
    GroupSession {
        group_did: String,
        session_id: String,
        #[serde(default)]
        title: String,
    },
    Workspace {
        workspace_id: String,
        #[serde(default)]
        title: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InviteState {
    Active,
    Revoked,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InviteCredentialState {
    Active,
    Superseded,
    ConsumedByPassword,
    /// A one-time App login code that has been exchanged.
    Consumed,
}

/// What the secret of an invite record is: the `#s=` of a `/sso/invite` link that
/// stays usable until it expires or the account sets a password, or a one-time code an
/// App page exchanges on its own origin (EXT-09). The two are never interchangeable.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InviteCredentialKind {
    #[default]
    Link,
    Code,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InviteCredential {
    pub version: u32,
    /// base64url(sha256(secret)); the secret itself is never stored.
    pub digest: String,
    pub issued_at: u64,
    pub expires_at: u64,
    pub state: InviteCredentialState,
    #[serde(default)]
    pub kind: InviteCredentialKind,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InviteResourceState {
    Done,
    Pending,
    None,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InviteResend {
    pub requested_at: u64,
    pub count: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ExclusiveInvite {
    pub invite_id: String,
    pub user_id: String,
    pub issuer: InviteIssuer,
    pub channel: InviteChannel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<InviteResource>,
    #[serde(default = "invite_resource_state_none")]
    pub resource_state: InviteResourceState,
    /// Zone-relative path the visitor returns to after signing in.
    pub return_path: String,
    pub state: InviteState,
    pub credential: InviteCredential,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resend: Option<InviteResend>,
    pub created_at: u64,
    pub updated_at: u64,
}

fn invite_resource_state_none() -> InviteResourceState {
    InviteResourceState::None
}

/// Why an exclusive invite cannot sign the visitor in (contract §5.3).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InviteLoginRefusal {
    Revoked,
    AccountInactive,
    PasswordRequired,
    LinkReplaced,
    Expired,
    Consumed,
}

impl InviteLoginRefusal {
    pub fn denial(self) -> AccessDenial {
        let (reason, detail) = match self {
            Self::Revoked => (DenyReason::SourceRevoked, "revoked"),
            Self::AccountInactive => (DenyReason::AccountState, "account_inactive"),
            Self::PasswordRequired => (DenyReason::CredentialState, "password_required"),
            Self::LinkReplaced => (DenyReason::CredentialState, "link_replaced"),
            Self::Expired => (DenyReason::CredentialState, "expired"),
            Self::Consumed => (DenyReason::CredentialState, "consumed"),
        };
        AccessDenial::new(reason).with_detail(detail)
    }
}

impl ExclusiveInvite {
    /// The login decision for a presented secret digest (account checks are
    /// the caller's: it reads the account record at the same time).
    pub fn check_credential(&self, digest: &str, now: u64) -> Result<(), InviteLoginRefusal> {
        if self.state != InviteState::Active {
            return Err(InviteLoginRefusal::Revoked);
        }
        if self.credential.state == InviteCredentialState::ConsumedByPassword {
            return Err(InviteLoginRefusal::PasswordRequired);
        }
        if self.credential.state == InviteCredentialState::Consumed {
            return Err(InviteLoginRefusal::Consumed);
        }
        if self.credential.state != InviteCredentialState::Active
            || !name_lib::bearer_token::digests_equal(&self.credential.digest, digest)
        {
            return Err(InviteLoginRefusal::LinkReplaced);
        }
        if now > self.credential.expires_at {
            return Err(InviteLoginRefusal::Expired);
        }
        Ok(())
    }
}

/// Session source kept in the verify-hub family record.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionSource {
    ResourceShare { invite_id: String, did: String },
    ExclusiveInvite { invite_id: String, version: u32 },
    DidFederation { canonical_host: String },
    /// Signed in through a credential an App issued (`user.app_login.issue`): a one-time
    /// code exchanged into a session targeting that App instance, or a 48-hour customer
    /// link opened on the Zone root (EXT-11). Either way the App's `app_login` switch and
    /// runtime vouch for the family.
    AppLogin {
        app_instance_id: String,
        invite_id: String,
        version: u32,
    },
    /// A device of another Zone vouched for `did` with a cross-Zone assertion and the family is
    /// the account of this Zone that DID is bound to (`CrossZoneSessionKind::Account` targets).
    /// The binding is checked again on every refresh.
    CrossZone { did: String },
}

// ─── App 代登录 (self-host-group-extension TODO EXT-09, D-7) ──────────────

pub const APP_LOGIN_PREFIX: &str = "services/control_panel/app_login";
pub const APP_IDENTITIES_PREFIX: &str = "services/control_panel/app_identities";
/// A login code is exchanged within ten minutes, once.
pub const APP_LOGIN_CODE_TTL_SECS: u64 = 10 * 60;
pub const APP_LOGIN_CHANNEL_KIND: &str = "app";
/// Issuances one App instance may make per minute.
pub const APP_LOGIN_ISSUE_PER_MINUTE: usize = 60;

/// `services/control_panel/app_login/<app_instance_id>`: the owner's switch.
pub fn app_login_settings_key(app_instance_id: &str) -> String {
    format!("{APP_LOGIN_PREFIX}/{app_instance_id}")
}

/// `services/control_panel/app_identities/<app_instance_id>/<digest>`: which Limited
/// account stands for one external account of the App (`digest` is
/// `app_identity_digest`).
pub fn app_identity_key(app_instance_id: &str, digest: &str) -> String {
    format!("{APP_IDENTITIES_PREFIX}/{app_instance_id}/{digest}")
}

/// base64url(sha256(app_instance_id "\n" external_account_id)); the external id
/// itself is never stored.
pub fn app_identity_digest(app_instance_id: &str, external_account_id: &str) -> String {
    invite_secret_digest(&format!("{app_instance_id}\n{external_account_id}"))
}

/// What the App's page presents to sign in: the invite record id and its secret.
pub fn app_login_code(invite_id: &str, secret: &str) -> String {
    format!("{invite_id}.{secret}")
}

pub fn split_app_login_code(code: &str) -> Option<(&str, &str)> {
    let (invite_id, secret) = code.trim().split_once('.')?;
    (!invite_id.is_empty() && !secret.is_empty()).then_some((invite_id, secret))
}

/// The owner's switch for one App instance; a missing record means off.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct AppLoginSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub updated_by: String,
    #[serde(default)]
    pub updated_at: u64,
}

/// One external account of an App mapped to a Limited account here.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AppIdentityBinding {
    pub user_id: String,
    pub created_at: u64,
    pub last_issued_at: u64,
    #[serde(default)]
    pub issue_count: u64,
}

/// Scopes of a session an App signed in (contract §3.4: the App backend keeps its own
/// service identity; the customer session reaches its groups and own account only).
pub const TOKEN_SUPPORT_TICKET: &str = "support_ticket";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupportTicket {
    pub group_did: String,
    pub session_id: String,
}

impl SupportTicket {
    pub fn allows_method(method: &str) -> bool {
        matches!(method, "group.accept_session_invitation" | "group.list_messages" | "msg.post_send")
    }

    pub fn allows_request(&self, method: &str, params: &serde_json::Value) -> bool {
        if method == "msg.post_send" {
            let msg = &params["msg"];
            return msg["to"].as_array().is_some_and(|to| to.len() == 1 && to[0] == self.group_did)
                && msg["kind"] == "group_msg" && msg["to_session"] == self.session_id;
        }
        Self::allows_method(method) && params["group_did"] == self.group_did && params["session_id"] == self.session_id
    }
}

pub fn app_login_scopes() -> [SessionScope; 2] {
    [SessionScope::MsgGroup, SessionScope::AccountSelf]
}

pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

/// The Zone that vouches for an owner DID in DID federation (contract §9.1): the first
/// `binded_zone_list` entry, or, when the list is empty, the DID itself — a self-hosted Zone
/// whose owner DID is also the Zone DID (`did:bns:alice` owning `alice.bns.did`) binds no other
/// zone. A DID that is no Zone then fails when its ZoneDocument is resolved.
pub fn owner_canonical_zone(owner: &name_lib::OwnerDocument) -> name_lib::DID {
    owner
        .get_default_zone_did()
        .unwrap_or_else(|| owner.id.clone())
}

/// What invite records keep instead of the secret (`name_lib::bearer_token::digest`).
pub fn invite_secret_digest(secret: &str) -> String {
    name_lib::bearer_token::digest(secret)
}

pub const USER_INVITE_PREFIX: &str = "services/control_panel/user_invites";
/// `<prefix>/<invite_id>`: the account an invitation created (a JSON string), written once
/// in the transaction that accepts it.
pub const USER_INVITE_RECEIPTS_PREFIX: &str = "services/control_panel/user_invite_receipts";

pub fn valid_user_invite_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `services/control_panel/user_invites/<invite_id>`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserInviteRecord {
    pub invite_id: String,
    pub created_by: String,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_did: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_email: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bind_existing: bool,
    /// A password invitation (no DID, no Google): the digest of the secret its link carries.
    /// Whoever opens the link sets the reserved account's display name and first password.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_secret_digest: Option<String>,
    pub default_user_type: UserType,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_user_id: Option<String>,
}

pub const DID_BINDING_PREFIX: &str = "services/control_panel/did_bindings";

/// A DID of another Zone an administrator bound to an account of this Zone (UserType.md §3.1,
/// `user.did_binding.add` / `user.create` with `bound_did`): that Zone still proves the DID with
/// its own device's signature, and verify-hub then signs it in as the account (for now only to
/// AICC, the cross-Zone target `aicc`). The login mapping itself is the
/// `native_login_binding_key(did)` record; this one keeps the DID so the binding can be listed
/// and removed. Unlike an invitation, nothing requires the DID's OwnerDocument to name this Zone.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DidBindingRecord {
    pub did: String,
    pub user_id: String,
    pub created_by: String,
    pub created_at: u64,
}

/// `services/control_panel/did_bindings/<sha256(did)>`, the same digest as the login mapping.
pub fn did_binding_key(did: &str) -> String {
    let login_key = native_login_binding_key(did);
    let digest = login_key.rsplit('/').next().unwrap_or_default();
    format!("{DID_BINDING_PREFIX}/{digest}")
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct FederationConsent {
    pub granted_at: u64,
    pub profile_scope: u32,
}

/// `users/<id>/federation_app_consents`: `<client zone DID>|<App canonical key>` → consent.
pub type FederationConsents = std::collections::BTreeMap<String, FederationConsent>;

pub fn federation_consents_key(user_id: &str) -> String {
    format!("users/{user_id}/federation_app_consents")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::kRPC::RPCSessionTokenType;
    use std::collections::HashMap;

    fn token() -> RPCSessionToken {
        RPCSessionToken {
            token_type: RPCSessionTokenType::Normal,
            appid: None,
            jti: None,
            aud: None,
            sub: Some("carol".to_string()),
            token: None,
            iss: None,
            exp: None,
            sudo: false,
            extra: HashMap::new(),
        }
    }

    #[test]
    fn ceilings_by_principal_and_intersection_never_widen() {
        assert!(!SessionCeiling::for_user_type(UserType::User).restricted);
        let limited = SessionCeiling::for_user_type(UserType::Limited);
        assert!(limited.allows(SessionScope::AccountSelf));
        let external = SessionCeiling::external();
        assert!(!external.allows(SessionScope::AccountSelf));
        assert_eq!(limited.intersect(&external), external);
        // An upgraded Limited account keeps its restricted ceiling.
        assert_eq!(
            limited.intersect(&SessionCeiling::for_user_type(UserType::User)),
            limited
        );
        // A downgraded User narrows to Limited.
        assert_eq!(SessionCeiling::unrestricted().intersect(&limited), limited);
    }

    #[test]
    fn ceiling_claims_round_trip_and_fail_closed() {
        let mut t = token();
        bind_token_ceiling(&mut t, &SessionCeiling::external());
        assert_eq!(
            token_session_ceiling(&t).unwrap(),
            SessionCeiling::external()
        );
        bind_token_ceiling(&mut t, &SessionCeiling::unrestricted());
        assert!(!t.extra.contains_key(TOKEN_RESTRICTED_CLAIM));
        assert_eq!(
            token_session_ceiling(&t).unwrap(),
            SessionCeiling::unrestricted()
        );

        t.extra
            .insert(TOKEN_RESTRICTED_CLAIM.into(), Value::Bool(true));
        assert!(token_session_ceiling(&t).is_err());
        t.extra.insert(
            TOKEN_SCOPES_CLAIM.into(),
            serde_json::json!(["msg_group", "bogus"]),
        );
        assert!(token_session_ceiling(&t).is_err());
        t.extra
            .insert(TOKEN_RESTRICTED_CLAIM.into(), Value::String("yes".into()));
        assert!(token_session_ceiling(&t).is_err());
        let mut scoped_unrestricted = token();
        scoped_unrestricted
            .extra
            .insert(TOKEN_SCOPES_CLAIM.into(), serde_json::json!(["msg_group"]));
        assert!(token_session_ceiling(&scoped_unrestricted).is_err());
    }

    #[test]
    fn denial_round_trips_through_the_rpc_error_code() {
        let denial =
            AccessDenial::new(DenyReason::ResourceGrantMissing).at("aiworkspace", "doc.read");
        let error = denial.clone().into_rpc_error();
        assert_eq!(error.detail().unwrap().code, ACCESS_DENIED_ERROR_CODE);
        assert_eq!(AccessDenial::from_rpc_error(&error), Some(denial));
        assert_eq!(
            AccessDenial::from_rpc_error(&RPCErrors::NoPermission("x".into())),
            None
        );
        let wire = serde_json::to_value(AccessDenial::new(DenyReason::ZoneMethodDisabled)).unwrap();
        assert_eq!(wire["adjust"]["party"], "admin");
        assert_eq!(wire["adjust"]["location"], "cp:sso_settings");
        let wire = serde_json::to_value(AccessDenial::new(DenyReason::CredentialState)).unwrap();
        assert_eq!(wire["adjust"]["party"], "self");
    }

    #[test]
    fn entry_methods_intersect_zone_switches() {
        let methods = EntryMethods {
            oauth: false,
            guest: true,
            password: false,
            self_register: true,
            did_login: true,
        };
        let settings = SsoSettings {
            did_login_enabled: false,
            ..SsoSettings::default()
        };
        let (effective, closed) = methods.effective(&settings);
        assert!(effective.guest && effective.self_register && effective.password);
        assert!(!effective.did_login);
        assert_eq!(closed, vec![EntryMethod::DidLogin]);
        assert!(effective.allows_session(Some(AuthMethod::Password)));
        assert!(!effective.allows_session(Some(AuthMethod::DidFederation)));

        let register_only = EntryMethods {
            self_register: true,
            ..EntryMethods::default()
        };
        let closed_zone = SsoSettings {
            self_register_enabled: false,
            ..SsoSettings::default()
        };
        let (effective, closed) = register_only.effective(&closed_zone);
        assert!(!effective.self_register && effective.password);
        assert_eq!(closed, vec![EntryMethod::SelfRegister]);
        assert!(effective.allows_session(Some(AuthMethod::Password)));
    }

    #[test]
    fn a_self_hosted_owner_is_its_own_canonical_zone() {
        let key: jsonwebtoken::jwk::Jwk = serde_json::from_value(serde_json::json!({
            "kty": "OKP", "crv": "Ed25519", "x": "qJdNEtscIYwTo-I0K7iPEt_UZdBDRd4r16jdBfNR0tM"
        }))
        .unwrap();
        let alice = name_lib::DID::new("bns", "alice");
        let mut owner =
            name_lib::OwnerDocument::new(alice.clone(), "alice".into(), "Alice".into(), key);
        assert_eq!(owner_canonical_zone(&owner), alice);
        let charlie_me = name_lib::DID::new("web", "charlie.me");
        owner.set_default_zone_did(charlie_me.clone());
        assert_eq!(owner_canonical_zone(&owner), charlie_me);
    }

    #[test]
    fn sso_settings_default_on_and_jump_falls_back() {
        let settings: SsoSettings = serde_json::from_str("{}").unwrap();
        assert!(settings.self_register_enabled && settings.did_login_enabled);
        assert_eq!(settings.effective_jump_base_url(), DEFAULT_JUMP_BASE_URL);
        let custom: SsoSettings =
            serde_json::from_str(r#"{"jump_base_url":"https://jump.example"}"#).unwrap();
        assert_eq!(custom.public_config().jump_base_url, "https://jump.example");
    }

    fn invite(now: u64) -> ExclusiveInvite {
        ExclusiveInvite {
            invite_id: "ei-1".into(),
            user_id: "acme-c1".into(),
            issuer: InviteIssuer::User {
                user_id: "devtest".into(),
            },
            channel: InviteChannel {
                kind: "email".into(),
                target_hint: "a***@acme.com".into(),
            },
            resource: None,
            resource_state: InviteResourceState::None,
            return_path: "/messagehub".into(),
            state: InviteState::Active,
            credential: InviteCredential {
                version: 1,
                digest: invite_secret_digest("secret"),
                issued_at: now,
                expires_at: now + EXCLUSIVE_INVITE_TTL_SECS,
                state: InviteCredentialState::Active,
                kind: InviteCredentialKind::Link,
            },
            resend: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn invite_credential_decisions_follow_the_contract_order() {
        let now = 1_000;
        let good = invite_secret_digest("secret");
        let mut record = invite(now);
        assert!(record.check_credential(&good, now + 10).is_ok());
        // Reusable within the TTL: a second presentation still works.
        assert!(record.check_credential(&good, now + 3600).is_ok());
        assert_eq!(
            record.check_credential(&good, now + EXCLUSIVE_INVITE_TTL_SECS + 1),
            Err(InviteLoginRefusal::Expired)
        );
        assert_eq!(
            record.check_credential(&invite_secret_digest("other"), now),
            Err(InviteLoginRefusal::LinkReplaced)
        );
        record.credential.state = InviteCredentialState::ConsumedByPassword;
        assert_eq!(
            record.check_credential(&good, now),
            Err(InviteLoginRefusal::PasswordRequired)
        );
        record.state = InviteState::Revoked;
        assert_eq!(
            record.check_credential(&good, now),
            Err(InviteLoginRefusal::Revoked)
        );
        assert_eq!(
            InviteLoginRefusal::Expired.denial().reason,
            DenyReason::CredentialState
        );
    }
}
