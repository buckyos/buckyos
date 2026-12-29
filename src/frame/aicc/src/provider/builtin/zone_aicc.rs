//! Known Provider `zone-aicc`: another BuckyOS AICC
//! (notepads/aicc-zone-aicc-provider-todo.md §4.4, §4.6, §4.7, §4.11).
//!
//! Discovery `aicc-models` reads the upstream's Provider view; dynamic login
//! `zone-aicc` signs in to the upstream as this Zone's owner with the node's
//! cross-Zone client, so the two Zones exchange no secret.
//!
//! The configured address is first asked `provider.profile`
//! (notepads/sn-aicc-provider-todo.md §3): an SN answers with the AICC that
//! serves this Zone, an ordinary AICC does not know the method and serves
//! itself.

use super::super::{
    validate_discovery, DiscoveredModel, DiscoveryContext, DynamicLoginContext,
    DynamicLoginCredentialResolver, ModelAvailability, ProviderDiscovery,
    ProviderDiscoverySnapshot, ProviderError, ProviderHealthState, ProviderResult,
    UpstreamProfile,
};
use crate::catalog::{ModelIdentity, Pricing};
use crate::protocol::aicc_krpc::{
    api_type_since, record_upstream_contract, UpstreamFailure, IMMEDIATE_API_TYPES,
};
use crate::protocol::{
    HttpBody, HttpRequest, HttpResponse, HttpTransport, ProtocolResultValue, ResolvedCredential,
};
use async_trait::async_trait;
use buckyos_api::{
    AiccErrorCode, AiccProviderView, AiccProviderViewAvailability, AiccProviderViewModel,
    CreditPriceState, CrossZoneClient, CrossZoneError, CrossZoneLoginError, ModelCreditPrice,
    Principal, ProtocolExecutionMode, SnProviderProfileResp, SnProviderState,
    AICC_CONTRACT_VERSION, AICC_CONTRACT_VERSION_PARAM,
};
use name_lib::DID;
use reqwest::header::{HeaderValue, CONTENT_TYPE};
use reqwest::{Method, StatusCode, Url};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::Duration;

pub(crate) const ZONE_AICC_PROVIDER_PROFILE_ID: &str = "zone-aicc";
/// `auth.login_profile` of a `zone-aicc` instance in mode L.
pub(crate) const ZONE_AICC_LOGIN_PROFILE: &str = "zone-aicc";
/// The verify-hub target service of the cross-Zone login.
const AICC_LOGIN_SERVICE: &str = "aicc";
const VIEW_RESPONSE_LIMIT: usize = 16 * 1024 * 1024;
/// The kRPC method an SN answers at `/kapi/aicc` (cyfs-gateway SN-API.md §11).
const PROVIDER_PROFILE_METHOD: &str = "provider.profile";
const PROFILE_RESPONSE_LIMIT: usize = 64 * 1024;

/// Who asks `provider.profile`: this Zone's owner, and towards the Zone's own
/// SN the device token that proves it. Any other address gets the DID only,
/// or it could present the token to the SN as this device.
pub(crate) struct ZoneUpstreamIdentity {
    owner: String,
    sn: Option<String>,
    device_token: Box<dyn Fn() -> Result<String, String> + Send + Sync>,
}

impl ZoneUpstreamIdentity {
    /// `zone_sn` is `ZoneDocument.sn`: a host, with a port or as an https
    /// origin when it is not the default one.
    pub(crate) fn new(
        owner: &DID,
        zone_sn: Option<&str>,
        device_token: impl Fn() -> Result<String, String> + Send + Sync + 'static,
    ) -> Self {
        let sn = zone_sn
            .map(str::trim)
            .filter(|sn| !sn.is_empty())
            .and_then(|sn| {
                if sn.contains("://") {
                    https_authority(sn)
                } else {
                    https_authority(&format!("https://{sn}"))
                }
            });
        Self {
            owner: owner.to_string(),
            sn,
            device_token: Box::new(device_token),
        }
    }

    pub(crate) fn is_zone_sn(base_url: &str) -> bool {
        installed_upstream_identity().is_some_and(|identity| identity.is_own_sn(base_url))
    }

    fn is_own_sn(&self, base_url: &str) -> bool {
        self.sn.is_some() && https_authority(base_url) == self.sn
    }
}

