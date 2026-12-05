//! AICC as a Provider of another AICC, and API Tokens
//! (notepads/aicc-zone-aicc-provider-todo.md, design/aicc/aicc_user_policy.md §8).
//!
//! An API Token is issued and checked by AICC itself. A group token is an
//! independent user with a quota policy reference and its own
//! Credit account `token:<id>`. A sub-account token is issued under a user's
//! own name: it charges the user and may only narrow the user's policy.
//! Callers that come through an API Token or a cross-Zone login are external
//! callers: they call exact models only, never stream, and AICC never routes
//! for them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ApiType, ModelCreditPrice, ProtocolExecutionMode};

pub mod api_token_methods {
    pub const API_TOKEN_CREATE: &str = "api_token.create";
    pub const API_TOKEN_LIST: &str = "api_token.list";
    pub const API_TOKEN_REVOKE: &str = "api_token.revoke";

    pub fn is_api_token_method(method: &str) -> bool {
        matches!(method, API_TOKEN_CREATE | API_TOKEN_LIST | API_TOKEN_REVOKE)
    }
}

/// Version of the AICC contract another AICC (or a protocol client) relies
/// on: the inference methods, the Provider view, `artifact/open` and the
/// protocol servers. From the 0.7.0 release on these only grow (new methods,
/// optional request fields, response fields, enum values); each change after
/// the release adds one.
pub const AICC_CONTRACT_VERSION: u32 = 1;
/// Reserved top-level kRPC parameter: the contract version of the calling
/// AICC. Taken out by `AiccServerHandler` like `on_behalf_of`; absent means 1.
pub const AICC_CONTRACT_VERSION_PARAM: &str = "aicc_contract_version";

/// `bkai_<token_id>_<secret>`.
pub const AICC_API_TOKEN_PREFIX: &str = "bkai_";
/// Length of a token id (lowercase hex).
pub const AICC_API_TOKEN_ID_LEN: usize = 16;
/// Length of a token secret (lowercase hex of 32 random bytes).
pub const AICC_API_TOKEN_SECRET_LEN: usize = 64;

/// A token id: [`AICC_API_TOKEN_ID_LEN`] lowercase hex digits.
pub fn valid_api_token_id(token_id: &str) -> bool {
    token_id.len() == AICC_API_TOKEN_ID_LEN
        && token_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// `(token_id, secret)` of a presented `bkai_…` token; `None` for anything
/// else (a session token, a malformed key).
pub fn parse_api_token(token: &str) -> Option<(&str, &str)> {
    let (token_id, secret) = token.strip_prefix(AICC_API_TOKEN_PREFIX)?.split_once('_')?;
    (valid_api_token_id(token_id)
        && secret.len() == AICC_API_TOKEN_SECRET_LEN
        && secret.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then_some((token_id, secret))
}

pub fn format_api_token(token_id: &str, secret: &str) -> String {
    format!("{AICC_API_TOKEN_PREFIX}{token_id}_{secret}")
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ApiTokenKind {
    /// Issued by an administrator with its own Credit account.
    Group,
    /// Issued under a user's name; charges that user.
    SubAccount,
}

impl ApiTokenKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Group => "group",
            Self::SubAccount => "sub_account",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "group" => Some(Self::Group),
            "sub_account" => Some(Self::SubAccount),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApiTokenState {
    Active,
    Expired,
    Revoked,
    /// A policy-issued token without an active assignment, a legacy group token
    /// with a missing group, or a sub-account token whose owner cannot issue tokens.
    Suspended,
}

/// An API Token as listed; never carries the secret.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ApiTokenView {
    pub token_id: String,
    pub kind: ApiTokenKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_id: Option<String>,
    /// The group of an older group-issued token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    /// The account of a sub-account token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_user_id: Option<String>,
    pub name: String,
    pub created_by: String,
    pub created_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at_ms: Option<i64>,
    pub state: ApiTokenState,
    /// Credit balance of a group token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<String>,
}

impl ApiTokenView {
    /// The policy subject (and, for a group token, the Credit account).
    pub fn subject(&self) -> String {
        format!("token:{}", self.token_id)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApiTokenCreateRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ApiTokenKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    /// A group token for this user group (administrators only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    /// A sub-account token of this account; defaults to the caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ApiTokenCreateResponse {
    pub token: ApiTokenView,
    /// The full `bkai_…` key. Shown this once; AICC keeps only its hash.
    pub api_key: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApiTokenListRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    /// Also list revoked tokens.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_revoked: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ApiTokenListResponse {
    pub tokens: Vec<ApiTokenView>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApiTokenRevokeRequest {
    pub token_id: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ApiTokenRevokeResponse {
    pub token: ApiTokenView,
}

/// One execution path of a model in the Provider view.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AiccProviderViewOperation {
    pub api_type: ApiType,
    /// What the upstream can serve; an external caller may use every mode
    /// but `stream`.
    pub execution_modes: Vec<ProtocolExecutionMode>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiccProviderViewAvailability {
    Available,
    /// Its Provider is disabled, marked faulty or unhealthy right now.
    Unavailable,
}

/// One exact model an external caller may use.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AiccProviderViewModel {
    /// The upstream's exact model (`provider_model_id[:variant]@instance`).
    pub exact_model: String,
    pub provider_instance_name: String,
    pub provider_model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// Model Driver identity of the model: the downstream matches it against
    /// its own Model Driver directory and never guesses from the name.
    pub model_driver_id: String,
    pub origin_model_id: String,
    pub api_types: Vec<ApiType>,
    pub operations: Vec<AiccProviderViewOperation>,
    /// Resolved capabilities of the exact model (feature → value).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub capabilities: BTreeMap<String, Value>,
    /// Canonical request fields the exact model maps (path → mapping).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub canonical_fields: BTreeMap<String, Value>,
    /// Video output facts of a video model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<Value>,
    /// The caller's Credit price.
    pub credit_price: ModelCreditPrice,
    pub availability: AiccProviderViewAvailability,
}

/// `models.list` with `view: "provider"`: what a downstream AICC lists as
/// the models of an upstream AICC. Only exact models the caller may use
/// (visible and priced or free); never usecases, never models the upstream
/// itself gets from another AICC.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AiccProviderView {
    pub contract_version: u32,
    /// Changes whenever the listed models or their prices change.
    pub revision: String,
    pub models: Vec<AiccProviderViewModel>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_tokens_parse_only_their_own_format() {
        let id = "0123456789abcdef";
        let secret = "ab".repeat(32);
        let token = format_api_token(id, &secret);
        assert_eq!(parse_api_token(&token), Some((id, secret.as_str())));
        for invalid in [
            "bkai_0123456789abcdef".to_string(),
            format!("bkai_0123456789ABCDEF_{secret}"),
            format!("bkai_0123456789abcde_{secret}"),
            format!("bkai_0123456789abcdef_{}", &secret[1..]),
            format!("bk_0123456789abcdef_{secret}"),
            "eyJhbGciOiJFZERTQSJ9.e30.sig".to_string(),
        ] {
            assert_eq!(parse_api_token(&invalid), None, "{invalid}");
        }
        assert!(api_token_methods::is_api_token_method("api_token.list"));
        assert!(!api_token_methods::is_api_token_method("api_token.rotate"));
    }
}
