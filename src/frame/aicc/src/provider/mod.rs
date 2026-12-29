mod builtin;
mod inventory;
mod runtime;

#[cfg(test)]
pub(crate) use builtin::AiccModelsDiscovery;
pub(crate) use builtin::{
    builtin_provider_codecs, builtin_provider_registry, install_cross_zone_login,
    install_zone_upstream_identity, resolve_sn_provider_instance_with_config,
    BuiltinProviderRequest, ProbeLimits, SnCredentialBroker, SnProviderInstanceInput,
    ZoneUpstreamIdentity, CUSTOM_PROVIDER_PROFILE_ID, ZONE_AICC_PROVIDER_PROFILE_ID,
};
pub(crate) use inventory::{
    catalog_only_inventory, CatalogOnlyDiscovery, CredentialResolver, DiscoveredModel,
    DiscoveryContext, FallbackDiscovery, InventoryBuilder, ModelAvailability, PricingSource,
    ProviderConnectionContract, ProviderConnectionInput, ProviderDiscovery,
    ProviderDiscoverySnapshot, ProviderFieldMode, ProviderFieldSchema, ProviderHealthState,
    ProviderInstanceConfig, ProviderInventorySnapshot, ProviderQuotaObservation,
    ProviderQuotaObservationState, StaticCredentialResolver, UpstreamBinding, UpstreamProfile,
};
#[cfg(test)]
pub(crate) use inventory::ResolvedProviderConnection;
use runtime::ProviderRuntime;
pub(crate) use runtime::{ProviderRuntimeManager, UpstreamRecheck};

use crate::catalog::{CatalogSnapshot, Pricing};
use crate::error::{ProviderDraftValidationError, ProviderError, ProviderResult};
use crate::matching::MatchContext;
use crate::model::{
    InventoryModel, InventoryModelVariant, ModelUid, ProviderInventory as ModelProviderInventory,
};
use crate::protocol::{
    ArtifactUrlReader, CodecContext, CodecLimits, CodecRegistry, CredentialKind, HttpTransport,
    HttpTransportConfig, ProtocolError, ProtocolErrorKind, ProtocolResultValue, ResolvedCredential,
};
use crate::storage::{AiccStorage, InventoryLkgsRecord};
use async_trait::async_trait;
use buckyos_api::{
    AiCost, ApiType, ProviderStateCoordinate, SnProviderProfileResp, SnProviderState,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, watch, Mutex, RwLock};
use tokio::task::JoinHandle;

