use std::collections::HashMap;
use std::fmt::{Debug, Display, Formatter};

use buckyos_kit::{buckyos_get_unix_timestamp, get_buckyos_system_etc_dir};
use kRPC::{RPCSessionToken, RPCSessionTokenType};
use reqwest::{Client, RequestBuilder, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{load_local_device_private_key, load_local_node_identity_config};

const SN_DEVICE_LOGIN_TOKEN_TTL_SECS: u64 = 15 * 60;

#[derive(Clone, Deserialize, Eq, PartialEq)]
pub struct SnUserSession {
    pub session_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
    pub refresh_expires_in: u64,
    pub sso_nonce: Option<u64>,
}

impl Debug for SnUserSession {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SnUserSession")
            .field("expires_in", &self.expires_in)
            .field("refresh_expires_in", &self.refresh_expires_in)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
pub struct SnAiTokenSummary {
    pub unit: String,
    pub balance: String,
}

#[derive(Debug)]
pub struct SnUserLoginError {
    retryable: bool,
    status_code: Option<u16>,
    message: String,
}

impl SnUserLoginError {
    fn fatal(message: impl Into<String>) -> Self {
        Self {
            retryable: false,
            status_code: None,
            message: message.into(),
        }
    }

    fn retryable(message: impl Into<String>) -> Self {
        Self {
            retryable: true,
            status_code: None,
            message: message.into(),
        }
    }

    pub fn is_retryable(&self) -> bool {
        self.retryable
    }

    pub fn status_code(&self) -> Option<u16> {
        self.status_code
    }
}

impl Display for SnUserLoginError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message.as_str())
    }
}

impl std::error::Error for SnUserLoginError {}

#[derive(Serialize)]
struct SnUserLoginRequest<'a> {
    device_token: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    redirect_url: Option<&'a str>,
}

#[derive(Deserialize)]
struct SnUserLoginEnvelope {
    code: i64,
    data: Option<SnUserSession>,
}

pub fn generate_sn_user_device_token(
    user_name: &str,
    appid: &str,
) -> Result<String, SnUserLoginError> {
    let user_name = user_name.trim();
    if user_name.is_empty() {
        return Err(SnUserLoginError::fatal("SN user name is empty"));
    }
    let node_identity_path = get_buckyos_system_etc_dir().join("node_identity.json");
    let node_identity = load_local_node_identity_config(node_identity_path.as_path())
        .map_err(|err| SnUserLoginError::fatal(format!("load node identity failed: {err}")))?;
    let private_key = load_local_device_private_key(&node_identity.device_did)
        .map_err(|err| SnUserLoginError::fatal(format!("load device private key failed: {err}")))?;
    generate_sn_user_device_token_with_identity(
        user_name,
        appid,
        node_identity.device_name.as_str(),
        &private_key,
        buckyos_get_unix_timestamp(),
    )
}

fn generate_sn_user_device_token_with_identity(
    user_name: &str,
    appid: &str,
    device_name: &str,
    private_key: &jsonwebtoken::EncodingKey,
    now: u64,
) -> Result<String, SnUserLoginError> {
    let appid = appid.trim();
    if appid.is_empty() {
        return Err(SnUserLoginError::fatal("SN app ID is empty"));
    }
    let device_name = device_name.trim();
    if device_name.is_empty() {
        return Err(SnUserLoginError::fatal("SN device name is empty"));
    }
    RPCSessionToken {
        token_type: RPCSessionTokenType::JWT,
        token: None,
        aud: None,
        exp: Some(now.saturating_add(SN_DEVICE_LOGIN_TOKEN_TTL_SECS)),
        iss: Some(device_name.to_string()),
        jti: None,
        sub: Some(user_name.to_string()),
        appid: Some(appid.to_owned()),
        sudo: false,
        extra: HashMap::new(),
    }
    .generate_jwt(None, private_key)
    .map_err(|err| SnUserLoginError::fatal(format!("generate SN device token failed: {err}")))
}

fn sn_https_url(value: &str) -> Result<Url, SnUserLoginError> {
    Url::parse(value)
        .ok()
        .filter(|url| {
            url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
        })
        .ok_or_else(|| SnUserLoginError::fatal("invalid SN HTTPS URL"))
}

