#[cfg(test)]
use super::super::DiscoveryMode;
use super::super::{
    validate_discovery, CredentialDescriptor, CredentialReference, CredentialResolver,
    DiscoveredModel, DiscoveryContext, DynamicLoginContext, DynamicLoginCredentialResolver,
    ModelAvailability, ProviderAuthConfig, ProviderAuthMode, ProviderConnectionContract,
    ProviderConnectionInput, ProviderDiscovery, ProviderDiscoverySnapshot, ProviderError,
    ProviderFieldSchema, ProviderHealthState, ProviderInstanceConfig, ProviderProfile,
    ProviderResult,
};
#[cfg(test)]
use crate::catalog::KnownProvider;
#[cfg(test)]
use crate::catalog::ProviderRulesCatalog;
#[cfg(test)]
use crate::protocol::OPENAI_RESPONSES_ADAPTER_ID;
use crate::protocol::{
    CredentialKind, HttpRequest, HttpResponse, HttpTransport, ProtocolResultValue,
    ResolvedCredential,
};
use async_trait::async_trait;
use buckyos_api::{generate_sn_user_device_token, login_sn_user_by_device_token};
use reqwest::header::ETAG;
use reqwest::{Method, Url};
#[cfg(test)]
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, RwLock};

pub(crate) const SN_PROVIDER_PROFILE_ID: &str = "sn";
pub(crate) const SN_DYNAMIC_LOGIN_PROFILE_ID: &str = "device_jwt";
const SN_MODELS_RESPONSE_LIMIT: usize = 8 * 1024 * 1024;

#[cfg(test)]
pub(crate) fn sn_profile() -> ProviderProfile {
    super::builtin_profile(SN_PROVIDER_PROFILE_ID, DiscoveryMode::MachineApi)
}

#[cfg(test)]
pub(crate) fn sn_known_provider() -> KnownProvider {
    super::builtin_known_provider(SN_PROVIDER_PROFILE_ID)
}

#[cfg(test)]
pub(crate) fn sn_connection_contract(auth_mode: ProviderAuthMode) -> ProviderConnectionContract {
    let known = sn_known_provider();
    let fields: InstanceFieldDeclarations = embedded_value(
        &known,
        "instance_fields",
        "SN Known Provider instance fields",
    );
    ProviderConnectionContract {
        default_base_url: known.base_url,
        region: fields.region,
        workspace: fields.workspace,
        account: match auth_mode {
            ProviderAuthMode::ApiKey => fields.account.api_key,
            ProviderAuthMode::DynamicLogin => fields.account.dynamic_login,
        },
        policy_region: None,
        region_base_urls: known.connection.region_base_urls,
        operation_base_urls: known.connection.operation_base_urls,
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SnProviderInstanceInput<'a> {
    pub provider_instance_name: &'a str,
    pub base_url: Option<&'a str>,
    pub account: Option<&'a str>,
    pub auth: ProviderAuthConfig,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedSnProviderInstance {
    pub runtime: ProviderInstanceConfig,
    pub auth: ProviderAuthConfig,
}

pub(crate) fn resolve_sn_provider_instance_with_config(
    profile: &ProviderProfile,
    connection_contract: &ProviderConnectionContract,
    provider_rules_id: Option<String>,
    input: SnProviderInstanceInput<'_>,
) -> ProviderResult<ResolvedSnProviderInstance> {
    input.auth.validate()?;
    let mut connection_contract = connection_contract.clone();
    if input.auth.mode() == ProviderAuthMode::DynamicLogin
        && profile.provider_profile_id == SN_PROVIDER_PROFILE_ID
    {
        connection_contract.account = ProviderFieldSchema::required();
    }
    let connection = connection_contract.resolve(ProviderConnectionInput {
        base_url: input.base_url,
        account: input.account,
        ..ProviderConnectionInput::default()
    })?;
    let credential = input
        .auth
        .credential_reference()
        .unwrap_or_else(|| CredentialReference {
            reference: format!("sn-dynamic-login://{}", input.provider_instance_name),
        });
    Ok(ResolvedSnProviderInstance {
        runtime: ProviderInstanceConfig {
            provider_instance_name: input.provider_instance_name.to_owned(),
            provider_profile_id: profile.provider_profile_id.clone(),
            protocol_adapter_id: profile.default_protocol_adapter_id.clone(),
            protocol_clients: Vec::new(),
            base_url: connection.base_url,
            operation_base_urls: connection.operation_base_urls,
            credential,
            credential_kind: input.auth.credential_kind(),
            provider_rules_id,
            region: connection.region,
            workspace: connection.workspace,
            account: connection.account,
            request_timeout: std::time::Duration::from_secs(120),
            auto_sync_models: true,
            instance_rules: None,
        },
        auth: input.auth,
    })
}

#[cfg(test)]
pub(crate) fn resolve_sn_provider_instance(
    input: SnProviderInstanceInput<'_>,
) -> ProviderResult<ResolvedSnProviderInstance> {
    let profile = sn_profile();
    let connection = sn_connection_contract(input.auth.mode());
    resolve_sn_provider_instance_with_config(
        &profile,
        &connection,
        sn_known_provider().provider_rules_id,
        input,
    )
}

#[cfg(test)]
pub(crate) fn sn_provider_rules(_revision_seq: u64) -> ProviderRulesCatalog {
    super::builtin_provider_rules(SN_PROVIDER_PROFILE_ID)
}

#[cfg(test)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstanceFieldDeclarations {
    region: ProviderFieldSchema,
    workspace: ProviderFieldSchema,
    account: AccountFieldDeclarations,
}

#[cfg(test)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountFieldDeclarations {
    api_key: ProviderFieldSchema,
    dynamic_login: ProviderFieldSchema,
}

#[cfg(test)]
fn sn_dynamic_login_profile() -> String {
    SN_DYNAMIC_LOGIN_PROFILE_ID.to_owned()
}

#[cfg(test)]
fn embedded_value<T: DeserializeOwned>(known: &KnownProvider, key: &str, label: &str) -> T {
    serde_json::from_value(
        known
            .ui_hints
            .get(key)
            .unwrap_or_else(|| panic!("{label} is missing"))
            .clone(),
    )
    .unwrap_or_else(|error| panic!("{label} is invalid: {error}"))
}

#[async_trait]
trait SnModelsTransport: Send + Sync {
    async fn send(&self, request: HttpRequest) -> ProtocolResultValue<HttpResponse>;
}

#[async_trait]
impl SnModelsTransport for HttpTransport {
    async fn send(&self, request: HttpRequest) -> ProtocolResultValue<HttpResponse> {
        HttpTransport::send(self, request).await
    }
}

#[derive(Clone)]
pub(crate) struct SnDiscovery {
    transport: Arc<dyn SnModelsTransport>,
}

impl SnDiscovery {
    pub(crate) fn new(transport: HttpTransport) -> Self {
        Self {
            transport: Arc::new(transport),
        }
    }