const INVENTORY_SCHEMA_VERSION: u32 = 3;
pub(crate) const LLAMA_CPP_PROFILE_ID: &str = "llama-cpp";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DiscoveryMode {
    MachineApi,
    CatalogOnly,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CredentialDescriptor {
    pub kind: CredentialKind,
    pub header_name: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct RefreshPolicy {
    pub interval: Duration,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for RefreshPolicy {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(15 * 60),
            initial_backoff: Duration::from_secs(5),
            max_backoff: Duration::from_secs(5 * 60),
        }
    }
}

impl RefreshPolicy {
    fn validate(&self) -> ProviderResult<()> {
        if self.interval.is_zero()
            || self.initial_backoff.is_zero()
            || self.max_backoff < self.initial_backoff
        {
            return Err(ProviderError::InvalidConfiguration(
                "refresh interval/backoff is invalid".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ProviderProfile {
    pub provider_profile_id: String,
    pub display_name: String,
    pub default_protocol_adapter_id: String,
    pub credential: CredentialDescriptor,
    pub credential_variants: Vec<CredentialDescriptor>,
    pub discovery_mode: DiscoveryMode,
    pub refresh: RefreshPolicy,
    pub default_inventory: Option<ProviderDiscoverySnapshot>,
    pub accepts_any_adapter: bool,
    /// The default client's base URL template; filled in with the client's
    /// own default when the Provider names none.
    pub default_protocol_adapter_base_url: Option<String>,
    /// Further protocol clients of this Provider, after the default one.
    pub extra_protocol_adapters: Vec<ProtocolClientProfile>,
    pub state_namespace: Option<String>,
    /// `false`: an instance may have no credential and sends no
    /// authentication header.
    pub credential_required: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProtocolClientProfile {
    pub protocol_adapter_id: String,
    pub credential: Option<CredentialDescriptor>,
    /// The client's base URL template (`{base}`, `{origin}`, or absolute).
    pub base_url: Option<String>,
}

impl ProviderProfile {
    fn validate(&self) -> ProviderResult<()> {
        validate_id("provider_profile_id", &self.provider_profile_id)?;
        validate_id(
            "default_protocol_adapter_id",
            &self.default_protocol_adapter_id,
        )?;
        if self.display_name.trim().is_empty() {
            return Err(ProviderError::InvalidConfiguration(
                "provider display name must not be empty".into(),
            ));
        }
        let mut kinds = BTreeSet::new();
        for credential in std::iter::once(&self.credential).chain(&self.credential_variants) {
            if !kinds.insert(credential.kind) {
                return Err(ProviderError::InvalidConfiguration(
                    "provider credential kinds must be unique".into(),
                ));
            }
            if credential.kind == CredentialKind::NamedHeader
                && credential.header_name.as_deref().is_none_or(str::is_empty)
            {
                return Err(ProviderError::InvalidConfiguration(
                    "named-header credentials require a header name".into(),
                ));
            }
        }
        self.refresh.validate()
    }

    pub(crate) fn credential_for(
        &self,
        requested: Option<CredentialKind>,
    ) -> ProviderResult<&CredentialDescriptor> {
        let Some(requested) = requested else {
            return Ok(&self.credential);
        };
        std::iter::once(&self.credential)
            .chain(&self.credential_variants)
            .find(|credential| credential.kind == requested)
            .ok_or_else(|| {
                ProviderError::InvalidConfiguration(format!(
                    "provider profile `{}` does not support credential kind `{}`",
                    self.provider_profile_id,
                    requested.as_str()
                ))
            })
    }

    /// Gives every client without a base URL template its own default.
    pub(crate) fn fill_client_base_urls(&mut self, codecs: &CodecRegistry) -> ProviderResult<()> {
        let default_template = |adapter_id: &str| {
            codecs
                .adapter(adapter_id)
                .map(|adapter| adapter.default_base_url.clone())
                .ok_or_else(|| ProviderError::UnknownAdapter(adapter_id.to_owned()))
        };
        if self.default_protocol_adapter_base_url.is_none() {
            self.default_protocol_adapter_base_url =
                Some(default_template(&self.default_protocol_adapter_id)?);
        }
        for client in &mut self.extra_protocol_adapters {
            if client.base_url.is_none() {
                client.base_url = Some(default_template(&client.protocol_adapter_id)?);
            }
        }
        Ok(())
    }

    /// The base URL one of this Provider's clients calls for an instance
    /// whose base URL is `base_url`.
    pub(crate) fn client_base_url(
        &self,
        protocol_adapter_id: &str,
        base_url: &str,
    ) -> ProviderResult<String> {
        let template = if protocol_adapter_id == self.default_protocol_adapter_id {
            self.default_protocol_adapter_base_url.as_deref()
        } else {
            self.extra_protocol_adapters
                .iter()
                .find(|client| client.protocol_adapter_id == protocol_adapter_id)
                .ok_or_else(|| {
                    ProviderError::InvalidConfiguration(format!(
                        "provider profile `{}` does not use protocol adapter `{protocol_adapter_id}`",
                        self.provider_profile_id
                    ))
                })?
                .base_url
                .as_deref()
        };
        crate::protocol::render_client_base_url(
            template.unwrap_or(crate::protocol::DEFAULT_CLIENT_BASE_URL),
            base_url,
        )
        .map_err(|error| ProviderError::InvalidConfiguration(error.to_string()))
    }

    /// Every client's base URL for an instance base URL.
    pub(crate) fn client_base_urls(&self, base_url: &str) -> ProviderResult<BTreeMap<String, String>> {
        self.protocol_clients()
            .iter()
            .map(|id| Ok((id.to_owned(), self.client_base_url(id, base_url)?)))
            .collect()
    }

    pub(crate) fn protocol_clients(&self) -> crate::protocol::ProtocolClientSet {
        crate::protocol::ProtocolClientSet {
            default: self.default_protocol_adapter_id.clone(),
            extras: self
                .extra_protocol_adapters
                .iter()
                .map(|client| client.protocol_adapter_id.clone())
                .collect(),
        }
    }

    /// How the instance secret is presented to one of its clients: the kind the
    /// instance chose, else what this Provider declares for that client, else
    /// the client's own credential contract.
    pub(crate) fn credential_for_client(
        &self,
        protocol_adapter_id: &str,
        requested: Option<CredentialKind>,
        codecs: &CodecRegistry,
    ) -> ProviderResult<CredentialDescriptor> {
        if requested.is_some() || protocol_adapter_id == self.default_protocol_adapter_id {
            return self.credential_for(requested).cloned();
        }
        let client = self
            .extra_protocol_adapters
            .iter()
            .find(|client| client.protocol_adapter_id == protocol_adapter_id)
            .ok_or_else(|| {
                ProviderError::InvalidConfiguration(format!(
                    "provider profile `{}` does not use protocol adapter `{protocol_adapter_id}`",
                    self.provider_profile_id
                ))
            })?;
        if let Some(credential) = &client.credential {
            return Ok(credential.clone());
        }
        let adapter = codecs
            .adapter(protocol_adapter_id)
            .ok_or_else(|| ProviderError::UnknownAdapter(protocol_adapter_id.to_owned()))?;
        Ok(CredentialDescriptor {
            kind: adapter.credential.kind,
            header_name: adapter.credential.header_name.clone(),
        })
    }

    fn with_credential(&self, requested: Option<CredentialKind>) -> ProviderResult<Self> {
        let credential = self.credential_for(requested)?.clone();
        let mut selected = self.clone();
        selected.credential = credential;
        selected.credential_variants.clear();
        Ok(selected)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CredentialReference {
    pub reference: String,
}

const ANONYMOUS_CREDENTIAL_SCHEME: &str = "anonymous://";

impl CredentialReference {
    /// The reference of an instance without a credential; it resolves to no
    /// authentication header.
    pub(crate) fn anonymous(provider_instance_name: &str) -> Self {
        Self {
            reference: format!("{ANONYMOUS_CREDENTIAL_SCHEME}{provider_instance_name}"),
        }
    }

    pub(crate) fn is_anonymous(&self) -> bool {
        self.reference.starts_with(ANONYMOUS_CREDENTIAL_SCHEME)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProviderAuthMode {
    ApiKey,
    DynamicLogin,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ProviderAuthConfig {
    ApiKey {
        credential_ref: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        credential_kind: Option<CredentialKind>,
    },
    DynamicLogin {
        login_profile: String,
        login_endpoint: String,
    },
}

impl ProviderAuthConfig {
    pub(crate) fn mode(&self) -> ProviderAuthMode {
        match self {
            Self::ApiKey { .. } => ProviderAuthMode::ApiKey,
            Self::DynamicLogin { .. } => ProviderAuthMode::DynamicLogin,
        }
    }

    pub(crate) fn validate(&self) -> ProviderResult<()> {
        match self {
            Self::ApiKey { credential_ref, .. } => {
                validate_nonempty("credential_ref", credential_ref)
            }
            Self::DynamicLogin {
                login_profile,
                login_endpoint,
            } => {
                validate_id("login_profile", login_profile)?;
                validate_provider_url("login_endpoint", login_endpoint)
            }
        }
    }

    pub(crate) fn credential_reference(&self) -> Option<CredentialReference> {
        match self {
            Self::ApiKey { credential_ref, .. } => Some(CredentialReference {
                reference: credential_ref.clone(),
            }),
            Self::DynamicLogin { .. } => None,
        }
    }

    pub(crate) fn credential_kind(&self) -> Option<CredentialKind> {
        match self {
            Self::ApiKey {
                credential_kind, ..
            } => *credential_kind,
            Self::DynamicLogin { .. } => None,
        }
    }

    pub(crate) fn dynamic_login_context(
        &self,
        provider_instance_name: impl Into<String>,
        user_name: impl Into<String>,
    ) -> ProviderResult<DynamicLoginContext> {
        self.validate()?;
        let Self::DynamicLogin {
            login_profile,
            login_endpoint,
        } = self
        else {
            return Err(ProviderError::InvalidConfiguration(
                "dynamic login context requires auth.mode=dynamic_login".into(),
            ));
        };
        DynamicLoginContext::new(
            provider_instance_name,
            user_name,
            login_profile.clone(),
            login_endpoint.clone(),
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DynamicLoginContext {
    pub provider_instance_name: String,
    pub user_name: String,
    pub login_profile: String,
    pub login_endpoint: String,
}

impl DynamicLoginContext {
    pub(crate) fn new(
        provider_instance_name: impl Into<String>,
        user_name: impl Into<String>,
        login_profile: impl Into<String>,
        login_endpoint: impl Into<String>,
    ) -> ProviderResult<Self> {
        let result = Self {
            provider_instance_name: provider_instance_name.into(),
            user_name: user_name.into(),
            login_profile: login_profile.into(),
            login_endpoint: login_endpoint.into(),
        };
        validate_id("provider_instance_name", &result.provider_instance_name)?;
        if !result.user_name.is_empty() {
            validate_nonempty("user_name", &result.user_name)?;
        }
        validate_id("login_profile", &result.login_profile)?;
        validate_provider_url("login_endpoint", &result.login_endpoint)?;
        Ok(result)
    }

    pub(crate) fn cache_key(&self) -> &str {
        &self.provider_instance_name
    }
}

#[async_trait]
pub(crate) trait DynamicLoginCredentialResolver: Send + Sync {
    async fn resolve_dynamic(
        &self,
        context: &DynamicLoginContext,
    ) -> ProviderResult<ResolvedCredential>;

    async fn invalidate(&self, _provider_instance_name: &str) {}
}

#[async_trait]
pub(crate) trait ProviderInventoryStore: Send + Sync {
    async fn load(
        &self,
        provider_instance_name: &str,
    ) -> ProviderResult<Option<InventoryLkgsRecord>>;
    async fn commit(&self, record: &InventoryLkgsRecord) -> ProviderResult<()>;
}

#[async_trait]
impl ProviderInventoryStore for AiccStorage {
    async fn load(
        &self,
        provider_instance_name: &str,
    ) -> ProviderResult<Option<InventoryLkgsRecord>> {
        self.load_inventory(provider_instance_name)
            .await
            .map_err(|error| ProviderError::Storage(error.to_string()))
    }

    async fn commit(&self, record: &InventoryLkgsRecord) -> ProviderResult<()> {
        self.upsert_inventory(record)
            .await
            .map_err(|error| ProviderError::Storage(error.to_string()))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProviderHealth {
    pub state: ProviderHealthState,
    pub consecutive_failures: u32,
    pub last_success_at_ms: Option<i64>,
    pub last_attempt_at_ms: Option<i64>,
    pub last_error: Option<String>,
}

impl Default for ProviderHealth {
    fn default() -> Self {
        Self {
            state: ProviderHealthState::Unknown,
            consecutive_failures: 0,
            last_success_at_ms: None,
            last_attempt_at_ms: None,
            last_error: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProviderRefreshTrigger {
    Initial,
    Manual,
    Scheduled,
    Reconciliation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ProviderRefreshOutcome {
    Committed {
        changed: bool,
        inventory_revision: Option<String>,
        metadata_applied_seq: u64,
    },
    Failed {
        kind: ProviderRefreshFailure,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProviderRefreshFailure {
    InvalidConfiguration,
    UnknownDependency,
    Credential,
    Discovery,
    Inventory,
    Storage,
    Stopped,
    StaleCandidate,
}

impl ProviderRefreshFailure {
    fn from_error(error: &ProviderError) -> Self {
        match error {
            ProviderError::InvalidConfiguration(_)
            | ProviderError::DuplicateInstance(_)
            | ProviderError::UnknownInstance(_) => Self::InvalidConfiguration,
            ProviderError::UnknownProfile(_) | ProviderError::UnknownAdapter(_) => {
                Self::UnknownDependency
            }
            ProviderError::Credential(_) => Self::Credential,
            ProviderError::Discovery(_)
            | ProviderError::DiscoveryResponse(_)
            | ProviderError::IncompatibleProtocol(_) => Self::Discovery,
            ProviderError::Inventory(_) => Self::Inventory,
            ProviderError::Storage(_) => Self::Storage,
            ProviderError::Stopped => Self::Stopped,
            ProviderError::StaleCandidate => Self::StaleCandidate,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProviderRefreshEvent {
    pub provider_instance_name: String,
    pub trigger: ProviderRefreshTrigger,
    pub outcome: ProviderRefreshOutcome,
}

#[derive(Clone)]
pub(crate) struct ProviderInventoryCandidate {
    provider_instance_name: String,
    generation: u64,
    candidate_seq: u64,
    catalog_revision_seq: u64,
    inventory: Arc<ProviderInventorySnapshot>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProviderDraftValidationStage {
    Connection,
    Authentication,
    Protocol,
    Discovery,
    Inventory,
}

impl ProviderDraftValidationError {
    fn from_provider_error(stage: ProviderDraftValidationStage, error: &ProviderError) -> Self {
        let message = crate::observability::redact(&serde_json::Value::String(error.to_string()))
            .as_str()
            .unwrap_or_default()
            .to_owned();
        Self {
            stage,
            kind: ProviderRefreshFailure::from_error(error),
            message,
        }
    }
}

#[derive(Clone)]
pub(crate) struct ProviderDraftConfig {
    pub instance_rules: Option<buckyos_api::ProviderInstanceRules>,
    pub provider_instance_name: String,
    pub provider_profile_id: String,
    /// A custom instance's clients, default first; empty for a Known Provider.
    pub protocol_clients: Vec<ProtocolClientProfile>,
    pub provider_rules_id: Option<String>,
    pub base_url: Option<String>,
    pub operation_base_urls: BTreeMap<String, String>,
    pub region: Option<String>,
    pub workspace: Option<String>,
    pub account: Option<String>,
    pub auth: ProviderAuthConfig,
    pub dynamic_login_user_name: Option<String>,
}

impl fmt::Debug for ProviderDraftConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProviderDraftConfig")
            .field("provider_instance_name", &self.provider_instance_name)
            .field("provider_profile_id", &self.provider_profile_id)
            .field("protocol_clients", &self.protocol_clients)
            .field("provider_rules_id", &self.provider_rules_id)
            .field("base_url", &self.base_url)
            .field("operation_base_urls", &self.operation_base_urls)
            .field("region", &self.region)
            .field("workspace", &self.workspace)
            .field("account", &self.account)
            .field("auth_mode", &self.auth.mode())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ProviderDraftNegotiation {
    pub protocol_adapter_id: String,
    pub inventory: Arc<ProviderInventorySnapshot>,
}

impl fmt::Debug for ProviderInventoryCandidate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProviderInventoryCandidate")
            .field("provider_instance_name", &self.provider_instance_name)
            .field("generation", &self.generation)
            .field("candidate_seq", &self.candidate_seq)
            .field("catalog_revision_seq", &self.catalog_revision_seq)
            .field("inventory_revision", &self.inventory.inventory_revision)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub(crate) struct ExecutableProviderInstance {
    pub config: Arc<ProviderInstanceConfig>,
    pub profile: Arc<ProviderProfile>,
    inventory: Arc<ProviderInventorySnapshot>,
    generation: u64,
    runtime: Arc<ProviderRuntime>,
}

impl fmt::Debug for ExecutableProviderInstance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExecutableProviderInstance")
            .field(
                "provider_instance_name",
                &self.config.provider_instance_name,
            )
            .field("provider_profile_id", &self.profile.provider_profile_id)
            .field("protocol_adapter_id", &self.config.protocol_adapter_id)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl ExecutableProviderInstance {
    pub(crate) async fn resolve_credential(&self) -> ProviderResult<ResolvedCredential> {
        self.runtime.resolve_credential(self.upstream_base_url()).await
    }

    /// The instance credential as the given client of this instance presents it.
    pub(crate) async fn resolve_client_credential(
        &self,
        protocol_adapter_id: &str,
    ) -> ProviderResult<ResolvedCredential> {
        self.runtime
            .resolve_client_credential(protocol_adapter_id, self.upstream_base_url())
            .await
    }

    /// The address this instance's inventory is called at, when it is not
    /// the configured one.
    fn upstream_base_url(&self) -> Option<&str> {
        let base_url = self.inventory.base_url(&self.config);
        (base_url != self.config.base_url).then_some(base_url)
    }

    /// What the configured address last answered `provider.profile`.
    pub(crate) fn upstream_status(&self) -> Option<SnProviderProfileResp> {
        self.runtime.upstream_status.read().ok()?.clone()
    }

    /// A call to `used_base_url` was refused for Credit or its session:
    /// asks the configured address again where this Zone is served.
    pub(crate) async fn recheck_upstream(&self, used_base_url: &str) -> UpstreamRecheck {
        self.runtime.recheck_upstream(used_base_url).await
    }

    /// Lets the next refused call ask the configured address again.
    #[cfg(test)]
    pub(crate) async fn age_upstream_recheck(&self, by: Duration) {
        self.runtime.age_upstream_recheck(by).await
    }

    /// The Provider refused the credential (HTTP 401, kRPC InvalidToken): a
    /// dynamic login logs in again on the next resolve (§4.14). `true` when
    /// the credential was a dynamic login, so signing in again may help.
    pub(crate) async fn credential_rejected(&self) -> bool {
        self.runtime.credential_rejected().await
    }

    #[cfg(test)]
    pub(crate) async fn health(&self) -> ProviderHealth {
        self.runtime.health.read().await.clone()
    }

    pub(crate) async fn current_inventory(&self) -> Arc<ProviderInventorySnapshot> {
        self.inventory.clone()
    }

    pub(crate) async fn quota_observation(&self) -> ProviderQuotaObservation {
        self.runtime.quota_observation().await
    }

    pub(crate) async fn open_artifact_url_reader(
        &self,
        codecs: &CodecRegistry,
        protocol_adapter_id: &str,
        url: &str,
    ) -> ProtocolResultValue<ArtifactUrlReader> {
        let credential = self
            .resolve_client_credential(protocol_adapter_id)
            .await
            .map_err(|_| {
            ProtocolError::new(
                ProtocolErrorKind::Authentication,
                "Provider artifact credential is unavailable",
            )
        })?;
        let max_response_bytes = 1024 * 1024 * 1024;
        let limits = CodecLimits {
            request_timeout: self.config.request_timeout,
            max_request_bytes: 64 * 1024,
            max_response_bytes,
        };
        let context = CodecContext {
            state_namespace: None,
            base_url: self.inventory.base_url(&self.config).to_owned(),
            state_coordinate: ProviderStateCoordinate {
                provider_profile_id: self.profile.provider_profile_id.clone(),
                adapter_type: protocol_adapter_id.to_owned(),
                origin_provider: self.profile.provider_profile_id.clone(),
                origin_model: "artifact".to_owned(),
            },
            credential: Some(credential),
            resources: BTreeMap::new(),
            limits: limits.clone(),
        };
        let transport = HttpTransport::new(HttpTransportConfig {
            request_timeout: limits.request_timeout,
            max_request_bytes: limits.max_request_bytes,
            max_response_bytes: limits.max_response_bytes,
            follow_redirects: false,
            ..HttpTransportConfig::default()
        })?;
        codecs
            .open_artifact_url_reader(protocol_adapter_id, url, &context, &transport)
            .await
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ProviderRegistry {
    instances: BTreeMap<String, Arc<ExecutableProviderInstance>>,
}

impl ProviderRegistry {
    pub(crate) fn get(&self, name: &str) -> Option<Arc<ExecutableProviderInstance>> {
        self.instances.get(name).cloned()
    }

    pub(crate) fn list(&self) -> Vec<Arc<ExecutableProviderInstance>> {
        self.instances.values().cloned().collect()
    }
}

fn validate_discovery(discovery: &ProviderDiscoverySnapshot) -> ProviderResult<()> {
    if discovery.discovered_at_ms < 0 {
        return Err(ProviderError::DiscoveryResponse(
            "discovery timestamp must not be negative".into(),
        ));
    }
    let mut ids = BTreeSet::new();
    for model in &discovery.models {
        if model.provider_model_id.trim().is_empty() || model.provider_model_id.contains('@') {
            return Err(ProviderError::DiscoveryResponse(
                "provider model IDs must be non-empty and must not contain `@`".into(),
            ));
        }
        if !ids.insert(&model.provider_model_id) {
            return Err(ProviderError::DiscoveryResponse(format!(
                "duplicate provider model `{}`",
                model.provider_model_id
            )));
        }
        if model.max_context_tokens == Some(0) {
            return Err(ProviderError::DiscoveryResponse(format!(
                "provider model `{}` has an empty context window",
                model.provider_model_id
            )));
        }
        if let Some(pricing) = &model.pricing {
            crate::catalog::validate_pricing(&model.provider_model_id, pricing)
                .map_err(|error| ProviderError::DiscoveryResponse(error.to_string()))?;
        }
    }
    Ok(())
}

fn retain_supported_features(
    capabilities: &mut BTreeMap<String, Value>,
    adapter_features: &BTreeSet<String>,
    discovery_features: Option<&BTreeSet<String>>,
) {
    capabilities.retain(|name, value| {
        if !value.as_bool().unwrap_or(false) {
            return true;
        }
        adapter_features.contains(name)
            && discovery_features.is_none_or(|features| features.contains(name))
    });
}

fn instance_rules_fingerprint(config: &ProviderInstanceConfig) -> String {
    let bytes = serde_json::to_vec(&(
        &config.provider_rules_id,
        &config.instance_rules,
        &config.region,
        &config.workspace,
        &config.account,
    ))
    .expect("instance rules serialize");
    format!("{:x}", Sha256::digest(bytes))
}

fn model_list_fingerprint(models: &[DiscoveredModel]) -> String {
    let mut ids = models
        .iter()
        .map(|model| model.provider_model_id.as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    let mut hasher = Sha256::new();
    for id in ids {
        hasher.update((id.len() as u64).to_be_bytes());
        hasher.update(id.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn api_type_name(api_type: ApiType) -> ProviderResult<String> {
    serde_json::to_value(api_type)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| ProviderError::Inventory("invalid API type".into()))
}

fn parse_api_type(value: &str) -> ProviderResult<ApiType> {
    serde_json::from_value(Value::String(value.to_owned())).map_err(|_| {
        ProviderError::Inventory(format!("catalog contains unsupported api_type `{value}`"))
    })
}

fn exponential_backoff(policy: &RefreshPolicy, failures: u32) -> Duration {
    let shift = failures.saturating_sub(1).min(31);
    policy
        .initial_backoff
        .checked_mul(1_u32 << shift)
        .unwrap_or(policy.max_backoff)
        .min(policy.max_backoff)
}

fn now_ms() -> ProviderResult<i64> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ProviderError::Inventory("system time is before unix epoch".into()))?
        .as_millis();
    i64::try_from(millis)
        .map_err(|_| ProviderError::Inventory("system time does not fit i64".into()))
}

fn validate_id(field: &str, value: &str) -> ProviderResult<()> {
    if value.is_empty()
        || value.trim() != value
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(ProviderError::InvalidConfiguration(format!(
            "{field} is not a valid stable ID"
        )));
    }
    Ok(())
}

fn validate_nonempty(field: &str, value: &str) -> ProviderResult<()> {
    if value.is_empty() || value.trim() != value || value.chars().any(char::is_control) {
        return Err(ProviderError::InvalidConfiguration(format!(
            "{field} must not be empty or contain surrounding/control whitespace"
        )));
    }
    Ok(())
}

fn validate_endpoint_field(field: &str, value: &str) -> ProviderResult<()> {
    validate_nonempty(field, value)?;
    if value
        .bytes()
        .any(|byte| !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')))
    {
        return Err(ProviderError::InvalidConfiguration(format!(
            "{field} contains characters that are unsafe in a base_url template"
        )));
    }
    Ok(())
}

fn validate_provider_url(field: &str, value: &str) -> ProviderResult<()> {
    let url = reqwest::Url::parse(value).map_err(|_| {
        ProviderError::InvalidConfiguration(format!("{field} must be an absolute URL"))
    })?;
    if !matches!(url.scheme(), "http" | "https") || url.cannot_be_a_base() {
        return Err(ProviderError::InvalidConfiguration(format!(
            "{field} must use http or https and support relative paths"
        )));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ProviderError::InvalidConfiguration(format!(
            "{field} must not contain user info, query, or fragment"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