async fn request_sn_json<T: DeserializeOwned>(
    request: RequestBuilder,
) -> Result<T, SnUserLoginError> {
    let response = request
        .send()
        .await
        .map_err(|_| SnUserLoginError::retryable("SN request failed"))?;
    read_sn_response(response).await
}

async fn read_sn_response<T: DeserializeOwned>(
    mut response: reqwest::Response,
) -> Result<T, SnUserLoginError> {
    let status = response.status();
    if !status.is_success() {
        return Err(SnUserLoginError {
            retryable: status.is_server_error() || status.as_u16() == 429,
            status_code: Some(status.as_u16()),
            message: format!("SN request failed with status {}", status.as_u16()),
        });
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| SnUserLoginError::retryable("read SN response failed"))?
    {
        if body.len() + chunk.len() > 64 * 1024 {
            return Err(SnUserLoginError::fatal("SN response too large"));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| SnUserLoginError::fatal("invalid SN response"))
}

pub async fn login_sn_user_by_device_token(
    client: &Client,
    login_url: &str,
    device_token: &str,
    redirect_url: Option<&str>,
) -> Result<SnUserSession, SnUserLoginError> {
    let login_url = sn_https_url(login_url)?;
    if let Some(redirect) = redirect_url {
        if sn_https_url(redirect)?.origin() != login_url.origin() {
            return Err(SnUserLoginError::fatal("invalid SN redirect origin"));
        }
    }
    let envelope: SnUserLoginEnvelope =
        request_sn_json(client.post(login_url).json(&SnUserLoginRequest {
            device_token,
            redirect_url,
        }))
        .await?;
    envelope.into_session()
}

impl SnUserLoginEnvelope {
    fn into_session(self) -> Result<SnUserSession, SnUserLoginError> {
        if self.code != 0 {
            return Err(SnUserLoginError::fatal("SN user login rejected"));
        }
        let session = self
            .data
            .ok_or_else(|| SnUserLoginError::fatal("SN user login response has no data"))?;
        if session.session_token.trim().is_empty() || session.expires_in == 0 {
            return Err(SnUserLoginError::fatal(
                "SN user login response contains an invalid session",
            ));
        }
        Ok(session)
    }
}

pub async fn read_sn_ai_token_summary(
    client: &Client,
    sn_origin: &str,
    session_token: &str,
) -> Result<SnAiTokenSummary, SnUserLoginError> {
    let mut url = sn_https_url(sn_origin)?;
    url.set_path("/api/v1/credit/ai-token/summary");
    url.set_query(None);
    url.set_fragment(None);
    let summary: SnAiTokenSummary =
        request_sn_json(client.get(url).bearer_auth(session_token)).await?;
    if !summary.valid_balance() {
        return Err(SnUserLoginError::fatal("invalid SN AI token balance"));
    }
    Ok(summary)
}

impl SnAiTokenSummary {
    fn valid_balance(&self) -> bool {
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
        let value = self.balance.strip_prefix('-').unwrap_or(&self.balance);
        match (self.unit.as_str(), value.split_once('.')) {
            ("credit" | "cent", None) => digits(value),
            ("credit", Some((whole, fraction))) => {
                digits(whole) && digits(fraction) && fraction.len() <= 6
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
    use name_lib::generate_ed25519_key_pair;
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Debug, Deserialize)]
    struct DeviceClaims {
        iss: String,
        sub: String,
        appid: String,
        exp: u64,
        aud: Option<String>,
    }

    #[test]
    fn device_token_matches_sn_user_login_contract() {
        let (private_pem, public_jwk) = generate_ed25519_key_pair();
        let private_key = jsonwebtoken::EncodingKey::from_ed_pem(private_pem.as_bytes()).unwrap();
        let token = generate_sn_user_device_token_with_identity(
            "alice",
            "control-panel",
            "ood1",
            &private_key,
            1_000,
        )
        .unwrap();
        assert_eq!(decode_header(token.as_str()).unwrap().alg, Algorithm::EdDSA);
        let public_x = public_jwk
            .get("x")
            .and_then(serde_json::Value::as_str)
            .unwrap();
        let key = DecodingKey::from_ed_components(public_x).unwrap();
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.validate_exp = false;
        validation.validate_aud = false;
        let claims = decode::<DeviceClaims>(token.as_str(), &key, &validation)
            .unwrap()
            .claims;
        assert_eq!(claims.iss, "ood1");
        assert_eq!(claims.sub, "alice");
        assert_eq!(claims.appid, "control-panel");
        assert_eq!(claims.exp, 1_900);
        assert_eq!(claims.aud, None);
    }

    #[test]
    fn request_only_asks_for_sso_when_opening_a_page() {
        let mut request = SnUserLoginRequest {
            device_token: "device",
            redirect_url: None,
        };
        assert_eq!(json!(request), json!({"device_token": "device"}));
        let target = "https://sn.example/billing/ai-token?from=desktop&lang=en";
        request.redirect_url = Some(target);
        assert_eq!(
            json!(request),
            json!({"device_token": "device", "redirect_url": target})
        );
    }

    #[test]
    fn reads_ordinary_and_sso_sessions_without_exposing_credentials_in_debug() {
        let mut response = json!({"code": 0, "data": {
            "session_token": "sensitive-session", "expires_in": 900,
            "refresh_token": "sensitive-refresh", "refresh_expires_in": 3600
        }});
        let session = serde_json::from_value::<SnUserLoginEnvelope>(response.clone())
            .unwrap()
            .into_session()
            .unwrap();
        assert_eq!(session.sso_nonce, None);
        response["data"]["sso_nonce"] = json!(9007199254740991u64);
        let session = serde_json::from_value::<SnUserLoginEnvelope>(response)
            .unwrap()
            .into_session()
            .unwrap();
        assert_eq!(session.sso_nonce, Some(9007199254740991));
        let debug = format!("{session:?}");
        assert!(!debug.contains("sensitive") && !debug.contains("9007199254740991"));
    }

    #[tokio::test]
    async fn rejects_unsafe_login_and_redirect_urls_before_sending() {
        let client = Client::new();
        let login = "https://sn.example/api/user/login_by_device_token";
        for target in [
            "http://sn.example/",
            "https://unrelated.example/",
            "https://sn.example:8443/",
            "https://user@sn.example/",
        ] {
            let err = login_sn_user_by_device_token(&client, login, "device", Some(target))
                .await
                .unwrap_err();
            assert!(!err.is_retryable());
            assert_eq!(err.status_code(), None);
        }
        assert!(sn_https_url("http://sn.example").is_err());
    }

    #[tokio::test]
    async fn invalid_responses_and_http_errors_do_not_echo_private_data() {
        for status in [200, 302, 404, 429, 503] {
            let response = http::Response::builder()
                .status(status)
                .body(r#"{"code":"sensitive"}"#)
                .unwrap();
            let error = read_sn_response::<SnUserLoginEnvelope>(response.into())
                .await
                .err()
                .unwrap();
            assert_eq!(error.status_code(), (status != 200).then_some(status));
            assert_eq!(error.is_retryable(), matches!(status, 429 | 503));
            assert!(!format!("{error} {error:?}").contains("sensitive"));
        }
        let rejected =
            serde_json::from_value::<SnUserLoginEnvelope>(json!({"code": 1, "msg": "sensitive"}))
                .unwrap()
                .into_session()
                .unwrap_err();
        assert!(!format!("{rejected} {rejected:?}").contains("sensitive"));
    }

    #[test]
    fn balance_matches_sn_decimal_and_legacy_unit_contracts() {
        for (unit, value, valid) in [
            ("credit", "-123456789012345678.123456", true),
            ("credit", "0", true),
            ("cent", "-100", true),
            ("cent", "12.00", false),
            ("credit", "1.1234567", false),
            ("credit", "NaN", false),
            ("credit", "1e10", false),
            ("credit", "-", false),
            ("unknown", "0", false),
        ] {
            let summary: SnAiTokenSummary = serde_json::from_value(json!({
                "unit": unit, "balance": value, "last_budget_synced_at": null
            }))
            .unwrap();
            assert_eq!(summary.valid_balance(), valid);
            assert_eq!(json!(summary), json!({"unit": unit, "balance": value}));
        }
    }
}