    #[cfg(test)]
    fn with_transport(transport: Arc<dyn SnModelsTransport>) -> Self {
        Self { transport }
    }
}

#[async_trait]
impl ProviderDiscovery for SnDiscovery {
    async fn discover(
        &self,
        context: &DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        validate_sn_context(context)?;
        let mut request =
            HttpRequest::new(Method::GET, sn_models_endpoint(&context.instance.base_url)?);
        context
            .credential
            .apply(&mut request.headers)
            .map_err(|error| ProviderError::Credential(error.to_string()))?;
        request.timeout = Some(Duration::from_secs(30));
        request.max_response_bytes = Some(SN_MODELS_RESPONSE_LIMIT);
        let response = self
            .transport
            .send(request)
            .await
            .map_err(|error| ProviderError::Discovery(error.to_string()))?;
        ensure_sn_success(&response)?;
        let header_revision = response
            .headers
            .get(ETAG)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        parse_sn_models(&response.body, header_revision)
    }
}

fn validate_sn_context(context: &DiscoveryContext<'_>) -> ProviderResult<()> {
    if context.profile.provider_profile_id != SN_PROVIDER_PROFILE_ID
        || context.instance.provider_profile_id != SN_PROVIDER_PROFILE_ID
    {
        return Err(ProviderError::InvalidConfiguration(
            "SN discovery requires the SN profile".to_owned(),
        ));
    }
    if context.credential.audit().kind != CredentialKind::Bearer {
        return Err(ProviderError::Credential(
            "SN discovery requires a resolved Bearer credential".to_owned(),
        ));
    }
    if context.instance.region.is_some() {
        return Err(ProviderError::InvalidConfiguration(
            "SN profile does not accept region".to_owned(),
        ));
    }
    Ok(())
}

fn sn_models_endpoint(base_url: &str) -> ProviderResult<String> {
    let mut url = Url::parse(base_url)
        .map_err(|_| ProviderError::InvalidConfiguration("SN base_url is invalid".to_owned()))?;
    if !matches!(url.scheme(), "http" | "https") || url.cannot_be_a_base() {
        return Err(ProviderError::InvalidConfiguration(
            "SN base_url must be an absolute HTTP URL".to_owned(),
        ));
    }
    let base_path = url.path().trim_end_matches('/');
    url.set_path(&format!("{base_path}/models"));
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.to_string())
}

fn parse_sn_models(
    body: &[u8],
    header_revision: Option<String>,
) -> ProviderResult<ProviderDiscoverySnapshot> {
    let envelope: SnModelsEnvelope = serde_json::from_slice(body).map_err(|error| {
        ProviderError::Discovery(format!("SN models response is invalid: {error}"))
    })?;
    let entries = match (envelope.models, envelope.items) {
        (Some(models), None) => models,
        (None, Some(items)) => items,
        _ => {
            return Err(ProviderError::Discovery(
                "SN models response must contain exactly one of models or items".to_owned(),
            ));
        }
    };
    let mut models = entries
        .into_iter()
        .map(|entry| {
            let provider_model_id = entry
                .provider_actual_model_id
                .or(entry.provider_model_id)
                .or(entry.model)
                .or(entry.id)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    ProviderError::Discovery("SN model entry has no model ID".to_owned())
                })?;
            Ok(DiscoveredModel {
                match_id: None,
                provider_model_id: provider_model_id.clone(),

                api_types: None,
                supported_features: None,
                unsupported_features: BTreeSet::new(),
                identity: None,
                variants: None,
                remote_methods: None,
                availability: ModelAvailability::Available,
                deprecated: false,
                pricing: None,
                video: None,
                max_context_tokens: None,
            })
        })
        .collect::<ProviderResult<Vec<_>>>()?;
    models.sort_by(|left, right| left.provider_model_id.cmp(&right.provider_model_id));
    let snapshot = ProviderDiscoverySnapshot {
        revision: header_revision.or(envelope.revision),
        discovered_at_ms: super::super::now_ms()?,
        health: ProviderHealthState::Healthy,
        models,
    };
    validate_discovery(&snapshot)?;
    Ok(snapshot)
}