/// `host:port` of an https URL.
fn https_authority(url: &str) -> Option<String> {
    let url = Url::parse(url).ok().filter(|url| url.scheme() == "https")?;
    Some(format!(
        "{}:{}",
        url.host_str()?.trim_end_matches('.').to_ascii_lowercase(),
        url.port_or_known_default()?
    ))
}

static ZONE_UPSTREAM_IDENTITY: LazyLock<RwLock<Option<Arc<ZoneUpstreamIdentity>>>> =
    LazyLock::new(|| RwLock::new(None));

/// Installed once at startup (`run_service`) with the Zone document and the
/// node's device key; without it no address is asked and every instance is
/// served at its configured one.
pub(crate) fn install_zone_upstream_identity(identity: ZoneUpstreamIdentity) {
    if let Ok(mut current) = ZONE_UPSTREAM_IDENTITY.write() {
        *current = Some(Arc::new(identity));
    }
}

fn installed_upstream_identity() -> Option<Arc<ZoneUpstreamIdentity>> {
    ZONE_UPSTREAM_IDENTITY.read().ok()?.clone()
}

/// Why a cross-Zone session could not be had.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ZoneSessionError {
    /// The upstream has no active account bound to this Zone's owner, or does
    /// not let it use AICC: it has not opened anything for this Zone.
    NotOpened(String),
    /// The login itself was refused (assertion, custody, signature).
    Refused(String),
    /// The upstream could not be reached.
    Unreachable(String),
}

/// Session tokens of this Zone's owner at other Zones' AICC (cached and
/// refreshed by the source).
#[async_trait]
pub(crate) trait ZoneSessionSource: Send + Sync {
    async fn session_token(&self, host: &str) -> Result<String, ZoneSessionError>;
    /// The upstream refused the token: log in again on the next call.
    fn forget(&self, host: &str);
}

/// The node's `CrossZoneClient`, signing in as the Zone owner.
pub(crate) struct CrossZoneSessionSource {
    client: Arc<CrossZoneClient>,
    principal: Principal,
}

impl CrossZoneSessionSource {
    pub(crate) fn new(client: Arc<CrossZoneClient>, owner: DID) -> Self {
        Self {
            client,
            principal: Principal::new(owner),
        }
    }
}

pub(crate) fn zone_session_error(error: CrossZoneError) -> ZoneSessionError {
    match error {
        CrossZoneError::Auth {
            code:
                Some(
                    CrossZoneLoginError::AccountNotBound
                    | CrossZoneLoginError::AccountState
                    | CrossZoneLoginError::TargetNotAllowed,
                ),
            detail,
        } => ZoneSessionError::NotOpened(detail),
        CrossZoneError::Auth { detail, .. } => ZoneSessionError::Refused(detail),
        CrossZoneError::Transport(detail) | CrossZoneError::Unroutable(detail) => {
            ZoneSessionError::Unreachable(detail)
        }
        CrossZoneError::Target(error) => ZoneSessionError::Refused(error.to_string()),
    }
}

#[async_trait]
impl ZoneSessionSource for CrossZoneSessionSource {
    async fn session_token(&self, host: &str) -> Result<String, ZoneSessionError> {
        self.client
            .session_token_host(host, AICC_LOGIN_SERVICE, &self.principal)
            .await
            .map_err(zone_session_error)
    }

    fn forget(&self, host: &str) {
        self.client
            .forget_session_token_host(host, AICC_LOGIN_SERVICE, &self.principal);
    }
}

static ZONE_SESSION_SOURCE: LazyLock<RwLock<Option<Arc<dyn ZoneSessionSource>>>> =
    LazyLock::new(|| RwLock::new(None));

/// Installed once at startup (`run_service`) when the node's device key and
/// cross-Zone client are available; without it mode L cannot log in.
pub(crate) fn install_zone_session_source(source: Arc<dyn ZoneSessionSource>) {
    if let Ok(mut current) = ZONE_SESSION_SOURCE.write() {
        *current = Some(source);
    }
}

pub(crate) fn install_cross_zone_login(client: Arc<CrossZoneClient>, owner: DID) {
    install_zone_session_source(Arc::new(CrossZoneSessionSource::new(client, owner)));
}

