//! `api_token.*` (design/aicc/aicc_user_policy.md §8): AICC issues and checks
//! its own API Tokens. A group token is an independent user `token:<id>`; a
//! sub-account token belongs to a user and charges that user.

use super::identity::{aicc_rpc_error, api_token_secret_hash};
use super::policy::PolicyService;
use super::*;
use crate::policy::{Evaluator, PolicyPrincipal};
use crate::storage::ApiTokenRecord;
use buckyos_api::{
    api_token_methods, format_api_token, format_credit_micro, ApiTokenCreateRequest,
    ApiTokenCreateResponse, ApiTokenKind, ApiTokenListRequest, ApiTokenListResponse,
    ApiTokenRevokeRequest, ApiTokenRevokeResponse, ApiTokenState, ApiTokenView, PolicySubject, UserType,
    AICC_API_TOKEN_ID_LEN, AICC_API_TOKEN_SECRET_LEN,
};
use rand::RngCore;

const MAX_TOKEN_NAME_LEN: usize = 100;

fn random_hex(len: usize) -> String {
    let mut bytes = vec![0u8; len / 2];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn invalid(message: impl Into<String>) -> RPCErrors {
    aicc_rpc_error(AiccErrorCode::InvalidRequest, message)
}

fn denied(message: &'static str) -> RPCErrors {
    aicc_rpc_error(AiccErrorCode::PolicyDenied, message)
}

fn unavailable() -> RPCErrors {
    super::policy::unavailable_error("api_token", now_ms() as i64).to_krpc_error()
}

impl PolicyService {
    pub(crate) async fn handle_api_token(
        &self,
        caller: &AuthorizedCaller,
        method: &str,
        params: Value,
        inventory: &crate::policy::Inventory,
    ) -> Result<Value, RPCErrors> {
        if caller.is_external() || !matches!(
            caller.principal,
            CallerPrincipal::Account { .. } | CallerPrincipal::System { .. }
        ) {
            return Err(denied("API keys are managed by the accounts of this Zone"));
        }
        fn parse<T: DeserializeOwned>(params: Value, method: &str) -> Result<T, RPCErrors> {
            serde_json::from_value(params).map_err(|error| {
                RPCErrors::ParseRequestError(format!("invalid {method} request: {error}"))
            })
        }
        let value = match method {
            api_token_methods::API_TOKEN_CREATE => serde_json::to_value(
                self.create_token(caller, parse(params, method)?, inventory)
                    .await?,
            ),
            api_token_methods::API_TOKEN_LIST => {
                serde_json::to_value(self.list_tokens(caller, parse(params, method)?).await?)
            }
            api_token_methods::API_TOKEN_REVOKE => {
                serde_json::to_value(self.revoke_token(caller, parse(params, method)?).await?)
            }
            _ => return Err(RPCErrors::UnknownMethod(method.to_string())),
        };
        value.map_err(to_rpc_error)
    }

    fn manages_tokens(caller: &AuthorizedCaller) -> bool {
        caller.is_admin() || matches!(caller.principal, CallerPrincipal::System { .. })
    }

    async fn create_token(
        &self,
        caller: &AuthorizedCaller,
        request: ApiTokenCreateRequest,
        inventory: &crate::policy::Inventory,
    ) -> Result<ApiTokenCreateResponse, RPCErrors> {
        let name = request.name.trim().to_string();
        if name.is_empty() || name.chars().count() > MAX_TOKEN_NAME_LEN {
            return Err(invalid("an API key needs a name of at most 100 characters"));
        }
        let now = now_ms() as i64;
        if request.expires_at_ms.is_some_and(|expires| expires <= now) {
            return Err(invalid("the expiry time has already passed"));
        }
        if request.kind.is_some() && request.policy_id.is_none() {
            return Err(invalid("choose a quota policy for this API key"));
        }
        if request.policy_id.is_some() && request.group_id.is_some() {
            return Err(invalid(
                "a policy-based API key cannot also name a user group",
            ));
        }
        let (kind, group_id, owner_user_id) = match (&request.group_id, &request.user_id) {
            (Some(_), Some(_)) => {
                return Err(invalid("an API key is for a user group or for a user, not both"))
            }
            (Some(group_id), None) => {
                if !Self::manages_tokens(caller) {
                    return Err(denied("only an administrator may issue a group API key"));
                }
                if !self.directory().defined_groups().await?.contains(group_id) {
                    return Err(invalid("the user group does not exist"));
                }
                (ApiTokenKind::Group, Some(group_id.clone()), None)
            }
            (None, _) if request.kind == Some(ApiTokenKind::Group) => {
                if !Self::manages_tokens(caller) {
                    return Err(denied(
                        "only an administrator may issue an independent API key",
                    ));
                }
                if request.user_id.is_some() {
                    return Err(invalid("an independent key has its own account"));
                }
                (ApiTokenKind::Group, None, None)
            }
            (None, user_id) => {
                let owner = user_id.clone().unwrap_or_else(|| caller.user_id.clone());
                if owner != caller.user_id && !Self::manages_tokens(caller) {
                    return Err(denied("an API key of another user needs an administrator"));
                }
                let account = self
                    .directory()
                    .account(&owner)
                    .await?
                    .filter(|account| account.active && account.user_type != UserType::Root)
                    .ok_or_else(|| invalid("the user is not an active account of this Zone"))?;
                if owner == caller.user_id && !Self::manages_tokens(caller) {
                    let principal = PolicyPrincipal::account(
                        account.user_id.clone(),
                        account.user_type,
                        account.groups.clone(),
                    );
                    let policies = self.stored_policies().await?;
                    if !Evaluator::new(&policies, &principal, None).provider_access().0 {
                        return Err(denied(
                            "your AI policy does not allow your own API keys; ask an administrator",
                        ));
                    }
                }
                (ApiTokenKind::SubAccount, None, Some(owner))
            }
        };
        let token_id = random_hex(AICC_API_TOKEN_ID_LEN);
        let secret = random_hex(AICC_API_TOKEN_SECRET_LEN);
        let record = ApiTokenRecord {
            token_id: token_id.clone(),
            kind,
            group_id,
            owner_user_id,
            name,
            policy_required: request.policy_id.is_some(),
            secret_hash: api_token_secret_hash(&secret),
            created_by: caller.user_id.clone(),
            created_at_ms: now,
            expires_at_ms: request.expires_at_ms,
            revoked_at_ms: None,
            last_used_at_ms: None,
        };
        let binding = match request.policy_id.as_deref() {
            Some(id) => Some(
                self.new_token_assignment(caller, id, &token_id, kind, inventory)
                    .await?,
            ),
            None => None,
        };
        let view = self
            .token_view(record.clone(), now, request.policy_id)
            .await?;
        self.storage()
            .issue_api_token(&record, binding)
            .await
            .map_err(super::policy::write_error)?;
        Ok(ApiTokenCreateResponse {
            token: view,
            api_key: format_api_token(&token_id, &secret),
        })
    }

    async fn list_tokens(
        &self,
        caller: &AuthorizedCaller,
        request: ApiTokenListRequest,
    ) -> Result<ApiTokenListResponse, RPCErrors> {
        let manages = Self::manages_tokens(caller);
        if !manages
            && (request.group_id.is_some()
                || request
                    .user_id
                    .as_ref()
                    .is_some_and(|user_id| user_id != &caller.user_id))
        {
            return Err(denied("only an administrator may list API keys of others"));
        }
        let now = now_ms() as i64;
        let records = self.storage().api_tokens().await.map_err(|_| unavailable())?;
        let mut tokens = Vec::new();
        for record in records {
            let mine = record.kind == ApiTokenKind::SubAccount
                && record.owner_user_id.as_deref() == Some(caller.user_id.as_str());
            if !(manages || mine)
                || (!request.include_revoked && record.revoked_at_ms.is_some())
                || request
                    .group_id
                    .as_ref()
                    .is_some_and(|group| record.group_id.as_ref() != Some(group))
                || request
                    .user_id
                    .as_ref()
                    .is_some_and(|user| record.owner_user_id.as_ref() != Some(user))
            {
                continue;
            }
            tokens.push(self.token_view(record, now, None).await?);
        }
        Ok(ApiTokenListResponse { tokens })
    }

    async fn revoke_token(
        &self,
        caller: &AuthorizedCaller,
        request: ApiTokenRevokeRequest,
    ) -> Result<ApiTokenRevokeResponse, RPCErrors> {
        let record = self
            .storage()
            .api_token(&request.token_id)
            .await
            .map_err(|_| unavailable())?
            .ok_or_else(|| invalid("the API key was not found"))?;
        let mine = record.kind == ApiTokenKind::SubAccount
            && record.owner_user_id.as_deref() == Some(caller.user_id.as_str());
        if !(Self::manages_tokens(caller) || mine) {
            return Err(invalid("the API key was not found"));
        }
        let now = now_ms() as i64;
        let record = self
            .storage()
            .revoke_api_token(&request.token_id, now)
            .await
            .map_err(|_| unavailable())?
            .ok_or_else(|| invalid("the API key was not found"))?;
        Ok(ApiTokenRevokeResponse {
            token: self.token_view(record, now, None).await?,
        })
    }

    async fn token_view(
        &self,
        record: ApiTokenRecord,
        now: i64,
        issuing_policy: Option<String>,
    ) -> Result<ApiTokenView, RPCErrors> {
        let subject = PolicySubject::Token(record.token_id.clone()).to_string();
        let state = if record.revoked_at_ms.is_some() {
            ApiTokenState::Revoked
        } else if record.expires_at_ms.is_some_and(|expires| expires <= now) {
            ApiTokenState::Expired
        } else if record.policy_required
            && issuing_policy.is_none()
            && !self
                .storage()
                .token_has_enabled_assignment(&record.token_id)
                .await
                .map_err(|_| unavailable())?
        {
            ApiTokenState::Suspended
        } else if self.token_usable(&record).await? {
            ApiTokenState::Active
        } else {
            ApiTokenState::Suspended
        };
        let balance = match record.kind {
            ApiTokenKind::Group => Some(format_credit_micro(
                self.storage()
                    .credit_balance(&subject)
                    .await
                    .map_err(|_| unavailable())?
                    .0,
            )),
            ApiTokenKind::SubAccount => None,
        };
        let policy_id = match issuing_policy {
            Some(id) => Some(id),
            None => self
                .storage()
                .token_policy_id(&record.token_id)
                .await
                .map_err(|_| unavailable())?,
        };
        Ok(ApiTokenView {
            policy_id,
            token_id: record.token_id,
            kind: record.kind,
            group_id: record.group_id,
            owner_user_id: record.owner_user_id,
            name: record.name,
            created_by: record.created_by,
            created_at_ms: record.created_at_ms,
            expires_at_ms: record.expires_at_ms,
            revoked_at_ms: record.revoked_at_ms,
            last_used_at_ms: record.last_used_at_ms,
            state,
            balance,
        })
    }

    /// A legacy group-issued token needs its group; a sub-account token an active owner
    /// whose `provider_access` is on.
    async fn token_usable(&self, record: &ApiTokenRecord) -> Result<bool, RPCErrors> {
        match record.kind {
            ApiTokenKind::Group => Ok(match record.group_id.as_deref() {
                Some(group) => self.directory().defined_groups().await?.contains(group),
                None => true,
            }),
            ApiTokenKind::SubAccount => {
                let Some(account) = self
                    .directory()
                    .account(record.owner_user_id.as_deref().unwrap_or_default())
                    .await?
                    .filter(|account| account.active && account.user_type != UserType::Root)
                else {
                    return Ok(false);
                };
                let mut principal =
                    PolicyPrincipal::account(account.user_id, account.user_type, account.groups);
                principal.sub_token = Some(record.token_id.clone());
                let policies = self.stored_policies().await?;
                Ok(Evaluator::new(&policies, &principal, None).provider_access().0)
            }
        }
    }
}