fn ensure_sn_success(response: &HttpResponse) -> ProviderResult<()> {
    if response.status.is_success() {
        return Ok(());
    }
    let message = serde_json::from_slice::<Value>(&response.body)
        .ok()
        .and_then(|value| {
            value
                .get("msg")
                .or_else(|| value.get("message"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| {
            response
                .status
                .canonical_reason()
                .unwrap_or("request failed")
                .to_owned()
        });
    Err(ProviderError::Discovery(format!(
        "SN models request failed with status {} (request {}): {message}",
        response.status, response.request_id
    )))
}

#[derive(Deserialize)]
struct SnModelsEnvelope {
    #[serde(default)]
    revision: Option<String>,
    #[serde(default)]
    models: Option<Vec<SnModelEntry>>,
    #[serde(default)]
    items: Option<Vec<SnModelEntry>>,
}

#[derive(Deserialize)]
struct SnModelEntry {
    #[serde(default)]
    provider_actual_model_id: Option<String>,
    #[serde(default)]
    provider_model_id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    id: Option<String>,
}

#[derive(Clone)]
pub(crate) struct SnCredentialBroker {
    api_key_resolver: Arc<dyn CredentialResolver>,
    dynamic_resolver: Arc<dyn DynamicLoginCredentialResolver>,
    dynamic_instances: Arc<RwLock<BTreeMap<String, ResolvedSnProviderInstance>>>,
}

impl SnCredentialBroker {
    pub(crate) fn new(
        api_key_resolver: Arc<dyn CredentialResolver>,
        dynamic_resolver: Arc<dyn DynamicLoginCredentialResolver>,
    ) -> Self {
        Self {
            api_key_resolver,
            dynamic_resolver,
            dynamic_instances: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }

    pub(crate) async fn register_dynamic_instance(
        &self,
        instance: ResolvedSnProviderInstance,
    ) -> ProviderResult<()> {
        if instance.auth.mode() != ProviderAuthMode::DynamicLogin {
            return Err(ProviderError::InvalidConfiguration(
                "only an SN dynamic_login instance may be registered".to_owned(),
            ));
        }
        let reference = instance.runtime.credential.reference.clone();
        let expected = format!(
            "sn-dynamic-login://{}",
            instance.runtime.provider_instance_name
        );
        if reference != expected {
            return Err(ProviderError::InvalidConfiguration(
                "SN dynamic credential reference does not match its instance".to_owned(),
            ));
        }
        if instance.runtime.provider_profile_id == SN_PROVIDER_PROFILE_ID
            && instance.runtime.account.is_none()
        {
            return Err(ProviderError::InvalidConfiguration(
                "SN dynamic login instance identity is invalid".to_owned(),
            ));
        }
        self.dynamic_resolver
            .invalidate(&instance.runtime.provider_instance_name)
            .await;
        self.dynamic_instances
            .write()
            .await
            .insert(reference, instance);
        Ok(())
    }

    pub(crate) async fn resolve(
        &self,
        instance: &ResolvedSnProviderInstance,
    ) -> ProviderResult<ResolvedCredential> {
        match &instance.auth {
            ProviderAuthConfig::ApiKey { credential_ref, .. } => {
                self.api_key_resolver
                    .resolve(
                        &bearer_credential_descriptor(),
                        &CredentialReference {
                            reference: credential_ref.clone(),
                        },
                    )
                    .await
            }
            ProviderAuthConfig::DynamicLogin { .. } => {
                let user_name = match instance.runtime.account.as_deref() {
                    Some(account) => account,
                    None if instance.runtime.provider_profile_id != SN_PROVIDER_PROFILE_ID => "",
                    None => {
                        return Err(ProviderError::InvalidConfiguration(
                            "SN dynamic login requires an account".to_owned(),
                        ))
                    }
                };
                let context = instance.auth.dynamic_login_context(
                    instance.runtime.provider_instance_name.clone(),
                    user_name,
                )?;
                self.dynamic_resolver.resolve_dynamic(&context).await
            }
        }
    }
}

#[async_trait]
impl CredentialResolver for SnCredentialBroker {
    async fn resolve(
        &self,
        descriptor: &CredentialDescriptor,
        reference: &CredentialReference,
    ) -> ProviderResult<ResolvedCredential> {
        let instance = self
            .dynamic_instances
            .read()
            .await
            .get(&reference.reference)
            .cloned();
        if let Some(instance) = instance {
            if descriptor != &bearer_credential_descriptor() {
                return Err(ProviderError::Credential(
                    "SN dynamic login resolves only Bearer credentials".to_owned(),
                ));
            }
            return self.resolve(&instance).await;
        }
        self.api_key_resolver.resolve(descriptor, reference).await
    }

    async fn resolve_at(
        &self,
        descriptor: &CredentialDescriptor,
        reference: &CredentialReference,
        base_url: &str,
    ) -> ProviderResult<ResolvedCredential> {
        let instance = self
            .dynamic_instances
            .read()
            .await
            .get(&reference.reference)
            .cloned();
        let Some(mut instance) = instance else {
            return self.api_key_resolver.resolve(descriptor, reference).await;
        };
        if descriptor != &bearer_credential_descriptor() {
            return Err(ProviderError::Credential(
                "SN dynamic login resolves only Bearer credentials".to_owned(),
            ));
        }
        if let ProviderAuthConfig::DynamicLogin { login_endpoint, .. } = &mut instance.auth {
            *login_endpoint = base_url.to_owned();
        }
        self.resolve(&instance).await
    }

    /// Only a dynamic-login instance (SN, another AICC) has a session to
    /// retire; an API Key stays as it is.
    async fn invalidate(&self, reference: &CredentialReference) -> bool {
        let instance = self
            .dynamic_instances
            .read()
            .await
            .get(&reference.reference)
            .map(|instance| instance.runtime.provider_instance_name.clone());
        let Some(name) = instance else {
            return false;
        };
        self.dynamic_resolver.invalidate(&name).await;
        true
    }
}

fn bearer_credential_descriptor() -> CredentialDescriptor {
    CredentialDescriptor {
        kind: CredentialKind::Bearer,
        header_name: None,
    }
}

#[derive(Clone)]
pub(crate) struct SnDynamicLoginResolver {
    client: Arc<dyn SnLoginClient>,
    clock: Arc<dyn SnClock>,
    supported_login_profile: String,
    slots: CredentialSlots,
}

type CredentialSlot = Arc<Mutex<Option<CachedCredential>>>;
type CredentialSlots = Arc<Mutex<BTreeMap<String, CredentialSlot>>>;

impl SnDynamicLoginResolver {
    pub(crate) fn new(client: reqwest::Client, supported_login_profile: String) -> Self {
        Self::with_dependencies(
            Arc::new(SystemSnLoginClient { client }),
            Arc::new(SystemSnClock),
            supported_login_profile,
        )
    }

    fn with_dependencies(
        client: Arc<dyn SnLoginClient>,
        clock: Arc<dyn SnClock>,
        supported_login_profile: String,
    ) -> Self {
        Self {
            client,
            clock,
            supported_login_profile,
            slots: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    async fn slot(&self, key: &str) -> CredentialSlot {
        let mut slots = self.slots.lock().await;
        slots
            .entry(key.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone()
    }
}

#[async_trait]
impl DynamicLoginCredentialResolver for SnDynamicLoginResolver {
    async fn resolve_dynamic(
        &self,
        context: &DynamicLoginContext,
    ) -> ProviderResult<ResolvedCredential> {
        if context.login_profile != self.supported_login_profile {
            return Err(ProviderError::InvalidConfiguration(format!(
                "SN dynamic login only supports login_profile={}",
                self.supported_login_profile
            )));
        }
        if context.user_name.is_empty() {
            return Err(ProviderError::InvalidConfiguration(
                "SN dynamic login requires an account".to_owned(),
            ));
        }
        let slot = self.slot(context.cache_key()).await;
        let mut cached = slot.lock().await;
        let now = self.clock.now_epoch_seconds()?;
        if let Some(current) = cached.as_ref().filter(|entry| now < entry.refresh_at) {
            return Ok(current.credential.clone());
        }
        let session = self.client.login(context).await.map_err(|error| {
            ProviderError::Credential(format!(
                "SN dynamic login failed ({})",
                if error.retryable {
                    "retryable"
                } else {
                    "fatal"
                }
            ))
        })?;
        if session.session_token.trim().is_empty() || session.expires_in_seconds == 0 {
            return Err(ProviderError::Credential(
                "SN dynamic login returned an invalid session".to_owned(),
            ));
        }
        let refresh_skew = (session.expires_in_seconds / 5).min(60);
        let refresh_at = now
            .checked_add(session.expires_in_seconds.saturating_sub(refresh_skew))
            .ok_or_else(|| ProviderError::Credential("SN token expiry overflow".to_owned()))?;
        let credential = ResolvedCredential::bearer(
            &format!("sn-dynamic-login://{}", context.cache_key()),
            session.session_token,
        )
        .map_err(|error| ProviderError::Credential(error.to_string()))?;
        *cached = Some(CachedCredential {
            credential: credential.clone(),
            refresh_at,
        });
        Ok(credential)
    }

    async fn invalidate(&self, provider_instance_name: &str) {
        let slot = self.slots.lock().await.get(provider_instance_name).cloned();
        if let Some(slot) = slot {
            *slot.lock().await = None;
        }
    }
}

struct CachedCredential {
    credential: ResolvedCredential,
    refresh_at: u64,
}

struct SnLoginSession {
    session_token: String,
    expires_in_seconds: u64,
}

struct SnLoginError {
    retryable: bool,
}

#[async_trait]
trait SnLoginClient: Send + Sync {
    async fn login(&self, context: &DynamicLoginContext) -> Result<SnLoginSession, SnLoginError>;
}

struct SystemSnLoginClient {
    client: reqwest::Client,
}

#[async_trait]
impl SnLoginClient for SystemSnLoginClient {
    async fn login(&self, context: &DynamicLoginContext) -> Result<SnLoginSession, SnLoginError> {
        let device_token =
            generate_sn_user_device_token(&context.user_name, "aicc").map_err(|error| SnLoginError {
                retryable: error.is_retryable(),
            })?;
        let session =
            login_sn_user_by_device_token(&self.client, &context.login_endpoint, &device_token, None)
                .await
                .map_err(|error| SnLoginError {
                    retryable: error.is_retryable(),
                })?;
        Ok(SnLoginSession {
            session_token: session.session_token,
            expires_in_seconds: session.expires_in,
        })
    }
}

trait SnClock: Send + Sync {
    fn now_epoch_seconds(&self) -> ProviderResult<u64>;
}

struct SystemSnClock;

impl SnClock for SystemSnClock {
    fn now_epoch_seconds(&self) -> ProviderResult<u64> {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .map_err(|_| ProviderError::Credential("system time precedes Unix epoch".to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CatalogBuildOptions;
    use crate::protocol::{HttpBody, ProtocolError, OPENAI_RESPONSES_OPERATION_ID};
    use crate::provider::{InventoryBuilder, StaticCredentialResolver};
    use crate::settings::MetadataSources;
    use bytes::Bytes;
    use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
    use reqwest::StatusCode;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::Mutex as StdMutex;

    struct FakeModelsTransport {
        response: StdMutex<Option<Result<HttpResponse, ProtocolError>>>,
        request: StdMutex<Option<HttpRequest>>,
    }

    impl FakeModelsTransport {
        fn response(status: StatusCode, headers: HeaderMap, body: Value) -> Arc<Self> {
            Arc::new(Self {
                response: StdMutex::new(Some(Ok(HttpResponse {
                    status,
                    headers,
                    body: Bytes::from(serde_json::to_vec(&body).unwrap()),
                    request_id: "sn-request-1".to_owned(),
                    retry_after: None,
                }))),
                request: StdMutex::new(None),
            })
        }
    }

    #[async_trait]
    impl SnModelsTransport for FakeModelsTransport {
        async fn send(&self, request: HttpRequest) -> ProtocolResultValue<HttpResponse> {
            *self.request.lock().unwrap() = Some(request);
            self.response.lock().unwrap().take().unwrap()
        }
    }

    struct FakeClock(AtomicU64);

    impl FakeClock {
        fn set(&self, now: u64) {
            self.0.store(now, Ordering::Release);
        }
    }

    impl SnClock for FakeClock {
        fn now_epoch_seconds(&self) -> ProviderResult<u64> {
            Ok(self.0.load(Ordering::Acquire))
        }
    }

    struct FakeLoginClient {
        calls: AtomicUsize,
        fail: bool,
    }

    #[async_trait]
    impl SnLoginClient for FakeLoginClient {
        async fn login(
            &self,
            _context: &DynamicLoginContext,
        ) -> Result<SnLoginSession, SnLoginError> {
            let call = self.calls.fetch_add(1, Ordering::AcqRel) + 1;
            if self.fail {
                return Err(SnLoginError { retryable: false });
            }
            tokio::task::yield_now().await;
            Ok(SnLoginSession {
                session_token: format!("dynamic-secret-{call}"),
                expires_in_seconds: 100,
            })
        }
    }

    fn dynamic_instance() -> ResolvedSnProviderInstance {
        resolve_sn_provider_instance(SnProviderInstanceInput {
            provider_instance_name: "sn-main",
            base_url: None,
            account: Some("alice"),
            auth: ProviderAuthConfig::DynamicLogin {
                login_profile: sn_dynamic_login_profile(),
                login_endpoint: "https://sn.buckyos.ai/api/user/login_by_device_token".to_owned(),
            },
        })
        .unwrap()
    }

    #[test]
    fn profile_rules_auth_and_connection_are_stable() {
        let profile = sn_profile();
        let known = sn_known_provider();
        let rules = sn_provider_rules(9);
        assert_eq!(profile.provider_profile_id, "sn");
        assert_eq!(profile.default_protocol_adapter_id, "openai-responses");
        assert_eq!(known.display_name, "BuckyOS SN");
        assert_eq!(known.base_url, "https://sn.buckyos.ai/api/v1/ai");
        assert_eq!(
            rules
                .models
                .iter()
                .find(|rule| rule.id == "qwen3.6-plus")
                .unwrap()
                .operations["llm"],
            OPENAI_RESPONSES_OPERATION_ID
        );
        assert!(rules.patterns[0].exclude);
        assert!(known.connection.operation_base_urls.is_empty());
        assert_eq!(sn_dynamic_login_profile(), SN_DYNAMIC_LOGIN_PROFILE_ID);

        let dynamic = dynamic_instance();
        assert_eq!(dynamic.runtime.base_url, known.base_url);
        assert_eq!(dynamic.runtime.account.as_deref(), Some("alice"));
        assert_eq!(
            dynamic.runtime.credential.reference,
            "sn-dynamic-login://sn-main"
        );
        assert!(resolve_sn_provider_instance(SnProviderInstanceInput {
            provider_instance_name: "sn-invalid",
            base_url: None,
            account: None,
            auth: dynamic.auth,
        })
        .is_err());
    }

    #[test]
    fn wp15_loads_sn_provider_catalogs_with_referenced_model_drivers() {
        let builtin = crate::settings::load_builtin_metadata().unwrap();
        let catalog = MetadataSources {
            builtin,
            ..MetadataSources::default()
        }
        .build_snapshot(
            crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
            &CatalogBuildOptions::default(),
        )
        .unwrap();

        assert_eq!(
            catalog
                .known_provider(SN_PROVIDER_PROFILE_ID)
                .unwrap()
                .display_name,
            "BuckyOS SN"
        );
        assert!(catalog.provider_rules(SN_PROVIDER_PROFILE_ID).is_some());
        assert!(catalog.model_driver(SN_PROVIDER_PROFILE_ID).is_none());
        for driver in ["bytedance", "glm", "kimi", "mistral", "openai", "qwen"] {
            assert!(catalog.model_driver(driver).is_some(), "missing {driver}");
        }
        let ui_tars = catalog
            .model_driver("bytedance")
            .unwrap()
            .models
            .iter()
            .find(|model| model.id == "ui-tars-1.5-7b")
            .unwrap();
        assert!(ui_tars
            .api_types
            .as_ref()
            .unwrap()
            .contains("agent.computer_use"));
        let voxtral = catalog
            .model_driver("mistral")
            .unwrap()
            .models
            .iter()
            .find(|model| model.id == "voxtral-small-24b-2507")
            .unwrap();
        assert!(voxtral.api_types.as_ref().unwrap().contains("audio.asr"));
    }

    #[test]
    fn sn_uses_the_standard_openai_clients() {
        let known = sn_known_provider();
        assert_eq!(known.protocol_adapter_id, OPENAI_RESPONSES_ADAPTER_ID);
        assert_eq!(
            known
                .extra_protocol_adapters
                .iter()
                .map(|client| client.id.as_str())
                .collect::<Vec<_>>(),
            [
                "openai-chat-completions",
                "openai-embeddings",
                "openai-images",
                "openai-audio",
                "openai-videos"
            ]
        );
        assert!(known.state_namespace.is_none());
    }

    #[tokio::test]
    async fn discovery_reads_sn_inventory_with_resolved_bearer() {
        let mut headers = HeaderMap::new();
        headers.insert(ETAG, HeaderValue::from_static("sn-models-v2"));
        let transport = FakeModelsTransport::response(
            StatusCode::OK,
            headers,
            json!({
                "models": [
                    {"provider_model_id": "alias", "provider_actual_model_id": "gpt-5"},
                    {"provider_model_id": "gpt-4.1"}
                ]
            }),
        );
        let discovery = SnDiscovery::with_transport(transport.clone());
        let profile = sn_profile();
        let instance = dynamic_instance().runtime;
        let credential =
            ResolvedCredential::bearer("sn-dynamic-login://sn-main", "secret").unwrap();
        let snapshot = discovery
            .discover(&DiscoveryContext {
                profile: &profile,
                instance: &instance,
                credential: &credential,
            })
            .await
            .unwrap();
        assert_eq!(snapshot.revision.as_deref(), Some("sn-models-v2"));
        assert_eq!(snapshot.models[0].provider_model_id, "gpt-4.1");
        assert_eq!(snapshot.models[1].provider_model_id, "gpt-5");
        assert_eq!(snapshot.models[0].api_types, None);
        assert_eq!(snapshot.models[0].remote_methods, None);
        let request = transport.request.lock().unwrap();
        let request = request.as_ref().unwrap();
        assert_eq!(request.method, Method::GET);
        assert_eq!(request.url, "https://sn.buckyos.ai/api/v1/ai/models");
        assert!(matches!(request.body, HttpBody::Empty));
        assert_eq!(request.headers[AUTHORIZATION], "Bearer secret");
        assert!(!format!("{request:?}").contains("secret"));
    }

    #[tokio::test]
    async fn discovery_rejects_invalid_inventory_and_reports_bounded_errors() {
        let invalid = FakeModelsTransport::response(
            StatusCode::OK,
            HeaderMap::new(),
            json!({"models": [], "items": []}),
        );
        let discovery = SnDiscovery::with_transport(invalid);
        let profile = sn_profile();
        let instance = dynamic_instance().runtime;
        let credential =
            ResolvedCredential::bearer("sn-dynamic-login://sn-main", "secret").unwrap();
        let error = discovery
            .discover(&DiscoveryContext {
                profile: &profile,
                instance: &instance,
                credential: &credential,
            })
            .await
            .unwrap_err();
        assert!(error.to_string().contains("exactly one of models or items"));

        let denied = FakeModelsTransport::response(
            StatusCode::UNAUTHORIZED,
            HeaderMap::new(),
            json!({"msg": "SN session rejected"}),
        );
        let discovery = SnDiscovery::with_transport(denied);
        let error = discovery
            .discover(&DiscoveryContext {
                profile: &profile,
                instance: &instance,
                credential: &credential,
            })
            .await
            .unwrap_err();
        assert!(error.to_string().contains("status 401"));
        assert!(error.to_string().contains("request sn-request-1"));
        assert!(error.to_string().contains("SN session rejected"));
        assert!(!error.to_string().contains("secret"));
    }

    #[tokio::test]
    async fn dynamic_login_is_single_flight_cached_refreshed_and_invalidated() {
        let client = Arc::new(FakeLoginClient {
            calls: AtomicUsize::new(0),
            fail: false,
        });
        let clock = Arc::new(FakeClock(AtomicU64::new(1_000)));
        let resolver = Arc::new(SnDynamicLoginResolver::with_dependencies(
            client.clone(),
            clock.clone(),
            sn_dynamic_login_profile(),
        ));
        let context = dynamic_instance()
            .auth
            .dynamic_login_context("sn-main", "alice")
            .unwrap();
        let (first, second) = tokio::join!(
            resolver.resolve_dynamic(&context),
            resolver.resolve_dynamic(&context)
        );
        assert!(first.is_ok());
        assert!(second.is_ok());
        assert_eq!(client.calls.load(Ordering::Acquire), 1);

        clock.set(1_079);
        resolver.resolve_dynamic(&context).await.unwrap();
        assert_eq!(client.calls.load(Ordering::Acquire), 1);
        clock.set(1_080);
        resolver.resolve_dynamic(&context).await.unwrap();
        assert_eq!(client.calls.load(Ordering::Acquire), 2);
        resolver.invalidate("sn-main").await;
        resolver.resolve_dynamic(&context).await.unwrap();
        assert_eq!(client.calls.load(Ordering::Acquire), 3);
        assert!(
            !format!("{:?}", resolver.resolve_dynamic(&context).await.unwrap())
                .contains("dynamic-secret")
        );
    }

    #[tokio::test]
    async fn credential_broker_keeps_modes_explicit_and_redacts_login_failure() {
        let static_resolver = Arc::new(StaticCredentialResolver::new(BTreeMap::from([(
            "secret://sn/api-key".to_owned(),
            "static-secret".to_owned(),
        )])));
        let failing = Arc::new(SnDynamicLoginResolver::with_dependencies(
            Arc::new(FakeLoginClient {
                calls: AtomicUsize::new(0),
                fail: true,
            }),
            Arc::new(FakeClock(AtomicU64::new(1_000))),
            sn_dynamic_login_profile(),
        ));
        let broker = SnCredentialBroker::new(static_resolver, failing);
        let api_key = resolve_sn_provider_instance(SnProviderInstanceInput {
            provider_instance_name: "sn-key",
            base_url: None,
            account: None,
            auth: ProviderAuthConfig::ApiKey {
                credential_ref: "secret://sn/api-key".to_owned(),
                credential_kind: None,
            },
        })
        .unwrap();
        let credential = broker.resolve(&api_key).await.unwrap();
        assert_eq!(credential.audit().kind, CredentialKind::Bearer);
        assert!(!format!("{credential:?}").contains("static-secret"));

        let dynamic = dynamic_instance();
        broker
            .register_dynamic_instance(dynamic.clone())
            .await
            .unwrap();
        let error = CredentialResolver::resolve(
            &broker,
            &bearer_credential_descriptor(),
            &dynamic.runtime.credential,
        )
        .await
        .unwrap_err();
        assert!(matches!(error, ProviderError::Credential(_)));
        assert_eq!(
            error.to_string(),
            "credential resolution failed: SN dynamic login failed (fatal)"
        );
        assert!(!error.to_string().contains("secret"));
    }

    fn dynamic_broker(client: Arc<FakeLoginClient>) -> SnCredentialBroker {
        SnCredentialBroker::new(
            Arc::new(StaticCredentialResolver::new(BTreeMap::from([(
                "secret://sn/api-key".to_owned(),
                "static-secret".to_owned(),
            )]))),
            Arc::new(SnDynamicLoginResolver::with_dependencies(
                client,
                Arc::new(FakeClock(AtomicU64::new(1_000))),
                sn_dynamic_login_profile(),
            )),
        )
    }

    fn bearer_header(credential: &ResolvedCredential) -> String {
        let mut headers = HeaderMap::new();
        credential.apply(&mut headers).unwrap();
        headers[AUTHORIZATION].to_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn a_refused_dynamic_login_is_retired_and_signs_in_again() {
        let client = Arc::new(FakeLoginClient {
            calls: AtomicUsize::new(0),
            fail: false,
        });
        let broker = dynamic_broker(client.clone());
        let dynamic = dynamic_instance();
        broker
            .register_dynamic_instance(dynamic.clone())
            .await
            .unwrap();
        let reference = dynamic.runtime.credential.clone();
        let descriptor = bearer_credential_descriptor();
        let first = CredentialResolver::resolve(&broker, &descriptor, &reference)
            .await
            .unwrap();
        assert_eq!(bearer_header(&first), "Bearer dynamic-secret-1");
        // Cached until refused.
        CredentialResolver::resolve(&broker, &descriptor, &reference)
            .await
            .unwrap();
        assert_eq!(client.calls.load(Ordering::Acquire), 1);

        assert!(broker.invalidate(&reference).await, "a dynamic login");
        let again = CredentialResolver::resolve(&broker, &descriptor, &reference)
            .await
            .unwrap();
        assert_eq!(bearer_header(&again), "Bearer dynamic-secret-2");
        assert_eq!(client.calls.load(Ordering::Acquire), 2);
    }

    #[tokio::test]
    async fn a_failed_login_after_a_refusal_is_not_cached() {
        let client = Arc::new(FakeLoginClient {
            calls: AtomicUsize::new(0),
            fail: true,
        });
        let broker = dynamic_broker(client.clone());
        let dynamic = dynamic_instance();
        broker
            .register_dynamic_instance(dynamic.clone())
            .await
            .unwrap();
        let reference = dynamic.runtime.credential.clone();
        let descriptor = bearer_credential_descriptor();
        assert!(broker.invalidate(&reference).await);
        assert!(CredentialResolver::resolve(&broker, &descriptor, &reference)
            .await
            .is_err());
        // The next resolve tries to sign in again instead of replaying the failure.
        assert!(CredentialResolver::resolve(&broker, &descriptor, &reference)
            .await
            .is_err());
        assert_eq!(client.calls.load(Ordering::Acquire), 2);
    }

    #[tokio::test]
    async fn a_refused_api_key_is_not_a_login_to_redo() {
        let client = Arc::new(FakeLoginClient {
            calls: AtomicUsize::new(0),
            fail: false,
        });
        let broker = dynamic_broker(client.clone());
        broker
            .register_dynamic_instance(dynamic_instance())
            .await
            .unwrap();
        let api_key = resolve_sn_provider_instance(SnProviderInstanceInput {
            provider_instance_name: "sn-key",
            base_url: None,
            account: None,
            auth: ProviderAuthConfig::ApiKey {
                credential_ref: "secret://sn/api-key".to_owned(),
                credential_kind: None,
            },
        })
        .unwrap();
        let reference = api_key.runtime.credential.clone();
        assert!(!broker.invalidate(&reference).await, "an API Key");
        let credential =
            CredentialResolver::resolve(&broker, &bearer_credential_descriptor(), &reference)
                .await
                .unwrap();
        assert_eq!(bearer_header(&credential), "Bearer static-secret");
        assert_eq!(client.calls.load(Ordering::Acquire), 0);
        // The static resolver alone never has a login to redo either.
        let static_only = StaticCredentialResolver::new(BTreeMap::from([(
            "secret://sn/api-key".to_owned(),
            "static-secret".to_owned(),
        )]));
        assert!(!static_only.invalidate(&reference).await);
    }

    #[test]
    fn rules_and_discovery_build_complete_sn_inventory() {
        let catalog = MetadataSources {
            builtin: crate::settings::load_builtin_metadata().unwrap(),
            ..MetadataSources::default()
        }
        .build_snapshot(
            crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
            &CatalogBuildOptions::default(),
        )
        .unwrap();
        let registry = crate::protocol::builtin_codecs_for_test();
        let instance = dynamic_instance().runtime;
        let inventory = InventoryBuilder::build(
            &sn_profile(),
            &instance,
            ProviderDiscoverySnapshot {
                revision: Some("sn-v1".to_owned()),
                discovered_at_ms: 1,
                health: ProviderHealthState::Healthy,
                models: [
                    "gpt-6-astra",
                    "gpt-6-sol",
                    "gpt-6-luna",
                    "gpt-5.6-sol",
                    "gpt-5.6-terra",
                    "gpt-5.6-luna",
                    "gpt-5.5-pro",
                    "gpt-5.5",
                    "gpt-5.4",
                    "gpt-5.4-pro",
                    "gpt-5.4-mini",
                    "gpt-5.4-nano",
                    "gpt-5.3-codex",
                    "gpt-image-2",
                    "text-embedding-3-large",
                    "text-embedding-3-small",
                    "gpt-4o-mini-transcribe",
                    "gpt-4o-transcribe-diarize",
                    "gpt-4o-mini-tts",
                    "gpt-realtime-2.1",
                    "sora-2",
                    "sora-2-pro",
                    "glm-5",
                    "glm-5.3",
                    "kimi-k3",
                    "qwen-image-3-pro",
                    "qwen3-embedding-8b",
                    "qwen3.6-plus",
                    "qwen3.7-plus",
                    "qwen3.8-max-0902",
                    "ui-tars-1.5-7b",
                    "voxtral-small-24b-2507",
                    "wan-3.0",
                    "gpt-6.1-sol",
                    "gpt-6.1-terra",
                    "gpt-6.1-sol-pro",
                    "gpt-6.1-terra-pro",
                    "gpt-image-2.5-flare",
                    "gpt-image-2.5-sunburst",
                    "gpt-realtime-2.1-mini",
                    "claude-opus-5.5",
                    "claude-sonnet-5.5",
                    "claude-haiku-5.5",
                    "gemini-4-argon",
                    "gemini-3.8-flash",
                    "grok-4.7",
                    "qwen3.8-flash",
                    "qwen3.8-omni-flash",
                    "qwen3.8-max-prime",
                    "qwen3.8-27b",
                    "qwen3.8-2.4t-a95b",
                    "kimi-k3.1-pro",
                    "glm-5.3-flash",
                    "glm-5.3-flashx",
                    "glm-5.3-prime",
                    "minimax-m3.1-flash",
                    "deepseek-v4.1-flash-1017",
                    "deepseek-v4-pro-0813",
                ]
                .into_iter()
                .map(|provider_model_id| DiscoveredModel {
                    match_id: None,
                    provider_model_id: provider_model_id.to_owned(),
                    api_types: None,
                    supported_features: None,
                    unsupported_features: BTreeSet::new(),
                    identity: None,
                    variants: None,
                    remote_methods: None,
                    availability: ModelAvailability::Available,
                    deprecated: false,
                    pricing: None,
                    video: None,
                    max_context_tokens: None,
                })
                .collect(),
            },
            &catalog,
            &registry,
        )
        .unwrap();
        assert_eq!(inventory.provider_profile_id, SN_PROVIDER_PROFILE_ID);
        assert_eq!(inventory.protocol_adapter_id, crate::protocol::OPENAI_RESPONSES_ADAPTER_ID);
        assert_eq!(inventory.models.len(), 52);
        assert!(inventory.unmatched_models.is_empty());
        assert_eq!(inventory.unavailable_presets.len(), 1);
        assert_eq!(
            inventory.unavailable_presets[0].provider_model_id,
            "qwen3.8-max-0902"
        );
        assert_eq!(inventory.unavailable_presets[0].effort, "none");
        assert!(inventory.models.iter().all(|model| !model.api_types.is_empty()));
        for excluded in ["gpt-realtime-2.1", "gpt-realtime-2.1-mini", "sora-2", "sora-2-pro", "qwen-image-3-pro", "wan-3.0"] {
            assert!(
                !inventory
                    .models
                    .iter()
                    .any(|model| model.provider_model_id == excluded),
                "{excluded} must remain excluded by the reviewed channel policy"
            );
        }
        let model = inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == "qwen3.6-plus")
            .unwrap();
        assert_eq!(
            model.api_types,
            vec![
                buckyos_api::ApiType::Llm,
                buckyos_api::ApiType::VisionCaption,
            ]
        );
        assert_eq!(model.operation_ids()["llm"], OPENAI_RESPONSES_OPERATION_ID);
        let embedding = inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == "qwen3-embedding-8b")
            .unwrap();
        assert_eq!(
            embedding.operation_ids()["embedding.text"],
            crate::protocol::OPENAI_EMBEDDINGS_OPERATION_ID
        );
        for (model, apis) in [
            ("qwen-image-3.0-pro", vec!["image.txt2img", "image.img2img"]),
            ("wan3.0-video", vec!["video.generate", "video.edit", "video.extend"]),
        ] {
            let facts = catalog.resolve_model("qwen", model).unwrap().semantics;
            assert_ne!(facts.exclude, Some(true));
            for api in apis {
                assert!(facts.api_types.as_ref().unwrap().contains(api));
            }
        }
        let ui_tars = inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == "ui-tars-1.5-7b")
            .unwrap();
        assert!(!ui_tars
            .api_types
            .contains(&buckyos_api::ApiType::AgentComputerUse));
        let qwen_ocr = inventory.models.iter()
            .find(|model| model.provider_model_id == "qwen3.7-plus")
            .unwrap();
        assert_eq!(qwen_ocr.operation_ids()["vision.ocr"], "responses.create");
        let voxtral = inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == "voxtral-small-24b-2507")
            .unwrap();
        assert!(voxtral.api_types.contains(&buckyos_api::ApiType::Llm));
        assert!(voxtral.api_types.contains(&buckyos_api::ApiType::AudioSpeechRecognition));
        assert_eq!(voxtral.operation_ids()["audio.asr"], "chat.completions.create");
        let qwen_27b = inventory.models.iter().find(|model| model.provider_model_id == "qwen3.8-27b").unwrap();
        assert_eq!(qwen_27b.capabilities["max_context_tokens"], serde_json::json!(262144));
        assert_eq!(catalog.resolve_model("qwen", "qwen3.8-27b").unwrap().semantics.capabilities.unwrap()["max_context_tokens"], serde_json::json!(1000000));
        let gemini = inventory.models.iter().find(|model| model.provider_model_id == "gemini-4-argon").unwrap();
        assert_eq!(gemini.capabilities["max_output_tokens"], serde_json::json!(943718));
        assert_eq!(catalog.resolve_model("gemini", "gemini-4-argon").unwrap().semantics.capabilities.unwrap()["max_output_tokens"], serde_json::json!(1048576));
        let diarize = inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == "gpt-4o-transcribe-diarize")
            .unwrap();
        assert_eq!(
            diarize.api_types,
            vec![buckyos_api::ApiType::AudioSpeechRecognition]
        );
        assert_eq!(diarize.operation_ids()["audio.asr"], "audio.transcriptions");
    }

    fn issue666_inventory(
        ids: &[&str],
        custom: bool,
        rules: buckyos_api::ProviderInstanceRules,
    ) -> (
        std::sync::Arc<crate::catalog::CatalogSnapshot>,
        crate::provider::ProviderInventorySnapshot,
    ) {
        let catalog = MetadataSources {
            builtin: crate::settings::load_builtin_metadata().unwrap(),
            ..Default::default()
        }
        .build_snapshot(
            crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
            &Default::default(),
        )
        .unwrap();
        let providers = crate::provider::builtin::builtin_provider_registry(&catalog).unwrap();
        let mut instance = dynamic_instance().runtime;
        let profile = if custom {
            let source = providers
                .profiles()
                .find(|profile| profile.provider_profile_id == "custom")
                .unwrap();
            instance.provider_profile_id = "custom".into();
            instance.provider_rules_id = None;
            instance.protocol_adapter_id = "openai-responses".into();
            instance.protocol_clients = vec![crate::provider::ProtocolClientProfile {
                protocol_adapter_id: "openai-responses".into(),
                credential: None,
                base_url: None,
            }];
            crate::provider::builtin::custom_profile_for_clients(
                source,
                &instance.protocol_clients,
                None,
                &providers.codecs(),
            )
            .unwrap()
        } else {
            sn_profile()
        };
        instance.instance_rules = Some(rules);
        let inventory = InventoryBuilder::build(
            &profile,
            &instance,
            ProviderDiscoverySnapshot {
                revision: Some("issue666".into()),
                discovered_at_ms: 1,
                health: ProviderHealthState::Healthy,
                models: ids
                    .iter()
                    .map(|id| DiscoveredModel {
                        match_id: None,
                        provider_model_id: (*id).into(),
                        api_types: None,
                        supported_features: None,
                        unsupported_features: BTreeSet::new(),
                        identity: None,
                        variants: None,
                        remote_methods: None,
                        availability: ModelAvailability::Available,
                        deprecated: false,
                        pricing: None,
                        video: None,
                        max_context_tokens: None,
                    })
                    .collect(),
            },
            &catalog,
            &providers.codecs(),
        )
        .unwrap();
        (catalog, inventory)
    }

    #[test]
    fn issue666_each_sn_model_routes_chat_without_openai_inventory() {
        for id in [
            "glm-5",
            "glm-5.3",
            "kimi-k3",
            "qwen3.6-plus",
            "qwen3.7-plus",
            "qwen3.8-max-0902",
        ] {
            let (catalog, inventory) = issue666_inventory(&[id], false, Default::default());
            let registry = crate::service::builtin_registry_for_test(
                &catalog,
                &[inventory.as_model_inventory()],
            );
            let candidates = registry
                .resolve_candidates("llm.chat", buckyos_api::ApiType::Llm)
                .unwrap()
                .candidates;
            assert!(!candidates.is_empty(), "{id} has no chat candidate");
            assert!(candidates
                .iter()
                .all(|candidate| candidate.model.identity.provider_model_id == id));
            assert!(candidates.iter().all(|candidate| candidate
                .model
                .exact_model
                .variant()
                .is_some()));
        }
    }

    #[test]
    fn issue666_custom_defaults_follow_specs_unless_rules_override_them() {
        let candidates = |rules: &buckyos_api::ProviderInstanceRules, path: &str| {
            let (catalog, inventory) = issue666_inventory(&["my-model"], true, rules.clone());
            let restored: crate::provider::ProviderInventorySnapshot =
                serde_json::from_value(serde_json::to_value(&inventory).unwrap()).unwrap();
            assert!(!restored.models[0].capabilities.contains_key("web_search"));
            crate::service::builtin_registry_for_test(&catalog, &[restored.as_model_inventory()])
                .resolve_candidates(path, buckyos_api::ApiType::Llm)
                .unwrap()
                .candidates
                .into_iter()
                .map(|candidate| candidate.model.exact_model.to_string())
                .collect::<Vec<_>>()
        };
        let mut rules = buckyos_api::ProviderInstanceRules::default();
        rules
            .model_driver_overrides
            .insert("my-model".into(), "qwen/qwen3.7-plus".into());
        let (catalog, inventory) = issue666_inventory(&["my-model"], true, rules.clone());
        assert!(inventory.models[0].server_default_auto);
        let registry =
            crate::service::builtin_registry_for_test(&catalog, &[inventory.as_model_inventory()]);
        assert!(registry
            .exact_model("my-model:reasoning-none@sn-main")
            .is_none());
        assert_eq!(candidates(&rules, "llm.chat"), ["my-model@sn-main"]);
        assert_eq!(candidates(&rules, "llm.write"), ["my-model@sn-main"]);
        assert!(candidates(&rules, "llm.plan").is_empty());

        rules
            .server_default_routes
            .insert("my-model".into(), BTreeSet::from(["llm.chat".into()]));
        let (_, inventory) = issue666_inventory(&["my-model"], true, rules.clone());
        assert!(!inventory.models[0].server_default_auto);
        assert_eq!(candidates(&rules, "llm.chat"), ["my-model@sn-main"]);
        assert!(candidates(&rules, "llm.write").is_empty());

        rules
            .server_default_routes
            .insert("my-model".into(), BTreeSet::new());
        assert!(candidates(&rules, "llm.chat").is_empty());

        rules.server_default_routes.clear();
        rules.auto_server_defaults = Some(false);
        assert!(candidates(&rules, "llm.chat").is_empty());

        for path in ["llm.missing", "llm.qwen-plus"] {
            rules
                .server_default_routes
                .insert("my-model".into(), BTreeSet::from([path.into()]));
            let (catalog, inventory) = issue666_inventory(&["my-model"], true, rules.clone());
            let (definitions, factory) = crate::service::default_logical_tree_for_test(&catalog);
            assert!(crate::model::ModelRegistry::build(
                &catalog,
                &[inventory.as_model_inventory()],
                definitions,
                crate::model::RegistryLayers {
                    factory: Some(&factory),
                    ..Default::default()
                }
            )
            .is_err());
        }
    }

    #[test]
    fn auto_server_defaults_skip_direct_only_specs_and_keep_experimental_marks() {
        let mut rules = buckyos_api::ProviderInstanceRules::default();
        rules
            .model_driver_overrides
            .insert("my-model".into(), "qwen/qwen2-5-72b-20240919".into());
        let (catalog, inventory) = issue666_inventory(&["my-model"], true, rules.clone());
        let registry =
            crate::service::builtin_registry_for_test(&catalog, &[inventory.as_model_inventory()]);
        assert!(registry.exact_model("my-model@sn-main").is_some());
        assert!(registry
            .resolve_candidates("llm.chat", buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates
            .is_empty());
        rules
            .model_driver_overrides
            .insert("my-model".into(), "qwen/qwen3.6-max-preview".into());
        let (catalog, inventory) = issue666_inventory(&["my-model"], true, rules);
        let registry =
            crate::service::builtin_registry_for_test(&catalog, &[inventory.as_model_inventory()]);
        let candidates = registry
            .resolve_candidates("llm.chat", buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates;
        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].experimental);
    }

    #[test]
    fn server_defaults_preserve_direct_only_and_experimental_admission() {
        let mut rules = buckyos_api::ProviderInstanceRules::default();
        rules
            .model_driver_overrides
            .insert("my-model".into(), "qwen/qwen2-5-72b-20240919".into());
        rules
            .server_default_routes
            .insert("my-model".into(), BTreeSet::from(["llm.chat".into()]));
        let (catalog, inventory) = issue666_inventory(&["my-model"], true, rules.clone());
        let (definitions, factory) = crate::service::default_logical_tree_for_test(&catalog);
        assert!(crate::model::ModelRegistry::build(
            &catalog,
            &[inventory.as_model_inventory()],
            definitions,
            crate::model::RegistryLayers {
                factory: Some(&factory),
                ..Default::default()
            }
        )
        .is_err());
        rules
            .model_driver_overrides
            .insert("my-model".into(), "qwen/qwen3.6-max-preview".into());
        let (catalog, inventory) = issue666_inventory(&["my-model"], true, rules);
        let registry =
            crate::service::builtin_registry_for_test(&catalog, &[inventory.as_model_inventory()]);
        let candidates = registry
            .resolve_candidates("llm.chat", buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates;
        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].experimental);
    }
    #[test]
    fn server_defaults_select_the_base_for_the_task_even_with_channel_presets() {
        let mut rules = buckyos_api::ProviderInstanceRules::default();
        rules
            .server_default_routes
            .insert("qwen3.7-plus".into(), BTreeSet::from(["llm.chat".into()]));
        let (catalog, inventory) = issue666_inventory(&["qwen3.7-plus"], false, rules);
        assert!(!inventory.models[0].variants.is_empty());
        let registry =
            crate::service::builtin_registry_for_test(&catalog, &[inventory.as_model_inventory()]);
        let chat = registry
            .resolve_candidates("llm.chat", buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates;
        assert_eq!(chat.len(), 1);
        assert!(chat[0].model.exact_model.variant().is_none());
        assert!(registry
            .exact_model("qwen3.7-plus:reasoning-thinking@sn-main")
            .is_some());
        assert!(registry
            .resolve_candidates("llm.qwen-plus", buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates
            .iter()
            .all(|candidate| candidate.model.exact_model.variant().is_some()));
    }
}