fn installed_session_source() -> Option<Arc<dyn ZoneSessionSource>> {
    ZONE_SESSION_SOURCE.read().ok()?.clone()
}

/// `https://<host>` (or `did:web:<host>` turned into it by the caller) to
/// the Zone host the cross-Zone login addresses. `sys.<zone>`, a Zone's
/// desktop entry, names that Zone: its verify-hub accepts a login addressed
/// to the Zone's own hostname only.
pub(crate) fn login_host(login_endpoint: &str) -> ProviderResult<String> {
    let url = Url::parse(login_endpoint).map_err(|_| {
        ProviderError::InvalidConfiguration("login_endpoint must be https://<zone host>".into())
    })?;
    let host = url
        .host_str()
        .filter(|_| matches!(url.scheme(), "https" | "http"))
        .ok_or_else(|| {
            ProviderError::InvalidConfiguration("login_endpoint must be https://<zone host>".into())
        })?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let host = host.strip_prefix("sys.").unwrap_or(&host);
    Ok(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

/// Dynamic login `zone-aicc`.
pub(crate) struct ZoneAiccLoginResolver {
    source: Option<Arc<dyn ZoneSessionSource>>,
    hosts: Mutex<BTreeMap<String, String>>,
}

impl ZoneAiccLoginResolver {
    pub(crate) fn new() -> Self {
        Self {
            source: None,
            hosts: Mutex::new(BTreeMap::new()),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_source(source: Arc<dyn ZoneSessionSource>) -> Self {
        Self {
            source: Some(source),
            hosts: Mutex::new(BTreeMap::new()),
        }
    }

    fn source(&self) -> Option<Arc<dyn ZoneSessionSource>> {
        self.source.clone().or_else(installed_session_source)
    }
}

#[async_trait]
impl DynamicLoginCredentialResolver for ZoneAiccLoginResolver {
    async fn resolve_dynamic(
        &self,
        context: &DynamicLoginContext,
    ) -> ProviderResult<ResolvedCredential> {
        if context.login_profile != ZONE_AICC_LOGIN_PROFILE {
            return Err(ProviderError::InvalidConfiguration(format!(
                "another AICC is logged in to with login_profile={ZONE_AICC_LOGIN_PROFILE}"
            )));
        }
        let host = login_host(&context.login_endpoint)?;
        let source = self.source().ok_or_else(|| {
            ProviderError::Credential(
                "this node cannot sign in to another Zone (no device key or cross-Zone client)"
                    .into(),
            )
        })?;
        let token = source
            .session_token(&host)
            .await
            .map_err(|error| match error {
                ZoneSessionError::NotOpened(detail) => ProviderError::Discovery(format!(
                    "the AICC of {host} has not opened access for this Zone: {detail}"
                )),
                ZoneSessionError::Unreachable(detail) => ProviderError::Discovery(format!(
                    "the AICC of {host} cannot be reached: {detail}"
                )),
                ZoneSessionError::Refused(detail) => {
                    ProviderError::Credential(format!(
                        "signing in to the AICC of {host} failed: {detail}"
                    ))
                }
            })?;
        let previous = self
            .hosts
            .lock()
            .ok()
            .and_then(|mut hosts| hosts.insert(context.cache_key().to_owned(), host.clone()));
        if let Some(previous) = previous.filter(|previous| *previous != host) {
            source.forget(&previous);
        }
        ResolvedCredential::bearer(
            &format!("zone-aicc-login://{}", context.cache_key()),
            token,
        )
        .map_err(|error| ProviderError::Credential(error.to_string()))
    }

    async fn invalidate(&self, provider_instance_name: &str) {
        let host = self
            .hosts
            .lock()
            .ok()
            .and_then(|hosts| hosts.get(provider_instance_name).cloned());
        if let (Some(host), Some(source)) = (host, self.source()) {
            source.forget(&host);
        }
    }
}

#[async_trait]
trait ViewTransport: Send + Sync {
    async fn send(&self, request: HttpRequest) -> ProtocolResultValue<HttpResponse>;
}

#[async_trait]
impl ViewTransport for HttpTransport {
    async fn send(&self, request: HttpRequest) -> ProtocolResultValue<HttpResponse> {
        HttpTransport::send(self, request).await
    }
}

/// Discovery `aicc-models`: the upstream's `models.list {view: "provider"}`.
pub(crate) struct AiccModelsDiscovery {
    transport: Arc<dyn ViewTransport>,
    identity: Option<Arc<ZoneUpstreamIdentity>>,
}

impl AiccModelsDiscovery {
    pub(crate) fn new(transport: HttpTransport) -> Self {
        Self {
            transport: Arc::new(transport),
            identity: None,
        }
    }

    #[cfg(test)]
    fn with_transport(transport: Arc<dyn ViewTransport>) -> Self {
        Self {
            transport,
            identity: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_identity(mut self, identity: ZoneUpstreamIdentity) -> Self {
        self.identity = Some(Arc::new(identity));
        self
    }

    fn identity(&self) -> Option<Arc<ZoneUpstreamIdentity>> {
        self.identity.clone().or_else(installed_upstream_identity)
    }

    async fn view_snapshot(
        &self,
        context: &DiscoveryContext<'_>,
        base_url: &str,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        let token = context.credential.bearer_token().ok_or_else(|| {
            ProviderError::Credential(
                "another AICC is listed with a Bearer API Token or session".into(),
            )
        })?;
        let response = self
            .transport
            .send(provider_view_request(base_url, token))
            .await
            .map_err(|error| {
                ProviderError::Discovery(format!("the upstream AICC cannot be reached: {error}"))
            })?;
        let view = parse_provider_view(&response)?;
        record_upstream_contract(base_url, view.contract_version);
        // The currency stays the configured address's, so the exchange rate
        // the user set for it outlives a move to another AICC.
        let snapshot = provider_view_snapshot(
            &view,
            &upstream_credit_currency(&context.instance.base_url)?,
            super::super::now_ms()?,
        );
        validate_discovery(&snapshot)?;
        Ok(snapshot)
    }
}

/// The kRPC request of `provider.profile`; the device token, when there is
/// one, in `sys[1]`.
pub(crate) fn provider_profile_request(base_url: &str, did: &str, token: Option<&str>) -> HttpRequest {
    let mut request = HttpRequest::new(Method::POST, base_url.to_owned());
    request
        .headers
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    request.body = HttpBody::Json(json!({
        "method": PROVIDER_PROFILE_METHOD,
        "params": {"did": did},
        "sys": match token {
            Some(token) => json!([0, token]),
            None => json!([0]),
        },
    }));
    request.timeout = Some(Duration::from_secs(20));
    request.max_response_bytes = Some(PROFILE_RESPONSE_LIMIT);
    request
}

fn https_url(url: Option<String>) -> Option<String> {
    url.filter(|url| https_authority(url).is_some())
}

/// What the configured address said. Only `Unknown method` makes it an
/// ordinary AICC, and never the Zone's own SN (`own_sn`). The answer is not
/// asked again at the address it names, and an address that is not https is
/// dropped.
pub(crate) fn parse_provider_profile(response: &HttpResponse, own_sn: bool) -> UpstreamProfile {
    let unavailable = |detail: String| {
        UpstreamProfile::Unavailable(format!(
            "the address did not say which AICC serves this Zone: {detail}"
        ))
    };
    let Ok(value) = serde_json::from_slice::<Value>(&response.body) else {
        return unavailable(format!("HTTP {}, no kRPC answer", response.status));
    };
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        if !error.contains("Unknown method") {
            return unavailable(error.to_owned());
        }
        return if own_sn {
            UpstreamProfile::SnTooOld
        } else {
            UpstreamProfile::Direct
        };
    }
    let Some(mut answer) = value
        .get("result")
        .cloned()
        .and_then(|result| serde_json::from_value::<SnProviderProfileResp>(result).ok())
    else {
        return unavailable(format!("HTTP {}, an answer that cannot be read", response.status));
    };
    answer.recharge_url = https_url(answer.recharge_url);
    answer.manage_url = https_url(answer.manage_url);
    if answer.state != SnProviderState::Ready {
        answer.base_url = None;
        return UpstreamProfile::NotReady(answer);
    }
    answer.base_url = https_url(answer.base_url);
    if answer.base_url.is_none() {
        return unavailable("it is ready without an https base_url".into());
    }
    UpstreamProfile::Ready(answer)
}

/// The kRPC request of the Provider view, token in `sys[1]`.
pub(crate) fn provider_view_request(base_url: &str, token: &str) -> HttpRequest {
    let mut request = HttpRequest::new(Method::POST, base_url.to_owned());
    request
        .headers
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    request.body = HttpBody::Json(json!({
        "method": buckyos_api::ai_methods::MODELS_LIST,
        "params": {"view": "provider", AICC_CONTRACT_VERSION_PARAM: AICC_CONTRACT_VERSION},
        "sys": [0, token],
    }));
    request.timeout = Some(Duration::from_secs(30));
    request.max_response_bytes = Some(VIEW_RESPONSE_LIMIT);
    request
}

const TOO_OLD: &str = "the upstream AICC is too old: it has no Provider view (AICC contract version 1); ask its administrator to upgrade";

/// The Provider view of an upstream answer, or why there is none: token
/// refused (`Credential`), nothing opened for the caller (`Discovery`), or
/// no Provider view at all (`IncompatibleProtocol`).
pub(crate) fn parse_provider_view(response: &HttpResponse) -> ProviderResult<AiccProviderView> {
    match response.status {
        status if status.is_success() => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return Err(ProviderError::Credential(format!(
                "the upstream AICC refused the API Token or session (HTTP {})",
                response.status
            )))
        }
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => {
            return Err(ProviderError::IncompatibleProtocol(format!(
                "no AICC answers at this address (HTTP {})",
                response.status
            )))
        }
        status => {
            return Err(ProviderError::Discovery(format!(
                "the upstream AICC answered HTTP {status}"
            )))
        }
    }
    let value: Value = serde_json::from_slice(&response.body).map_err(|_| {
        ProviderError::IncompatibleProtocol("the address does not answer AICC kRPC".into())
    })?;
    if let Some(failure) = UpstreamFailure::from_response(&value) {
        if failure.token_refused() {
            return Err(ProviderError::Credential(format!(
                "the upstream AICC refused the API Token or session: {}",
                failure.text
            )));
        }
        if failure.contract_mismatch() {
            return Err(ProviderError::IncompatibleProtocol(format!(
                "{TOO_OLD} ({})",
                failure.text
            )));
        }
        if failure.error.as_ref().is_some_and(|error| {
            matches!(
                error.code,
                AiccErrorCode::ResourceNotPermitted | AiccErrorCode::PolicyDenied
            )
        }) {
            return Err(ProviderError::Discovery(format!(
                "the upstream AICC has not opened access for this caller{}",
                failure
                    .upstream_reason()
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default()
            )));
        }
        return Err(ProviderError::Discovery(format!(
            "the upstream AICC refused the Provider view: {}",
            failure.text
        )));
    }
    let view = value
        .get("result")
        .cloned()
        .ok_or_else(|| ProviderError::IncompatibleProtocol(TOO_OLD.into()))
        .and_then(|result| {
            serde_json::from_value::<AiccProviderView>(result)
                .map_err(|_| ProviderError::IncompatibleProtocol(TOO_OLD.into()))
        })?;
    if view.contract_version == 0 {
        return Err(ProviderError::IncompatibleProtocol(TOO_OLD.into()));
    }
    if view.models.is_empty() {
        return Err(ProviderError::Discovery(
            "the upstream AICC has not opened any model for this caller".into(),
        ));
    }
    Ok(view)
}

/// `credit:<host>`: the currency of one upstream's Credit (§4.11).
pub(crate) fn upstream_credit_currency(base_url: &str) -> ProviderResult<String> {
    let host = Url::parse(base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .ok_or_else(|| ProviderError::InvalidConfiguration("base_url has no host".into()))?;
    Ok(format!(
        "credit:{}",
        host.trim_end_matches('.').to_ascii_lowercase()
    ))
}

fn scale_prices(value: &mut Value, token_factor: f64, amount_factor: f64) {
    match value {
        Value::Object(object) => {
            for (key, item) in object.iter_mut() {
                if key == "when" {
                    continue;
                }
                let factor = if key.ends_with("_token") {
                    Some(token_factor)
                } else if matches!(key.as_str(), "amount" | "estimated_cost") {
                    Some(amount_factor)
                } else {
                    None
                };
                match (factor, item.as_f64()) {
                    (Some(factor), Some(number)) => {
                        *item = serde_json::Number::from_f64(number * factor)
                            .map(Value::Number)
                            .unwrap_or(Value::Null);
                    }
                    _ => scale_prices(item, token_factor, amount_factor),
                }
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| scale_prices(item, token_factor, amount_factor)),
        _ => {}
    }
}

/// The caller's Credit price as this instance's cost price: rates per
/// million tokens to per token, times both coefficients. A price from the
/// upstream's Provider cost carries no rates, so it has none here either
/// (admission then relies on the reported cost's currency).
pub(crate) fn credit_pricing(price: &ModelCreditPrice, currency: &str) -> Option<Pricing> {
    let coefficient = price.provider_coefficient * price.model_coefficient;
    let mut value = match price.state {
        CreditPriceState::Free => json!({"input_token": 0.0, "output_token": 0.0}),
        CreditPriceState::Priced => {
            let mut value = price.pricing.clone()?;
            scale_prices(&mut value, coefficient / 1_000_000.0, coefficient);
            value
        }
        CreditPriceState::Unpriced => return None,
    };
    let object = value.as_object_mut()?;
    object.insert("currency".to_owned(), Value::String(currency.to_owned()));
    let pricing: Pricing = serde_json::from_value(value).ok()?;
    crate::catalog::validate_pricing("upstream AICC credit price", &pricing).ok()?;
    Some(pricing)
}

/// One downstream model per upstream `(instance, provider_model_id)`: its
/// `provider_model_id` is `<upstream instance>/<upstream provider_model_id>`,
/// its identity the upstream's, its variants exactly the listed ones.
pub(crate) fn provider_view_snapshot(
    view: &AiccProviderView,
    currency: &str,
    discovered_at_ms: i64,
) -> ProviderDiscoverySnapshot {
    let version = view.contract_version.min(AICC_CONTRACT_VERSION);
    let mut groups: BTreeMap<(String, String), Vec<&AiccProviderViewModel>> = BTreeMap::new();
    for model in &view.models {
        if model.provider_instance_name.is_empty()
            || model.provider_instance_name.contains(['/', '@', ':'])
            || model.provider_model_id.is_empty()
            || model.provider_model_id.contains('@')
        {
            continue;
        }
        groups
            .entry((
                model.provider_instance_name.clone(),
                model.provider_model_id.clone(),
            ))
            .or_default()
            .push(model);
    }
    let mut models = groups
        .into_iter()
        .map(|((instance, provider_model_id), entries)| {
            let available = entries
                .iter()
                .copied()
                .filter(|entry| entry.availability == AiccProviderViewAvailability::Available)
                .collect::<Vec<_>>();
            let base = available
                .iter()
                .copied()
                .find(|entry| entry.variant.is_none())
                .or_else(|| available.first().copied())
                .unwrap_or(entries[0]);
            let immediate = base
                .operations
                .iter()
                .filter(|operation| {
                    operation
                        .execution_modes
                        .contains(&ProtocolExecutionMode::Immediate)
                })
                .map(|operation| operation.api_type)
                .collect::<Vec<_>>();
            let api_types = base
                .api_types
                .iter()
                .copied()
                .filter(|api_type| {
                    immediate.contains(api_type)
                        && IMMEDIATE_API_TYPES.contains(api_type)
                        && api_type_since(*api_type) <= version
                })
                .collect::<Vec<_>>();
            DiscoveredModel {
                match_id: None,
                provider_model_id: format!("{instance}/{provider_model_id}"),
                api_types: Some(api_types),
                supported_features: Some(
                    base.capabilities
                        .iter()
                        .filter(|(_, value)| value.as_bool() == Some(true))
                        .map(|(name, _)| name.clone())
                        .collect(),
                ),
                unsupported_features: BTreeSet::new(),
                identity: Some(ModelIdentity {
                    model_driver_id: base.model_driver_id.clone(),
                    model_id: base.origin_model_id.clone(),
                }),
                variants: Some(
                    available
                        .iter()
                        .filter_map(|entry| entry.variant.clone())
                        .collect(),
                ),
                remote_methods: None,
                availability: if available.is_empty() {
                    ModelAvailability::Unavailable
                } else {
                    ModelAvailability::Available
                },
                deprecated: false,
                pricing: credit_pricing(&base.credit_price, currency),
                video: None,
                max_context_tokens: base
                    .capabilities
                    .get("max_context_tokens")
                    .and_then(serde_json::Value::as_u64)
                    .filter(|window| *window > 0),
            }
        })
        .collect::<Vec<_>>();
    models.sort_by(|left, right| left.provider_model_id.cmp(&right.provider_model_id));
    ProviderDiscoverySnapshot {
        revision: Some(format!("contract-{}:{}", view.contract_version, view.revision)),
        discovered_at_ms,
        health: ProviderHealthState::Healthy,
        models,
    }
}

#[async_trait]
impl ProviderDiscovery for AiccModelsDiscovery {
    async fn discover(
        &self,
        context: &DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        self.view_snapshot(context, &context.instance.base_url).await
    }

    async fn discover_at(
        &self,
        context: &DiscoveryContext<'_>,
        base_url: &str,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        self.view_snapshot(context, base_url).await
    }

    async fn upstream_profile(&self, base_url: &str) -> UpstreamProfile {
        let Some(identity) = self.identity() else {
            return UpstreamProfile::Direct;
        };
        let own_sn = identity.is_own_sn(base_url);
        let token = match own_sn.then(|| (identity.device_token)()).transpose() {
            Ok(token) => token,
            Err(error) => {
                return UpstreamProfile::Unavailable(format!(
                    "no device token to ask the SN which AICC serves this Zone: {error}"
                ))
            }
        };
        let request = provider_profile_request(base_url, &identity.owner, token.as_deref());
        match self.transport.send(request).await {
            Ok(response) => parse_provider_profile(&response, own_sn),
            Err(error) => UpstreamProfile::Unavailable(format!(
                "the address cannot be asked which AICC serves this Zone: {error}"
            )),
        }
    }
}

/// What an upstream lists, for the snapshot suites: for every API type this
/// client serves, the first catalog model that has it, under the instance
/// `<driver>-main`, with its identity and (for an LLM) every effort variant.
#[cfg(test)]
pub(super) fn snapshot_samples(catalog: &crate::catalog::CatalogSnapshot) -> Vec<DiscoveredModel> {
    let mut drivers = catalog.model_drivers().collect::<Vec<_>>();
    drivers.sort_by(|left, right| left.model_driver_id.cmp(&right.model_driver_id));
    let mut picked = BTreeMap::<String, DiscoveredModel>::new();
    for api_type in IMMEDIATE_API_TYPES {
        let name = serde_json::to_value(api_type).unwrap();
        let name = name.as_str().unwrap();
        let found = drivers.iter().find_map(|driver| {
            let mut models = driver.models.iter().map(|model| &model.id).collect::<Vec<_>>();
            models.sort();
            models.into_iter().find_map(|model| {
                let semantics = catalog
                    .resolve_model(&driver.model_driver_id, model)
                    .ok()?
                    .semantics;
                (!semantics.exclude.unwrap_or(false)
                    && semantics
                        .api_types
                        .as_ref()
                        .is_some_and(|apis| apis.contains(name)))
                .then(|| (driver.model_driver_id.clone(), model.clone()))
            })
        });
        let Some((driver, model)) = found else {
            continue;
        };
        let provider_model_id = format!("{driver}-main/{model}");
        let variants = catalog
            .llm_model(&driver, &model)
            .map(|llm| {
                llm.semantics
                    .supported_efforts
                    .iter()
                    .filter_map(|effort| effort.variant())
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        picked
            .entry(provider_model_id.clone())
            .or_insert_with(|| DiscoveredModel {
                match_id: None,
                provider_model_id,
                api_types: None,
                supported_features: None,
                unsupported_features: BTreeSet::new(),
                identity: Some(ModelIdentity {
                    model_driver_id: driver,
                    model_id: model,
                }),
                variants: Some(variants),
                remote_methods: None,
                availability: ModelAvailability::Available,
                deprecated: false,
                pricing: None,
                video: None,
                max_context_tokens: None,
            });
    }
    picked.into_values().collect()
}

#[cfg(test)]
#[path = "zone_aicc_tests.rs"]
mod tests;
